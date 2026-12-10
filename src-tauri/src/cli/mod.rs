//! The command-line interface.
//!
//! The CLI is a thin remote control: it never touches the tunnel engine
//! directly. It either talks to a running engine over IPC, or — when no
//! engine is running — operates on the JSON files with the same DAO/service
//! layer the engine uses.
//!
//! This module is deliberately Tauri-free: the same binary dispatches on
//! `argv[1]`, so the CLI path must compile with `--no-default-features`.

pub mod command;
pub mod daemon;
pub mod engine_link;
pub mod forwards;
pub mod host;
pub mod output;
pub mod owner;
pub mod profile;
pub mod project;
pub mod resolve;
pub mod settings;
pub mod tunnel;

use crate::domain::{ManagedPID, Profile, Project, Tunnel, TunnelState};
use crate::error::AppError;
use crate::ipc::method as methods;
use crate::persistence::managed_pid_dao::ManagedPIDDAO;
use crate::persistence::profile_dao::ProfileDAO;
use crate::persistence::project_dao::ProjectDAO;
use clap::Parser;
use serde_json::Value;

/// The result of a CLI invocation.
///
/// Pure data — `run()` neither prints nor exits, so it stays testable.
/// Printing and exiting is `main.rs`'s job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutcome {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    /// The error's discriminator — the `AppError` variant name.
    ///
    /// `None` for successes — and for a partial failure
    /// ([`CliOutcome::partial_failure`]), which has no single `AppError`
    /// behind it. A usage error carries `"Validation"`: the CLI
    /// raises usage errors as [`AppError::Validation`], so every "the user
    /// has to change the invocation" error has the **same** kind — a script
    /// branches on the kind, never on the message text.
    pub kind: Option<String>,
    /// The raw error message — without the `error: ` prefix.
    ///
    /// Carried next to [`CliOutcome::stderr`] so the JSON renderer can use
    /// the message as it is, instead of reverse-engineering it from the
    /// formatted text.
    pub message: Option<String>,
}

impl CliOutcome {
    /// A successful invocation — exit code 0.
    pub fn ok(stdout: String) -> Self {
        Self {
            exit_code: 0,
            stdout,
            stderr: String::new(),
            kind: None,
            message: None,
        }
    }

    /// A failure carrying an [`AppError`].
    ///
    /// The exit code follows the error (see [`exit_code_for`]): 2 for the
    /// variants that mean "the user has to change the invocation", 1 for
    /// everything else. The caller never has to look at the message.
    pub fn error(err: &AppError) -> Self {
        Self::failed(exit_code_for(err), Some(err.kind()), message_of(err))
    }

    /// A usage error carrying an [`AppError`] — always exit code 2.
    ///
    /// Use it for the errors that are *always* the user's mistake: a
    /// malformed `--forward` spec, an unknown `--set` key.
    pub fn usage_error(err: &AppError) -> Self {
        Self::failed(2, Some(err.kind()), message_of(err))
    }

    /// A usage error with a plain message — exit code 2.
    ///
    /// The message is wrapped in [`AppError::Validation`] — exactly like the
    /// errors the parsers raise — so every usage error carries the *same*
    /// kind. One class of error, one spelling of its kind.
    pub fn usage(message: impl Into<String>) -> Self {
        Self::usage_error(&usage(message))
    }

    /// A failure that still carries a payload on stdout.
    ///
    /// Some commands answer with a *result* that is not a success — a host
    /// that cannot be reached, for instance. The payload stays on stdout
    /// (and in `--json`); the exit code says the operation did not work.
    /// The error itself goes to stderr, like every other error.
    pub fn failed_with_output(stdout: String, err: &AppError) -> Self {
        let message = message_of(err);
        Self::failed_with(exit_code_for(err), stdout, Some(err.kind()), message)
    }

    /// A **partial** failure — the operation ran, and part of it did not work.
    ///
    /// The payload stays on stdout (it is what the caller asked for, and it
    /// carries every failure with its own reason); the exit code says the
    /// operation did not fully succeed. A script that reads the exit code
    /// must not be told that everything worked.
    ///
    /// **There is no error kind.** A partial failure has no single
    /// [`AppError`] behind it — every failure carries its own reason, and
    /// they are all in the payload — so `kind` stays `None`.
    pub fn partial_failure(stdout: String, message: String) -> Self {
        Self {
            exit_code: 1,
            stdout,
            stderr: format!("error: {message}\n"),
            kind: None,
            message: Some(message),
        }
    }

    fn failed(exit_code: i32, kind: Option<String>, message: String) -> Self {
        Self::failed_with(exit_code, String::new(), kind, message)
    }

    fn failed_with(
        exit_code: i32,
        stdout: String,
        kind: Option<String>,
        message: String,
    ) -> Self {
        Self {
            exit_code,
            stdout,
            stderr: format!("error: {message}\n"),
            kind,
            message: Some(message),
        }
    }
}

/// Run a future on a runtime of its own.
///
/// The CLI is a synchronous program: a command that needs async work
/// builds its own runtime and blocks on it.
///
/// **Must not be called from inside another runtime** — `Runtime::block_on`
/// panics when it is called from within another runtime's context (see
/// [`run`]).
pub fn block_on<F: std::future::Future<Output = CliOutcome>>(fut: F) -> CliOutcome {
    match tokio::runtime::Runtime::new() {
        Ok(rt) => rt.block_on(fut),
        Err(e) => CliOutcome::error(&AppError::Io {
            path: "<runtime>".into(),
            reason: e.to_string(),
        }),
    }
}

/// A usage error — the user has to change the invocation.
///
/// Carried as [`AppError::Validation`] so it stays inside the backend's one
/// error type; [`exit_code_for`] maps it to exit code 2.
pub fn usage(message: impl Into<String>) -> AppError {
    AppError::Validation {
        issues: vec![message.into()],
    }
}

/// The exit code an error implies.
///
/// 2 — the user has to change the invocation. 1 — the invocation was fine but
/// the operation failed.
///
/// The classification is keyed on the *variant*, never on the message text,
/// and it lives in the CLI layer because exit codes are a CLI concept.
pub fn exit_code_for(err: &AppError) -> i32 {
    match err {
        // A name that matches several profiles: the user has to say which
        // one they meant (spec §6.1).
        AppError::AmbiguousProfileName { .. } => 2,
        // A rejected value is a malformed argument (spec §6.3).
        AppError::Validation { .. } => 2,
        // A peer error keeps the peer's own classification.
        AppError::Remote {
            detail: Some(detail), ..
        } => exit_code_for(detail),
        // The engine is not listening on its socket — the engine is gone.
        // The invocation was fine, the operation could not be carried out:
        // a runtime error (1).
        //
        // In practice this is consumed inside
        // `EngineLink::open_existing` (it means "there is no engine", so
        // the CLI may work on the files directly). It is classified here
        // so that a leak from another path still exits 1 instead of
        // falling through to an unknown default.
        AppError::EngineNotListening { .. } => 1,
        // The engine is running but cannot be reached — also a runtime
        // error: spec §8 maps "engine unavailable" to 1.
        AppError::EngineUnreachable { .. } => 1,
        // The alias is not one of the SSH config's hosts. The invocation
        // named a host that does not exist — the same class as "profile
        // not found" (spec §8), so: a runtime error (1), not a usage
        // error. The user may well have mistyped the name, but nothing
        // about the *invocation* is wrong.
        AppError::SshHostUnknown { .. } => 1,
        _ => 1,
    }
}

/// The human-readable message for an error.
fn message_of(err: &AppError) -> String {
    match err {
        // The derived `Display` prints the issues in `Debug` form
        // (`["a", "b"]`) — unreadable in a terminal.
        AppError::Validation { issues } => issues.join("; "),
        // "remote error: " is noise — the peer's message is the interesting
        // part.
        AppError::Remote { message, .. } => message.clone(),
        // "Resource locked: " would repeat what the message already says
        // ("engine busy — another janus-ssh engine is running"), so the CLI
        // prints its own wording as it is (spec §8 wants "engine busy").
        AppError::LockUnavailable { resource } => resource.clone(),
        // The alias the user typed is not one of the SSH config's hosts.
        // The CLI says it in its own words: the *name* is what is wrong,
        // not the host.
        AppError::SshHostUnknown { alias } => format!("unknown host alias: {alias}"),
        other => other.to_string(),
    }
}

/// Subcommand names that mean "this is a CLI invocation".
const CLI_COMMANDS: &[&str] = &[
    "profile", "project", "tunnel", "settings", "host", "daemon", "serve",
];

/// Does this argv mean "run the CLI" rather than "launch the GUI"?
///
/// `argv[0]` is the program name. A known subcommand or any flag
/// (`--help`, `--version`, …) means CLI; no arguments at all means GUI.
pub fn is_cli_invocation(argv: &[String]) -> bool {
    match argv.get(1) {
        None => false,
        Some(arg) => arg.starts_with('-') || CLI_COMMANDS.contains(&arg.as_str()),
    }
}

/// Run the CLI. Returns the outcome instead of exiting, so it is testable.
///
/// **Must not be called from inside a tokio runtime.** The commands that
/// need an async runtime build one of their own, and `Runtime::block_on`
/// panics when it is called from within another runtime's context — a
/// `#[tokio::test]` around `run` panics instead of failing. Put whatever
/// the command talks to (the engine) on its own thread; see
/// `tests/cli_profile_ipc.rs`.
pub fn run(argv: Vec<String>) -> CliOutcome {
    let cli = match command::Cli::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(err) => {
            // clap distinguishes "the user asked for help/version" (exit 0,
            // stdout) from "the user got the invocation wrong" (exit 2,
            // stderr). `err.exit_code()` and `err.use_stderr()` carry that
            // distinction for us.
            let text = err.render().to_string();
            let exit_code = err.exit_code();
            return if err.use_stderr() {
                CliOutcome {
                    exit_code,
                    stdout: String::new(),
                    stderr: text,
                    kind: None,
                    message: None,
                }
            } else {
                CliOutcome {
                    exit_code,
                    stdout: text,
                    stderr: String::new(),
                    kind: None,
                    message: None,
                }
            };
        }
    };

    let json = wants_json(&cli.command);

    let mut outcome = match cli.command {
        command::Command::Profile { cmd } => crate::cli::profile::run(cmd),
        command::Command::Project { cmd } => crate::cli::project::run(cmd),
        command::Command::Tunnel { cmd } => crate::cli::tunnel::run(cmd),
        command::Command::Settings { cmd } => crate::cli::settings::run(cmd),
        command::Command::Host { cmd } => crate::cli::host::run(cmd),
        command::Command::Daemon { cmd } => crate::cli::daemon::run(cmd),
        command::Command::Serve { idle_timeout } => crate::cli::daemon::serve(idle_timeout),
    };

    // With `--json`, errors are rendered as JSON on stderr so scripts can
    // parse them the same way they parse the success payload. That covers
    // runtime errors *and* semantic usage errors — the outcome carries the
    // message and the discriminator, so nothing has to be re-derived from
    // the formatted text.
    //
    // Clap's own parse errors keep their plain-text help: they carry the
    // usage message, which is more useful than a JSON blob — and the CLI
    // cannot know whether `--json` was asked for when parsing failed.
    if json {
        if let Some(message) = outcome.message.clone() {
            outcome.stderr = json_error(outcome.kind.as_deref(), &message);
        }
    }
    outcome
}

/// Did this invocation ask for JSON output?
fn wants_json(cmd: &command::Command) -> bool {
    use command::*;
    match cmd {
        Command::Profile { cmd } => match cmd {
            ProfileCommand::List { json, .. }
            | ProfileCommand::Show { json, .. }
            | ProfileCommand::Add { json, .. }
            | ProfileCommand::Edit { json, .. }
            | ProfileCommand::Duplicate { json, .. } => *json,
            ProfileCommand::Rm { .. } => false,
        },
        Command::Project { cmd } => match cmd {
            ProjectCommand::List { json }
            | ProjectCommand::Show { json, .. }
            | ProjectCommand::Add { json, .. }
            | ProjectCommand::Edit { json, .. }
            | ProjectCommand::Assign { json, .. }
            | ProjectCommand::Unassign { json, .. } => *json,
            ProjectCommand::Rm { .. } => false,
        },
        Command::Tunnel { cmd } => match cmd {
            TunnelCommand::Start { json, .. }
            | TunnelCommand::Stop { json, .. }
            | TunnelCommand::StopAll { json }
            | TunnelCommand::Status { json } => *json,
        },
        Command::Settings { cmd } => match cmd {
            SettingsCommand::Show { json } => *json,
            SettingsCommand::Set { .. } => false,
        },
        Command::Host { cmd } => match cmd {
            HostCommand::List { json } | HostCommand::Test { json, .. } => *json,
        },
        Command::Daemon { cmd } => match cmd {
            DaemonCommand::Status { json } => *json,
            DaemonCommand::Stop => false,
        },
        Command::Serve { .. } => false,
    }
}

/// Re-render an error as a JSON object on stderr.
///
/// The message and the discriminator come straight off the outcome — they
/// are never re-derived from the formatted stderr text.
fn json_error(kind: Option<&str>, message: &str) -> String {
    let value = serde_json::json!({
        "error": { "kind": kind.unwrap_or("Error"), "message": message }
    });
    format!("{}\n", output::json_line(&value))
}

/// Shared helper: turn a list of profiles into a table.
pub fn profiles_table(profiles: &[Profile]) -> String {
    let headers = ["NAME", "HOST", "FORWARDS", "AUTORECONNECT", "ID"];
    let rows: Vec<Vec<String>> = profiles
        .iter()
        .map(|p| {
            vec![
                p.name.clone(),
                p.ssh_host_alias.clone(),
                p.forwards
                    .iter()
                    .map(|f| f.ssh_argument())
                    .collect::<Vec<_>>()
                    .join(", "),
                p.behavior.auto_reconnect.to_string(),
                p.id.to_string(),
            ]
        })
        .collect();
    output::render_table(&headers, &rows)
}

/// Shared helper: profiles as JSON.
pub fn profiles_json(profiles: &[Profile]) -> String {
    output::json_line(&serde_json::to_value(profiles).unwrap_or(Value::Null))
}

/// Does this tunnel still have work in flight?
///
/// **One predicate for the whole CLI.** The `tunnel` commands use it to
/// decide whether a profile is running — a second start would orphan the
/// first ssh process — and the daemon's idle watchdog uses it to decide
/// whether it still has something to supervise. The two have to agree: a
/// predicate that called a `Stopping` tunnel "not running" would let the
/// daemon walk away from a tunnel that is still winding down (and take the
/// ssh process with it).
///
/// `Stopped` and `Error` do not count: the ssh process is gone, or never
/// came up. `Stopping` does — the user asked for it to stop, but the
/// process is still around, and starting it again would orphan it.
pub fn tunnel_is_running(tunnel: &Tunnel) -> bool {
    matches!(
        tunnel.state,
        TunnelState::Starting
            | TunnelState::Running
            | TunnelState::Reconnecting
            | TunnelState::Stopping
    )
}

/// Load the profiles — from the engine when one is running, from disk
/// otherwise.
///
/// The engine is the authority when it is there: it holds the profiles in
/// memory, and the files are its to write (spec §4.4). Without an engine
/// the files are all there is.
pub async fn load_profiles() -> Result<Vec<Profile>, AppError> {
    match engine_link::EngineLink::open_existing().await? {
        Some(mut link) => {
            let value = link.call(methods::LIST_PROFILES, serde_json::json!({})).await?;
            decode(value)
        }
        None => {
            let dir = crate::app_paths::app_data_dir();
            let store = crate::persistence::atomic_json_store::AtomicJsonStore::new(&dir).await?;
            crate::persistence::profile_dao::JsonProfileDAO::new(store)
                .load_all()
                .await
        }
    }
}

/// Load the projects — through a running engine, or straight off the disk.
///
/// The engine is the authority when it is there; without one the files are
/// all there is. The read-only commands use this — they do not write, so
/// they do not need the engine lock.
pub async fn load_projects() -> Result<Vec<Project>, AppError> {
    match engine_link::EngineLink::open_existing().await? {
        Some(mut link) => {
            let value = link.call(methods::LIST_PROJECTS, serde_json::json!({})).await?;
            decode(value)
        }
        None => {
            let dir = crate::app_paths::app_data_dir();
            let store = crate::persistence::atomic_json_store::AtomicJsonStore::new(&dir).await?;
            crate::persistence::project_dao::JsonProjectDAO::new(store)
                .load_all()
                .await
        }
    }
}

/// Load the managed-PID registry — the ssh processes the last engine
/// tracked.
///
/// The registry is a **degraded** view of the tunnel state: it carries the
/// pid and the start time, but no state and no error (spec §11, risk R7).
pub async fn load_managed_pids() -> Result<Vec<ManagedPID>, AppError> {
    let dir = crate::app_paths::app_data_dir();
    let store = crate::persistence::atomic_json_store::AtomicJsonStore::new(&dir).await?;
    crate::persistence::managed_pid_dao::JsonManagedPIDDAO::new(store)
        .load_all()
        .await
}

/// Decode a value the engine sent.
pub fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, AppError> {
    serde_json::from_value(value).map_err(|e| AppError::Decode {
        path: "<ipc>".into(),
        reason: e.to_string(),
    })
}

/// Windows only: attach to the parent console so CLI output is visible.
///
/// The GUI binary is built with `windows_subsystem = "windows"`, which means
/// it has no console of its own. In CLI mode we borrow the terminal the user
/// invoked us from.
///
/// Returns `false` when there is no parent console to attach to (e.g. the
/// process was started from Explorer) — the caller can then say so instead of
/// exiting silently.
///
/// Attaching is not enough on its own: `AttachConsole` updates the process's
/// Win32 standard handles, but a stream that was never redirected stays
/// invalid, so `stdout`/`stderr` would still go nowhere. Re-opening the
/// console devices (`CONOUT$` / `CONIN$`) and installing them as the
/// standard handles is what actually gives the CLI an output channel — and
/// only where the handle is missing, so an explicit redirection
/// (`janus-ssh --version > out.txt`) is never clobbered.
#[cfg(windows)]
pub fn attach_parent_console() -> bool {
    use std::ffi::c_void;

    const ATTACH_PARENT_PROCESS: u32 = 0xFFFFFFFF;
    const STD_INPUT_HANDLE: u32 = 0xFFFF_FFFE;
    const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFFF;
    const STD_ERROR_HANDLE: u32 = 0xFFFF_FFFD;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const OPEN_EXISTING: u32 = 3;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dwProcessId: u32) -> i32;
        fn GetStdHandle(nStdHandle: u32) -> isize;
        fn SetStdHandle(nStdHandle: u32, hHandle: isize) -> i32;
        fn CreateFileW(
            lpFileName: *const u16,
            dwDesiredAccess: u32,
            dwShareMode: u32,
            lpSecurityAttributes: *mut c_void,
            dwCreationDisposition: u32,
            dwFlagsAndAttributes: u32,
            hTemplateFile: isize,
        ) -> isize;
    }

    /// A missing or invalid Win32 standard handle.
    fn is_invalid(handle: isize) -> bool {
        handle == 0 || handle == INVALID_HANDLE_VALUE
    }

    /// Open a console device and install it as `std_handle`.
    ///
    /// SAFETY: `std_handle` must be one of the `STD_*_HANDLE` constants and
    /// `device` a valid NUL-terminated wide string; both hold for the
    /// call sites below.
    unsafe fn reopen(device: &str, std_handle: u32) {
        use std::os::windows::ffi::OsStrExt;

        let wide: Vec<u16> = std::ffi::OsStr::new(device)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // Only replace a std handle that is missing or invalid — an
        // explicitly redirected stream must not be clobbered.
        if !is_invalid(GetStdHandle(std_handle)) {
            return;
        }
        let handle = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            0,
        );
        if !is_invalid(handle) {
            SetStdHandle(std_handle, handle);
        }
    }

    // SAFETY: `AttachConsole` takes a process id (or the
    // `ATTACH_PARENT_PROCESS` pseudo-id) and has no other precondition;
    // failure is harmless — we simply stay console-less.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return false;
        }
        reopen("CONOUT$", STD_OUTPUT_HANDLE);
        reopen("CONOUT$", STD_ERROR_HANDLE);
        reopen("CONIN$", STD_INPUT_HANDLE);
        true
    }
}

/// Nothing to attach to on other platforms — the CLI already has the
/// terminal it was started from.
#[cfg(not(windows))]
pub fn attach_parent_console() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runtime_error_carries_the_app_error_variant_as_its_kind() {
        let outcome = CliOutcome::error(&AppError::ProfileNotFound { id: "abc".into() });
        assert_eq!(outcome.exit_code, 1);
        assert_eq!(outcome.kind.as_deref(), Some("ProfileNotFound"));
        assert_eq!(outcome.stderr, "error: profile not found: abc\n");
    }

    #[test]
    fn a_remote_error_carries_the_peers_kind() {
        // The IPC client already resolved the peer's discriminator into
        // `AppError::Remote::kind` — that is the one a caller branches on.
        let outcome = CliOutcome::error(&AppError::Remote {
            kind: "ProfileNotFound".into(),
            message: "profile not found: abc".into(),
            detail: None,
        });
        assert_eq!(outcome.kind.as_deref(), Some("ProfileNotFound"));
    }

    #[test]
    fn successes_have_no_kind_and_usage_errors_carry_their_own() {
        assert_eq!(CliOutcome::ok("hi".into()).kind, None);
        assert_eq!(
            CliOutcome::usage("nope").kind.as_deref(),
            Some("Validation")
        );
        assert_eq!(CliOutcome::usage("nope").exit_code, 2);
    }

    #[test]
    fn every_usage_error_carries_the_same_kind() {
        // A usage error raised by the CLI itself and one raised by a parser
        // are the same class of error — a script must be able to branch on
        // the kind alone, without reading the prose (spec §6.6).
        let raised = CliOutcome::usage("nothing to change");
        let parsed = CliOutcome::usage_error(&crate::cli::usage("invalid port: 0"));
        assert_eq!(raised.kind, parsed.kind);
        assert_eq!(raised.kind.as_deref(), Some("Validation"));
        assert_eq!(raised.exit_code, parsed.exit_code);
    }

    #[test]
    fn an_ambiguous_name_is_a_usage_error_not_a_runtime_error() {
        // The whole point of the variant: the user has to say which profile
        // they meant, so it exits 2 — not 1.
        let outcome = CliOutcome::error(&AppError::AmbiguousProfileName {
            name: "twin".into(),
            candidates: "twin, twin".into(),
        });
        assert_eq!(outcome.exit_code, 2);
        assert_eq!(outcome.kind.as_deref(), Some("AmbiguousProfileName"));
    }

    #[test]
    fn a_rejected_value_is_a_usage_error() {
        let outcome = CliOutcome::error(&AppError::Validation {
            issues: vec!["invalid port: 0".into()],
        });
        assert_eq!(outcome.exit_code, 2);
        assert_eq!(outcome.kind.as_deref(), Some("Validation"));
        // The issues are joined — the derived `Display` would print them in
        // `Debug` form.
        assert_eq!(outcome.stderr, "error: invalid port: 0\n");
    }

    #[test]
    fn the_engine_busy_message_is_not_said_twice() {
        // `AppError::LockUnavailable`'s Display is "Resource locked: {resource}"
        // — the CLI's own message already says what is wrong, so it is
        // printed as it is (spec §8 wants "engine busy").
        let err = AppError::LockUnavailable {
            resource: "engine busy — another janus-ssh engine is running".into(),
        };
        let outcome = CliOutcome::error(&err);
        assert_eq!(
            outcome.stderr,
            "error: engine busy — another janus-ssh engine is running\n"
        );
        assert_eq!(outcome.exit_code, 1);
    }

    #[test]
    fn the_json_error_carries_the_kind_and_the_message() {
        let outcome = CliOutcome::error(&AppError::ProfileNotFound { id: "abc".into() });
        let rendered = json_error(
            outcome.kind.as_deref(),
            outcome.message.as_deref().expect("a message"),
        );
        let parsed: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(parsed["error"]["kind"], "ProfileNotFound");
        assert_eq!(parsed["error"]["message"], "profile not found: abc");
    }

    #[test]
    fn the_json_error_does_not_strip_a_prefix_from_the_message() {
        // The message is carried as it is — the renderer must not strip a
        // repeated "error: " prefix off it.
        let outcome = CliOutcome::usage("error: already prefixed");
        let rendered = json_error(
            outcome.kind.as_deref(),
            outcome.message.as_deref().expect("a message"),
        );
        let parsed: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(parsed["error"]["message"], "error: already prefixed");
    }

    #[test]
    fn an_unreachable_engine_is_a_runtime_error() {
        // "The engine is running but I cannot reach it" is not something
        // the user can fix by retyping the command — it exits 1 (spec §8).
        let err = AppError::EngineUnreachable {
            reason: "the handshake with the engine failed".into(),
        };
        assert_eq!(exit_code_for(&err), 1);
        assert_eq!(
            CliOutcome::error(&err).kind.as_deref(),
            Some("EngineUnreachable")
        );
    }

    #[test]
    fn an_engine_that_is_not_listening_is_a_runtime_error_too() {
        // `EngineNotListening` is normally consumed inside
        // `EngineLink::open_existing` — but if it ever leaks out of another
        // path it must still exit 1, not 2.
        let err = AppError::EngineNotListening {
            path: "/run/engine.sock".into(),
            reason: "Connection refused".into(),
        };
        assert_eq!(exit_code_for(&err), 1);
        assert_eq!(
            CliOutcome::error(&err).kind.as_deref(),
            Some("EngineNotListening")
        );
    }

    #[test]
    fn a_stop_that_could_not_be_carried_out_names_the_tunnels() {
        // `tunnel stop-all` reports which tunnels refused to stop — the
        // user has to know which ones are still running (spec §7.2). The
        // operation failed, so the exit code is 1.
        let err = AppError::Remote {
            kind: "TunnelStopTimeout".into(),
            message: "these tunnels did not stop within 8000ms: aaa, bbb".into(),
            detail: Some(Box::new(AppError::TunnelStopTimeout {
                profile_ids: "aaa, bbb".into(),
                timeout_ms: 8000,
            })),
        };
        let outcome = CliOutcome::error(&err);
        assert_eq!(outcome.exit_code, 1);
        assert!(
            outcome.stderr.contains("aaa, bbb"),
            "the tunnels are named: {}",
            outcome.stderr
        );
        assert_eq!(outcome.kind.as_deref(), Some("TunnelStopTimeout"));
    }
}
