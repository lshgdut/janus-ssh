//! The engine-side IPC server.
//!
//! Listens on the engine socket, authenticates every connection with the
//! token from the endpoint file, and dispatches method calls to the
//! transport-agnostic command bodies in [`crate::commands::api`] — the same
//! bodies the Tauri commands call, so the GUI and the CLI cannot drift.
//!
//! Tauri-free on purpose: the GUI role and the headless daemon role both
//! run this server, and the daemon has no Tauri event loop at all.

use crate::commands::api;
use crate::domain::{Behavior, PortForward, Profile, Project, TunnelState};
use crate::error::AppError;
use crate::ipc::endpoint::{Endpoint, ENDPOINT_VERSION};
use crate::ipc::method as methods;
use crate::ipc::rejection;
use crate::ipc::role;
use crate::ipc::{
    read_frame_line, write_frame, ClientFrame, EngineInfo, EngineInfoResponse, ServerFrame,
    WireError, PROTOCOL_VERSION, SOCKET_FILE,
};
use crate::services::services_container::ServicesContainer;
use crate::settings::AppSettings;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use tokio::io::BufReader;
use tokio::net::UnixListener;
use tokio::sync::watch;

/// Context shared by every connection.
pub struct ServerContext {
    pub engine: Arc<ServicesContainer>,
    /// `"gui"` or `"daemon"` — see [`crate::ipc::role`].
    pub role: String,
    pub started_at: DateTime<Utc>,
    /// Auth token clients must present in their `Hello` frame.
    pub token: String,
    /// Called after a successful mutating call. The GUI role uses it to push
    /// a `janus:state-changed` event to the frontend.
    pub on_mutated: Option<Box<dyn Fn(&str) + Send + Sync>>,
}

impl ServerContext {
    /// The handshake payload — [`EngineInfo`].
    ///
    /// Distinct from [`EngineInfoResponse`], which is what the
    /// `engine_info` *method* returns.
    pub fn info(&self, version: &str) -> EngineInfo {
        EngineInfo {
            pid: std::process::id(),
            role: self.role.clone(),
            version: version.to_string(),
            protocol: PROTOCOL_VERSION,
            started_at: self.started_at,
        }
    }
}

/// Bind the engine socket, removing a stale socket file if one is in the way.
///
/// The socket file is 0600 (spec §5.4): the token in the endpoint file is
/// the primary defence, the file mode the second one.
///
/// The *directory* is made private by the engine lock ([`crate::ipc::lock`]),
/// which runs before the bind. `bind_unix` only creates the directory when
/// it is missing — it never chmods a directory the caller handed us, or
/// `bind_unix("/tmp/engine.sock")` would turn `/tmp` into 0700.
pub fn bind_unix(path: &Path) -> Result<UnixListener, AppError> {
    if path.exists() {
        // A leftover socket from a crashed process. Try to connect: if that
        // succeeds another engine is alive and we must not steal its socket.
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(AppError::LockUnavailable {
                resource: path.display().to_string(),
            });
        }
        let _ = std::fs::remove_file(path);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| AppError::Io {
            path: parent.display().to_string(),
            reason: e.to_string(),
        })?;
    }
    let listener = UnixListener::bind(path).map_err(|e| AppError::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    })?;
    // The socket file is created with the process umask applied — pin it to
    // 0600 so no other user on the machine can talk to the engine.
    set_file_permissions(path, 0o600)?;
    Ok(listener)
}

/// Bind the engine socket and register the engine.
///
/// This is the shared half of "become the engine owner": the socket is
/// bound, the endpoint file that tells the CLI where to connect is
/// written, and the server context is built. Only the role and the
/// `on_mutated` callback differ between the engine roles — the GUI role
/// reports every mutating call so it can refresh the frontend, the daemon
/// has no frontend to refresh.
///
/// The endpoint file is written *after* the socket is bound: a client that
/// sees the file can connect right away, and the file is written
/// atomically — a reader never sees half of it (spec §4.3).
///
/// The caller must already hold the engine lock: the socket is only ours
/// to take because nobody else can own the engine.
pub fn register(
    engine: Arc<ServicesContainer>,
    role: &str,
    run_dir: &Path,
    on_mutated: Option<Box<dyn Fn(&str) + Send + Sync>>,
) -> Result<(UnixListener, Arc<ServerContext>), AppError> {
    let sock_path = run_dir.join(SOCKET_FILE);
    let listener = bind_unix(&sock_path)?;
    let token = generate_token();

    Endpoint {
        version: ENDPOINT_VERSION,
        pid: std::process::id(),
        role: role.to_string(),
        transport: "unix".to_string(),
        addr: sock_path.display().to_string(),
        token: token.clone(),
        started_at: Utc::now(),
    }
    .write(run_dir)?;

    let ctx = Arc::new(ServerContext {
        engine,
        role: role.to_string(),
        started_at: Utc::now(),
        token,
        on_mutated,
    });

    Ok((listener, ctx))
}

/// Accept loop.
///
/// Stops when `shutdown` flips to `true` (SIGTERM, idle timeout, …) or when
/// a client asks the engine to shut down.
pub async fn serve(
    listener: UnixListener,
    ctx: Arc<ServerContext>,
    mut shutdown: watch::Receiver<bool>,
) {
    if *shutdown.borrow() {
        return;
    }
    // A shutdown request from a client travels back into this loop through
    // this channel — the connection handler cannot stop the accept loop by
    // itself.
    let (stop_tx, mut stop_rx) = tokio::sync::mpsc::channel::<()>(1);
    loop {
        tokio::select! {
            // The sender is gone → nobody can ever flip the flag → stop.
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() { break; }
            }
            Some(()) = stop_rx.recv() => break,
            accepted = listener.accept() => {
                let (stream, _) = match accepted {
                    Ok(pair) => pair,
                    Err(e) => {
                        // A failing accept (EMFILE, ECONNABORTED) must not
                        // turn the accept loop into a busy loop.
                        tracing::debug!(error = %e, "ipc accept failed");
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                        continue;
                    }
                };
                let ctx = ctx.clone();
                let stop_tx = stop_tx.clone();
                tokio::spawn(async move {
                    match handle_connection(stream, ctx).await {
                        Ok(ConnectionOutcome::ShutdownRequested) => {
                            let _ = stop_tx.send(()).await;
                        }
                        Ok(ConnectionOutcome::Finished) => {}
                        Err(e) => {
                            tracing::debug!(error = %e, "ipc connection ended");
                        }
                    }
                });
            }
        }
    }
}

/// What a finished connection means for the server.
enum ConnectionOutcome {
    /// The peer hung up (or the connection failed) — keep serving.
    Finished,
    /// The peer asked the engine to shut down.
    ShutdownRequested,
}

async fn handle_connection(
    stream: tokio::net::UnixStream,
    ctx: Arc<ServerContext>,
) -> Result<ConnectionOutcome, AppError> {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader);

    // --- handshake ---
    //
    // **The line is read with a ceiling.** The socket is on the user's
    // machine: a peer that sends an endless line would make the engine
    // allocate until the machine runs out of memory.
    let Some(hello_line) = read_frame_line(&mut reader).await? else {
        return Ok(ConnectionOutcome::Finished);
    };
    let hello: ClientFrame = serde_json::from_str(hello_line.trim()).map_err(|e| AppError::Decode {
        path: "<ipc>".into(),
        reason: e.to_string(),
    })?;

    let (token, protocol) = match hello {
        ClientFrame::Hello { token, protocol } => (token, protocol),
        _ => {
            write_frame(
                &mut writer,
                &ServerFrame::HelloRejected {
                    reason: "expected hello".into(),
                },
            )
            .await?;
            return Ok(ConnectionOutcome::Finished);
        }
    };

    // The token first: an unauthenticated peer learns nothing about this
    // engine — not even its protocol version.
    if token != ctx.token {
        write_frame(
            &mut writer,
            &ServerFrame::HelloRejected {
                reason: rejection::INVALID_TOKEN.into(),
            },
        )
        .await?;
        return Ok(ConnectionOutcome::Finished);
    }

    if protocol != PROTOCOL_VERSION {
        write_frame(
            &mut writer,
            &ServerFrame::HelloRejected {
                reason: format!(
                    "{}: server {PROTOCOL_VERSION}, client {protocol}",
                    rejection::PROTOCOL_MISMATCH
                ),
            },
        )
        .await?;
        return Ok(ConnectionOutcome::Finished);
    }

    write_frame(
        &mut writer,
        &ServerFrame::HelloOk {
            engine: ctx.info(env!("CARGO_PKG_VERSION")),
        },
    )
    .await?;

    // --- request loop ---
    loop {
        let Some(frame_line) = read_frame_line(&mut reader).await? else {
            return Ok(ConnectionOutcome::Finished);
        };
        let trimmed = frame_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let frame: ClientFrame = serde_json::from_str(trimmed).map_err(|e| AppError::Decode {
            path: "<ipc>".into(),
            reason: e.to_string(),
        })?;

        let ClientFrame::Call { id, method, params } = frame else {
            continue;
        };

        let outcome = dispatch(&ctx, &method, params).await;
        let succeeded = outcome.is_ok();
        let shutdown_requested = succeeded && method == methods::ENGINE_SHUTDOWN;
        let reply = match outcome {
            Ok(value) => ServerFrame::Result {
                id,
                ok: true,
                value: Some(value),
                error: None,
            },
            Err(err) => ServerFrame::Result {
                id,
                ok: false,
                value: None,
                error: Some(WireError::from_app_error(&err)),
            },
        };
        // The reply goes out *before* the side effects: a shutdown request
        // must reach the client even though the engine is about to go away.
        write_frame(&mut writer, &reply).await?;

        if shutdown_requested {
            return Ok(ConnectionOutcome::ShutdownRequested);
        }
        if succeeded && is_mutating(&method) {
            if let Some(cb) = &ctx.on_mutated {
                cb(&method);
            }
        }
    }
}

/// Methods that change state — the GUI uses them to refresh the frontend.
fn is_mutating(method: &str) -> bool {
    matches!(
        method,
        methods::CREATE_PROFILE
            | methods::UPDATE_PROFILE
            | methods::DELETE_PROFILE
            | methods::DUPLICATE_PROFILE
            | methods::CREATE_PROJECT
            | methods::UPDATE_PROJECT
            | methods::DELETE_PROJECT
            | methods::REORDER_PROJECTS
            | methods::ASSIGN_PROFILES
            | methods::START_PROJECT
            | methods::STOP_PROJECT
            | methods::START_TUNNEL
            | methods::STOP_TUNNEL
            | methods::STOP_ALL_TUNNELS
            | methods::UPDATE_SETTINGS
    )
}

/// Dispatch a method name to the shared command bodies.
///
/// The method names are the constants in [`crate::ipc::method`] — the wire
/// vocabulary of spec §5.3.
pub async fn dispatch(
    ctx: &ServerContext,
    method: &str,
    params: Value,
) -> Result<Value, AppError> {
    let svc = ctx.engine.as_ref();
    let value = match method {
        methods::LIST_PROFILES => encode(api::list_profiles(svc).await?)?,
        methods::CREATE_PROFILE => {
            let p: CreateProfileParams = serde_json::from_value(params)?;
            encode(
                api::create_profile(
                    svc,
                    p.name,
                    p.ssh_host_alias,
                    p.forwards,
                    p.behavior,
                    p.project_id,
                )
                .await?,
            )?
        }
        methods::UPDATE_PROFILE => {
            let p: UpdateProfileParams = serde_json::from_value(params)?;
            encode(api::update_profile(svc, p.profile).await?)?
        }
        methods::DELETE_PROFILE => {
            let p: IdParams = serde_json::from_value(params)?;
            encode(api::delete_profile(svc, &p.id).await?)?
        }
        methods::DUPLICATE_PROFILE => {
            let p: IdParams = serde_json::from_value(params)?;
            encode(api::duplicate_profile(svc, &p.id).await?)?
        }
        methods::LIST_PROJECTS => encode(api::list_projects(svc).await?)?,
        methods::CREATE_PROJECT => {
            let p: CreateProjectParams = serde_json::from_value(params)?;
            encode(api::create_project(svc, p.name, p.color, p.description).await?)?
        }
        methods::UPDATE_PROJECT => {
            let p: UpdateProjectParams = serde_json::from_value(params)?;
            encode(api::update_project(svc, p.project).await?)?
        }
        methods::DELETE_PROJECT => {
            let p: IdParams = serde_json::from_value(params)?;
            encode(api::delete_project(svc, &p.id).await?)?
        }
        methods::REORDER_PROJECTS => {
            let p: ReorderProjectsParams = serde_json::from_value(params)?;
            encode(api::reorder_projects(svc, p.ordered_ids).await?)?
        }
        methods::ASSIGN_PROFILES => {
            let p: AssignProfilesParams = serde_json::from_value(params)?;
            encode(api::assign_profiles(svc, p.project_id, p.profile_ids).await?)?
        }
        methods::START_PROJECT => {
            let p: ProjectIdParams = serde_json::from_value(params)?;
            encode(api::start_project(svc, &p.project_id).await?)?
        }
        methods::STOP_PROJECT => {
            let p: ProjectIdParams = serde_json::from_value(params)?;
            encode(api::stop_project(svc, &p.project_id).await?)?
        }
        methods::LIST_TUNNELS => encode(api::list_tunnels(svc).await?)?,
        methods::START_TUNNEL => {
            let p: ProfileIdParams = serde_json::from_value(params)?;
            encode(api::start_tunnel(svc, &p.profile_id).await?)?
        }
        methods::STOP_TUNNEL => {
            let p: ProfileIdParams = serde_json::from_value(params)?;
            encode(api::stop_tunnel(svc, &p.profile_id).await?)?
        }
        methods::STOP_ALL_TUNNELS => encode(api::stop_all_tunnels(svc).await?)?,
        methods::LIST_SSH_HOSTS => encode(api::list_ssh_hosts(svc).await?)?,
        methods::RESOLVE_SSH_HOST => {
            let p: AliasParams = serde_json::from_value(params)?;
            encode(api::resolve_ssh_host(svc, &p.alias).await?)?
        }
        methods::TEST_SSH_CONNECTION => {
            let p: AliasParams = serde_json::from_value(params)?;
            encode(api::test_ssh_connection(svc, &p.alias).await?)?
        }
        methods::GET_SETTINGS => encode(api::get_settings(svc).await?)?,
        methods::UPDATE_SETTINGS => {
            let p: UpdateSettingsParams = serde_json::from_value(params)?;
            encode(api::update_settings(svc, p.settings).await?)?
        }
        methods::ENGINE_INFO => encode(engine_info(ctx).await?)?,
        methods::ENGINE_SHUTDOWN => {
            // Only the daemon role owns its own lifetime — the GUI role must
            // not be killed by a stray IPC call.
            if ctx.role != role::DAEMON {
                return Err(AppError::Validation {
                    issues: vec![format!(
                        "engine_shutdown is only available to the {} role",
                        role::DAEMON
                    )],
                });
            }
            // Stop the tunnels this engine owns before it goes away.
            //
            // **The shutdown does not depend on it.** A tunnel that
            // refuses to stop must not keep the engine alive: the daemon
            // could not be shut down at all, and the CLI would report a
            // failure for an engine that is on its way out. The reason is
            // logged — the cleanup on the way out says the same thing.
            if let Err(e) = api::stop_all_tunnels(svc).await {
                tracing::warn!(error = %e, "some tunnels did not stop before the shutdown");
            }
            Value::Null
        }
        other => return Err(AppError::UnknownMethod { method: other.to_string() }),
    };
    Ok(value)
}

/// Serialize a command result into the value that goes on the wire.
fn encode<T: serde::Serialize>(value: T) -> Result<Value, AppError> {
    serde_json::to_value(value).map_err(|e| AppError::Encode {
        path: "<ipc>".into(),
        reason: e.to_string(),
    })
}

/// The `engine_info` method — the live engine summary (spec §5.3).
///
/// Distinct from [`EngineInfo`], the handshake payload: that one carries the
/// protocol version and the start timestamp, this one the uptime and the
/// number of tunnels that are not stopped.
async fn engine_info(ctx: &ServerContext) -> Result<EngineInfoResponse, AppError> {
    let tunnels = ctx.engine.tunnel_service.list().await;
    let tunnel_count = tunnels
        .iter()
        .filter(|t| t.state != TunnelState::Stopped)
        .count();
    Ok(EngineInfoResponse {
        pid: std::process::id(),
        role: ctx.role.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        uptime_ms: (Utc::now() - ctx.started_at).num_milliseconds().max(0) as u64,
        tunnel_count,
    })
}

/// 32 bytes of cryptographically random data, hex-encoded.
///
/// `uuid::Uuid::new_v4()` draws from the OS CSPRNG — good enough for a
/// local-only auth token, and avoids adding a dependency.
pub fn generate_token() -> String {
    let mut bytes = Vec::with_capacity(32);
    while bytes.len() < 32 {
        bytes.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
    bytes.truncate(32);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// --- request payload shapes ---

#[derive(serde::Deserialize)]
struct CreateProfileParams {
    name: String,
    ssh_host_alias: String,
    forwards: Vec<PortForward>,
    behavior: Behavior,
    /// `default` so a payload written before projects existed still decodes.
    #[serde(default)]
    project_id: Option<String>,
}

#[derive(serde::Deserialize)]
struct UpdateProfileParams {
    profile: Profile,
}

#[derive(serde::Deserialize)]
struct IdParams {
    id: String,
}

#[derive(serde::Deserialize)]
struct ProfileIdParams {
    profile_id: String,
}

#[derive(serde::Deserialize)]
struct AliasParams {
    alias: String,
}

#[derive(serde::Deserialize)]
struct UpdateSettingsParams {
    settings: AppSettings,
}

#[derive(serde::Deserialize)]
struct CreateProjectParams {
    name: String,
    color: String,
    /// `default` so a payload written before descriptions existed still decodes.
    #[serde(default)]
    description: Option<String>,
}

#[derive(serde::Deserialize)]
struct UpdateProjectParams {
    project: Project,
}

#[derive(serde::Deserialize)]
struct ReorderProjectsParams {
    ordered_ids: Vec<String>,
}

#[derive(serde::Deserialize)]
struct AssignProfilesParams {
    /// `None` takes the profiles out of their project.
    #[serde(default)]
    project_id: Option<String>,
    profile_ids: Vec<String>,
}

#[derive(serde::Deserialize)]
struct ProjectIdParams {
    project_id: String,
}

fn set_file_permissions(path: &Path, mode: u32) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(|e| {
        AppError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        }
    })
}
