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
pub mod engine_link;
pub mod forwards;
pub mod output;
pub mod profile;
pub mod resolve;

use crate::domain::Profile;
use crate::error::AppError;
use clap::Parser;
use serde_json::Value;

/// The kind a usage error carries when it never reached the `AppError` layer.
///
/// The `--json` error object always has a `kind` (spec §6.6). A usage error
/// the CLI raises itself — "nothing to change", "refusing to delete without
/// --yes" — has no `AppError` variant behind it, so it gets this one.
pub const USAGE_ERROR_KIND: &str = "UsageError";

/// The result of a CLI invocation.
///
/// Pure data — `run()` neither prints nor exits, so it stays testable.
/// Printing and exiting is `main.rs`'s job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutcome {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    /// The error's discriminator — the `AppError` variant name for a runtime
    /// error, [`USAGE_ERROR_KIND`] for a usage error the CLI raised itself.
    ///
    /// `None` for successes.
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
    pub fn usage(message: impl Into<String>) -> Self {
        Self::failed(2, Some(USAGE_ERROR_KIND.to_string()), message.into())
    }

    fn failed(exit_code: i32, kind: Option<String>, message: String) -> Self {
        Self {
            exit_code,
            stdout: String::new(),
            stderr: format!("error: {message}\n"),
            kind,
            message: Some(message),
        }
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
        other => other.to_string(),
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
        _ => CliOutcome::usage("not implemented yet"),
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
            Some(USAGE_ERROR_KIND)
        );
        assert_eq!(CliOutcome::usage("nope").exit_code, 2);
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
}
