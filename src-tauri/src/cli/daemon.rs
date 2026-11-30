//! The `daemon` subcommand and the headless engine daemon.
//!
//! The daemon is the same binary in `serve` mode: no window, but the very
//! same engine the GUI drives. It is what `janus-ssh tunnel start` starts
//! when nobody owns the engine yet (spec §4.3).

use crate::cli::command::DaemonCommand;
use crate::cli::engine_link::EngineLink;
use crate::cli::output::json_line;
use crate::cli::{block_on, CliOutcome};
use crate::error::AppError;
use crate::ipc::method as methods;
use crate::ipc::role;
use serde_json::Value;
use std::time::Duration;

/// Run the `daemon` subcommand.
///
/// Builds a tokio runtime of its own — see [`crate::cli::run`]: this must
/// not be called from inside another runtime.
pub fn run(cmd: DaemonCommand) -> CliOutcome {
    block_on(async move {
        match cmd {
            DaemonCommand::Status { json } => status(json).await,
            DaemonCommand::Stop => stop().await,
        }
    })
}

/// Run the headless engine daemon.
///
/// The daemon needs the socket transport, which only exists on Unix.
#[cfg(unix)]
pub fn serve(idle_timeout_secs: u64) -> CliOutcome {
    runtime::serve(idle_timeout_secs)
}

/// There is no transport to serve on this platform yet (spec §5.1).
#[cfg(not(unix))]
pub fn serve(_idle_timeout_secs: u64) -> CliOutcome {
    CliOutcome::error(&AppError::EngineUnreachable {
        reason: "this platform has no IPC transport".into(),
    })
}

/// `daemon status` — is an engine running, and which one?
async fn status(json: bool) -> CliOutcome {
    match EngineLink::open_existing().await {
        Ok(Some(link)) => {
            // The handshake already carries what is being asked for: who
            // owns the engine, which process that is, and since when.
            let info = link.client.info().clone();
            if json {
                CliOutcome::ok(json_line(&serde_json::to_value(&info).unwrap_or(Value::Null)))
            } else {
                CliOutcome::ok(format!(
                    "engine running: pid {}, role {}, since {}\n",
                    info.pid,
                    info.role,
                    info.started_at.to_rfc3339()
                ))
            }
        }
        Ok(None) => {
            if json {
                CliOutcome::ok(json_line(&serde_json::json!({ "running": false })))
            } else {
                CliOutcome::ok("engine not running\n".to_string())
            }
        }
        Err(e) => CliOutcome::error(&e),
    }
}

/// `daemon stop` — ask the engine to shut down.
async fn stop() -> CliOutcome {
    let mut link = match EngineLink::open_existing().await {
        Ok(Some(link)) => link,
        Ok(None) => return CliOutcome::ok("engine not running\n".to_string()),
        Err(e) => return CliOutcome::error(&e),
    };

    // Only a **daemon** may be stopped. The GUI owns the engine the user
    // is working in, and killing it would take their tunnels down with it
    // (spec §4.2).
    //
    // **The check comes first.** The GUI refuses the shutdown request
    // anyway — so asking it to shut down and then waiting out the grace
    // period to find that out would make the answer two seconds late for
    // an answer we already have.
    if link.endpoint.role != role::DAEMON {
        return CliOutcome::error(&AppError::EngineIsGui);
    }

    // `engine_shutdown` stops the engine's tunnels and closes its accept
    // loop. The daemon then removes its own registration and its socket
    // and exits by itself — we do **not** kill it: the cleanup it does on
    // the way out is what keeps a stale registration from outliving it
    // (spec §4.3).
    let _ = link
        .call(methods::ENGINE_SHUTDOWN, serde_json::json!({}))
        .await;

    if wait_for_exit(SHUTDOWN_GRACE).await {
        return CliOutcome::ok("engine stopped\n".to_string());
    }

    // It is still there. Ask it to terminate — over a connection we just
    // made, so the pid is certainly the engine's and cannot be a recycled
    // one.
    match EngineLink::open_existing().await {
        Ok(Some(fresh)) => {
            // The role cannot have changed — but the engine we are about
            // to signal must be a daemon, and the check is what says so.
            if fresh.endpoint.role != role::DAEMON {
                return CliOutcome::error(&AppError::EngineIsGui);
            }
            terminate(fresh.endpoint.pid);
            if wait_for_exit(SHUTDOWN_GRACE).await {
                return CliOutcome::ok("engine stopped\n".to_string());
            }
            CliOutcome::error(&AppError::EngineShutdownFailed)
        }
        // It is gone after all — or beyond our reach. Either way there is
        // nothing left to signal.
        Ok(None) => CliOutcome::ok("engine stopped\n".to_string()),
        Err(e) => CliOutcome::error(&e),
    }
}

/// Wait up to `timeout` for the engine to go away.
///
/// `false` when it is still there — or when we cannot tell, which is
/// treated the same way: a process we cannot see is not one we signal.
async fn wait_for_exit(timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match EngineLink::open_existing().await {
            Ok(None) => return true,
            Ok(Some(_)) => {}
            Err(_) => return false,
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(SHUTDOWN_POLL_INTERVAL).await;
    }
}

/// Ask a process to terminate.
///
/// The daemon's own signal handler stops its tunnels and lets it clean up
/// after itself — the same path a `SIGTERM` from a terminal takes.
#[cfg(unix)]
fn terminate(pid: u32) {
    if pid == 0 {
        return;
    }
    // SAFETY: `kill` with `SIGTERM` on a pid we own (or that has already
    // exited) is safe; the worst case is `ESRCH`.
    unsafe {
        crate::posix::kill(pid as i32, crate::posix::SIGTERM);
    }
}

/// Nothing to signal on this platform.
#[cfg(not(unix))]
fn terminate(_pid: u32) {}

/// How long to wait for the engine to go away after a shutdown request.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// How often to look while waiting for the engine to go away.
const SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The daemon itself.
///
/// Unix only: it serves the engine over a Unix domain socket, and that
/// transport does not exist elsewhere yet (spec §5.1).
#[cfg(unix)]
mod runtime {
    use super::*;
    use crate::app_paths;
    use crate::engine;
    use crate::ipc::endpoint::Endpoint;
    use crate::ipc::lock::EngineLock;
    use crate::ipc::role;
    use crate::ipc::server::register;
    use crate::services::services_container::ServicesContainer;
    use std::sync::Arc;
    use tokio::sync::watch;

    /// Run the daemon in the foreground.
    ///
    /// The CLI starts it detached, so "foreground" only means "this
    /// process *is* the daemon" — there is no supervisor to go back to.
    pub(super) fn serve(idle_timeout_secs: u64) -> CliOutcome {
        crate::cli::block_on(async move {
            match serve_inner(idle_timeout_secs).await {
                Ok(()) => CliOutcome::ok(String::new()),
                Err(e) => CliOutcome::error(&e),
            }
        })
    }

    /// The daemon's main loop.
    async fn serve_inner(idle_timeout_secs: u64) -> Result<(), AppError> {
        let data_dir = app_paths::app_data_dir();
        let run_dir = app_paths::run_dir();

        // The daemon has no terminal: its stdout and stderr are redirected
        // to the log file. Without a subscriber every `tracing` event would
        // be dropped — and a daemon that fails silently is a daemon nobody
        // can debug.
        let log_path = data_dir.join(crate::logging::DAEMON_LOG_FILE);
        if let Err(e) = crate::logging::install(&log_path) {
            eprintln!("janus-ssh: {e}");
        }
        tracing::info!(log = %log_path.display(), "the daemon is starting");

        // Only one engine owner at a time. The lock is held for the
        // daemon's whole lifetime — including the cleanup below — so a
        // second daemon cannot take over while this one is still shutting
        // down (spec §4.2).
        let _lock = EngineLock::try_acquire(&run_dir).map_err(|e| match e {
            // The lock's own wording is a file path; the user wants to
            // know that an engine is already running (spec §8).
            AppError::LockUnavailable { .. } => AppError::LockUnavailable {
                resource: "engine busy — another janus-ssh engine is running".to_string(),
            },
            other => other,
        })?;

        let services = Arc::new(engine::bootstrap(&data_dir).await?);

        // **The orphan sweep.** The previous owner of the engine may have
        // died — a crash, a reboot — and its ssh children are still alive
        // and still holding the local ports the tunnels were given. The
        // daemon holds the engine lock, so every live entry in the
        // registry belongs to a previous session: by definition an
        // orphan. They are taken down here (spec §7.2, risk R7).
        match engine::reap_live_orphans(&services).await {
            Ok(killed) => {
                if killed > 0 {
                    tracing::info!(killed, "the orphaned ssh processes were taken down");
                }
            }
            Err(e) => {
                // The sweep is a clean-up, not a reason to refuse to
                // start: the registry is still readable, and the daemon
                // still works.
                tracing::warn!(error = %e, "the orphaned ssh processes could not be taken down");
            }
        }

        // The socket is bound and the registration is written by the same
        // call the GUI makes (`ipc::server::register`) — one
        // implementation, so the two engine roles cannot drift apart. The
        // registration is written *after* the socket is bound: a client
        // that sees the file can connect right away, and the file is
        // written atomically — a reader never sees half of it (spec §4.3).
        let (listener, ctx) = register(services.clone(), role::DAEMON, &run_dir, None)?;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        spawn_idle_watchdog(
            services.clone(),
            shutdown_tx.clone(),
            Duration::from_secs(idle_timeout_secs),
        );
        spawn_signal_watchdog(shutdown_tx.clone());

        crate::ipc::server::serve(listener, ctx, shutdown_rx).await;

        // Clean up — the lock is still held, so no other daemon can have
        // taken over yet. Leaving the registration behind would make the
        // next client believe an engine is running.
        //
        // **The tunnels go with the daemon**: the ssh processes are its
        // children, and one that outlives it keeps the local ports it
        // was given.
        let _ = engine::stop_every_tunnel(&services).await;
        let _ = Endpoint::remove(&run_dir);
        let _ = std::fs::remove_file(&run_dir.join(crate::ipc::SOCKET_FILE));
        Ok(())
    }

    /// Exit when nothing is running any more.
    ///
    /// A daemon that lingers after the work is done is a leak: the point
    /// of the idle timeout is that `start` + `stop` does not leave a
    /// background process behind (spec §4.3).
    fn spawn_idle_watchdog(
        services: Arc<ServicesContainer>,
        shutdown_tx: watch::Sender<bool>,
        idle_timeout: Duration,
    ) {
        // Zero means "never exit on idle" — the caller wants a daemon that
        // stays until it is told to stop.
        if idle_timeout.is_zero() {
            return;
        }
        tokio::spawn(async move {
            let mut idle_since = std::time::Instant::now();
            loop {
                tokio::time::sleep(POLL_INTERVAL).await;
                let tunnels = services.tunnel_service.list().await;
                if tunnels.iter().any(crate::cli::tunnel_is_running) {
                    idle_since = std::time::Instant::now();
                } else if idle_since.elapsed() >= idle_timeout {
                    let _ = shutdown_tx.send(true);
                    return;
                }
            }
        });
    }

    /// Stop the tunnels and exit when the process is asked to terminate.
    fn spawn_signal_watchdog(shutdown_tx: watch::Sender<bool>) {
        tokio::spawn(async move {
            match wait_for_signal().await {
                Some(name) => {
                    tracing::info!(signal = name, "shutting down");
                    let _ = shutdown_tx.send(true);
                }
                None => {
                    // **No signal could be listened for.** The daemon
                    // cannot be stopped by a signal — but a daemon that
                    // nobody can signal is still a daemon: it keeps
                    // running, the idle watchdog still ends it when there
                    // is nothing to do, and the tunnels it supervises keep
                    // working. Exiting here would turn "the signal could
                    // not be installed" into "the tunnels are gone".
                    tracing::warn!("no signal could be listened for — the daemon cannot be stopped by a signal");
                }
            }
        });
    }

    /// Wait for `SIGTERM`, `SIGINT` or `SIGHUP`.
    ///
    /// `SIGHUP` is the "the terminal went away" signal. The daemon is
    /// detached into its own session (see `engine_link::spawn_daemon`), so
    /// it usually never gets one — but a daemon started by hand in a
    /// terminal should not outlive it.
    ///
    /// **Every signal is registered on its own.** A signal that cannot be
    /// listened for must not take the others down with it: the daemon
    /// still has to answer `SIGTERM` even when `SIGHUP` is refused.
    ///
    /// `None` when **not one** signal could be listened for — the caller
    /// has to decide what to do about it (the daemon keeps running).
    async fn wait_for_signal() -> Option<&'static str> {
        use tokio::signal::unix::{signal, SignalKind};

        let (tx, mut rx) = tokio::sync::mpsc::channel::<&'static str>(4);
        for (kind, name) in [
            (SignalKind::terminate(), "SIGTERM"),
            (SignalKind::interrupt(), "SIGINT"),
            (SignalKind::hangup(), "SIGHUP"),
        ] {
            match signal(kind) {
                Ok(mut s) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        s.recv().await;
                        let _ = tx.send(name).await;
                    });
                }
                Err(e) => {
                    // One signal is refused — the others still work.
                    tracing::warn!(error = %e, signal = name, "cannot listen for the signal");
                }
            }
        }
        // The senders live in the tasks above; the channel closes when the
        // last one is gone.
        drop(tx);

        rx.recv().await
    }

    /// How often the idle watchdog looks at the tunnels.
    const POLL_INTERVAL: Duration = Duration::from_millis(1000);
}
