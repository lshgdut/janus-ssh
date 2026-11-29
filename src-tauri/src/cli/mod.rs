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
}

impl CliOutcome {
    pub fn ok(stdout: String) -> Self {
        Self {
            exit_code: 0,
            stdout,
            stderr: String::new(),
        }
    }

    /// Runtime error — exit code 1.
    pub fn error(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            exit_code: 1,
            stdout: String::new(),
            stderr: format!("error: {message}\n"),
        }
    }

    /// Usage error — exit code 2.
    pub fn usage(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            exit_code: 2,
            stdout: String::new(),
            stderr: format!("error: {message}\n"),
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
                }
            } else {
                CliOutcome {
                    exit_code,
                    stdout: text,
                    stderr: String::new(),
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
        outcome.stderr = json_error(&outcome.stderr);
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
fn json_error(stderr: &str) -> String {
    let message = stderr.trim_start_matches("error: ").trim();
    let value = serde_json::json!({ "error": { "kind": "Error", "message": message } });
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
#[cfg(windows)]
pub fn attach_parent_console() {
    // SAFETY: `AttachConsole` is a plain Win32 call with no preconditions
    // beyond a valid process handle; failure is harmless (we just stay
    // console-less).
    unsafe {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(dwProcessId: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFFFFFF;
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
pub fn attach_parent_console() {}
