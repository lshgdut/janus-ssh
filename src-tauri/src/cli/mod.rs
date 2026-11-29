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
pub mod output;
pub mod resolve;

use crate::domain::Profile;
use crate::error::AppError;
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
    /// The error's discriminator — the `AppError` variant name for runtime
    /// errors, so `--json` consumers can branch on it (spec §6.6).
    ///
    /// `None` for successes and usage errors.
    pub kind: Option<String>,
}

impl CliOutcome {
    pub fn ok(stdout: String) -> Self {
        Self {
            exit_code: 0,
            stdout,
            stderr: String::new(),
            kind: None,
        }
    }

    /// Runtime error — exit code 1.
    ///
    /// The error's kind rides along in [`CliOutcome::kind`]; the caller does
    /// not have to re-derive it from the message.
    pub fn error(err: &AppError) -> Self {
        let message = err.to_string();
        Self {
            exit_code: 1,
            stdout: String::new(),
            stderr: format!("error: {message}\n"),
            kind: Some(err.kind()),
        }
    }

    /// Usage error — exit code 2.
    pub fn usage(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            exit_code: 2,
            stdout: String::new(),
            stderr: format!("error: {message}\n"),
            kind: None,
        }
    }
}

/// Subcommand names that mean "this is a CLI invocation".
const CLI_COMMANDS: &[&str] = &["profile", "tunnel", "settings", "host", "daemon", "serve"];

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
                }
            } else {
                CliOutcome {
                    exit_code,
                    stdout: text,
                    stderr: String::new(),
                    kind: None,
                }
            };
        }
    };

    let json = wants_json(&cli.command);

    // Task 8+ replaces this placeholder with the real dispatch, one command
    // group at a time.
    let mut outcome = match cli.command {
        _ => CliOutcome::usage("not implemented yet"),
    };

    // With `--json`, runtime errors are rendered as JSON on stderr so scripts
    // can parse them the same way they parse the success payload.
    // Usage errors (exit 2) keep clap's plain-text help.
    if json && outcome.exit_code == 1 {
        outcome.stderr = json_error(&outcome.stderr, outcome.kind.as_deref());
    }
    outcome
}

/// Did this invocation ask for JSON output?
fn wants_json(cmd: &command::Command) -> bool {
    use command::*;
    match cmd {
        Command::Profile { cmd } => match cmd {
            ProfileCommand::List { json }
            | ProfileCommand::Show { json, .. }
            | ProfileCommand::Add { json, .. }
            | ProfileCommand::Edit { json, .. }
            | ProfileCommand::Duplicate { json, .. } => *json,
            ProfileCommand::Rm { .. } => false,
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

/// Re-render a plain-text error as a JSON object on stderr.
///
/// `kind` is the error's discriminator — the `AppError` variant name. It is
/// carried by the outcome, not re-derived from the message: a script has to
/// be able to branch on it without parsing prose.
fn json_error(stderr: &str, kind: Option<&str>) -> String {
    let message = stderr.trim_start_matches("error: ").trim();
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
    fn successes_and_usage_errors_have_no_kind() {
        assert_eq!(CliOutcome::ok("hi".into()).kind, None);
        assert_eq!(CliOutcome::usage("nope").kind, None);
    }

    #[test]
    fn the_json_error_carries_the_kind_and_the_message() {
        let outcome = CliOutcome::error(&AppError::ProfileNotFound { id: "abc".into() });
        let rendered = json_error(&outcome.stderr, outcome.kind.as_deref());
        let parsed: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(parsed["error"]["kind"], "ProfileNotFound");
        assert_eq!(parsed["error"]["message"], "profile not found: abc");
    }
}
