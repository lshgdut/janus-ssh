//! The `host` subcommand.
//!
//! Host inspection only reads `~/.ssh/config` — it never needs the engine,
//! so these commands always run offline (spec §7.3).

use crate::cli::command::HostCommand;
use crate::cli::output::{json_line, render_table};
use crate::cli::CliOutcome;
use crate::domain::ConnectionTestResult;
use crate::error::AppError;
use crate::services::ssh_config_service::SshConfigService;
use serde_json::Value;

/// Run the `host` subcommand.
///
/// Builds a tokio runtime of its own — see [`crate::cli::run`]: this must
/// not be called from inside another runtime.
pub fn run(cmd: HostCommand) -> CliOutcome {
    block_on(async move {
        match cmd {
            HostCommand::List { json } => list(json).await,
            HostCommand::Test { alias, json } => test(&alias, json).await,
        }
    })
}

fn block_on<F: std::future::Future<Output = CliOutcome>>(fut: F) -> CliOutcome {
    match tokio::runtime::Runtime::new() {
        Ok(rt) => rt.block_on(fut),
        Err(e) => CliOutcome::error(&AppError::Io {
            path: "<runtime>".into(),
            reason: e.to_string(),
        }),
    }
}

/// `host list` — the hosts in `~/.ssh/config`.
async fn list(json: bool) -> CliOutcome {
    let service = SshConfigService::new();
    let hosts = match service.load_hosts().await {
        Ok(hosts) => hosts,
        Err(e) => return CliOutcome::error(&e),
    };

    if json {
        return CliOutcome::ok(json_line(
            &serde_json::to_value(&hosts).unwrap_or(Value::Null),
        ));
    }

    let rows: Vec<Vec<String>> = hosts
        .iter()
        .map(|host| {
            vec![
                host.alias.clone(),
                host.hostname.clone().unwrap_or_default(),
                host.user.clone().unwrap_or_default(),
                host.port.map(|p| p.to_string()).unwrap_or_default(),
            ]
        })
        .collect();
    CliOutcome::ok(render_table(
        &["ALIAS", "HOSTNAME", "USER", "PORT"],
        &rows,
    ))
}

/// `host test <alias>` — can the host be reached?
async fn test(alias: &str, json: bool) -> CliOutcome {
    let service = SshConfigService::new();
    match service.test_connection(alias).await {
        Ok(result) => render_result(alias, &result, json),
        Err(e) => CliOutcome::error(&e),
    }
}

/// Render a connection test result.
///
/// Split out from the command so it can be tested without spawning an
/// `ssh` process.
fn render_result(alias: &str, result: &ConnectionTestResult, json: bool) -> CliOutcome {
    match result {
        ConnectionTestResult::Reachable { latency_ms } => {
            if json {
                CliOutcome::ok(json_line(&serde_json::json!({
                    "kind": "Reachable",
                    "latency_ms": latency_ms,
                })))
            } else {
                CliOutcome::ok(format!("{alias}: reachable ({latency_ms}ms)\n"))
            }
        }
        ConnectionTestResult::Unreachable { reason } => {
            if json {
                CliOutcome::ok(json_line(&serde_json::json!({
                    "kind": "Unreachable",
                    // The whole complaint, minus the newline `ssh` ends it
                    // with.
                    "reason": reason.trim(),
                })))
            } else {
                CliOutcome::ok(format!("{alias}: unreachable — {}\n", one_line(reason)))
            }
        }
    }
}

/// The first non-empty line of a message.
///
/// `ssh` writes its complaint to stderr, newline-terminated — a reason that
/// spans several lines would break the one-line-per-answer shape.
fn one_line(reason: &str) -> &str {
    reason
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reachable_host_reports_its_latency() {
        let outcome = render_result(
            "prod",
            &ConnectionTestResult::Reachable { latency_ms: 42 },
            false,
        );
        assert_eq!(outcome.exit_code, 0);
        assert_eq!(outcome.stdout, "prod: reachable (42ms)\n");
    }

    #[test]
    fn an_unreachable_host_reports_its_reason() {
        let outcome = render_result(
            "prod",
            &ConnectionTestResult::Unreachable {
                reason: "ssh: connect to host prod port 22: Connection refused\n".to_string(),
            },
            false,
        );
        assert_eq!(outcome.exit_code, 0);
        assert_eq!(
            outcome.stdout,
            "prod: unreachable — ssh: connect to host prod port 22: Connection refused\n"
        );
    }

    #[test]
    fn the_json_payload_names_the_kind() {
        let outcome = render_result(
            "prod",
            &ConnectionTestResult::Reachable { latency_ms: 42 },
            true,
        );
        let parsed: Value = serde_json::from_str(outcome.stdout.trim()).unwrap();
        assert_eq!(parsed["kind"], "Reachable");
        assert_eq!(parsed["latency_ms"], 42);

        let outcome = render_result(
            "prod",
            &ConnectionTestResult::Unreachable {
                reason: "nope\n".to_string(),
            },
            true,
        );
        let parsed: Value = serde_json::from_str(outcome.stdout.trim()).unwrap();
        assert_eq!(parsed["kind"], "Unreachable");
        assert_eq!(parsed["reason"], "nope");
    }

    #[test]
    fn a_reason_is_reduced_to_one_line() {
        assert_eq!(one_line("first\nsecond\n"), "first");
        assert_eq!(one_line("\n  \nreal reason\n"), "real reason");
        assert_eq!(one_line(""), "");
    }
}
