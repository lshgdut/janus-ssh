//! The `host` subcommand.
//!
//! Host inspection only reads `~/.ssh/config` — it never needs the engine,
//! so these commands always run offline (spec §7.3).

use crate::cli::command::HostCommand;
use crate::cli::output::{json_line, render_table};
use crate::cli::{block_on, CliOutcome};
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

/// `host list` — the hosts in `~/.ssh/config`.
///
/// **Deliberate:** a machine with no SSH config gets an *empty list* and
/// exit code 0 — not an error. `host test` answers a different question
/// ("is this name in the config?"), so there, "no config" is its own
/// error ([`AppError::SshConfigMissing`], exit code 1): there is nothing
/// to compare the name against, so the answer cannot be "you mistyped
/// it". The two commands therefore answer "no config" differently on
/// purpose. Both answers are pinned by tests
/// (`tests/cli_host_config.rs`).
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
///
/// **Deliberate:** a machine with no SSH config gets
/// [`AppError::SshConfigMissing`] and exit code 1 — not an empty
/// success, and not "unknown alias". There is nothing to compare the
/// name against, so the answer cannot be "you mistyped it". This is the
/// other half of the deliberate difference from `host list`, which
/// treats "no config" as "no hosts" (exit code 0).
async fn test(alias: &str, json: bool) -> CliOutcome {
    let service = SshConfigService::new();

    // The alias is checked against the SSH config *before* the connection
    // is attempted. A name that is not in the config is a mistake, and
    // "mistake" is a different answer from "unreachable": without the
    // check a typo came back as "could not resolve hostname", which said
    // nothing about what was actually wrong.
    //
    // The check follows `ssh`: a name is known when a `Host` block
    // matches it — `Host prod*` matches `prod`, the way `ssh` reads it.
    match service.known_alias(alias).await {
        Ok(true) => {}
        Ok(false) => {
            return CliOutcome::error(&AppError::SshHostUnknown {
                alias: alias.to_string(),
            })
        }
        // No config at all is its own answer — the error says so.
        Err(e) => return CliOutcome::error(&e),
    }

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
            // The result stays on stdout — it is what the caller asked
            // for — but the exit code says the test failed. A failed
            // connectivity test is not an idempotent no-op: `ping`,
            // `nc -z` and `curl` all fail when the host does not answer,
            // and a script that says `if janus-ssh host test prod` must
            // not be told that an unreachable host is a success.
            let why = one_line(reason);
            let stdout = if json {
                json_line(&serde_json::json!({
                    "kind": "Unreachable",
                    // The whole complaint, minus the newline `ssh` ends it
                    // with.
                    "reason": reason.trim(),
                }))
            } else if why.is_empty() {
                // `ssh` sometimes fails without saying why — a `ProxyCommand`
                // that cannot be run, for instance.
                format!("{alias}: unreachable\n")
            } else {
                format!("{alias}: unreachable — {why}\n")
            };
            CliOutcome::failed_with_output(
                stdout,
                &AppError::NetworkUnreachable {
                    alias: alias.to_string(),
                    reason: if why.is_empty() {
                        "no reason given".to_string()
                    } else {
                        why.to_string()
                    },
                },
            )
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
        // The answer is on stdout, the exit code says it failed.
        assert_eq!(outcome.exit_code, 1);
        assert_eq!(
            outcome.stdout,
            "prod: unreachable — ssh: connect to host prod port 22: Connection refused\n"
        );
        assert!(
            outcome.stderr.contains("unreachable"),
            "stderr: {}",
            outcome.stderr
        );
    }

    #[test]
    fn an_unreachable_host_is_not_a_success() {
        // The whole point: a script that says `if janus-ssh host test
        // prod` must not be handed a success for a host that refused the
        // connection.
        let outcome = render_result(
            "prod",
            &ConnectionTestResult::Unreachable {
                reason: "Connection refused\n".to_string(),
            },
            false,
        );
        assert_ne!(outcome.exit_code, 0);
        assert_eq!(outcome.kind.as_deref(), Some("NetworkUnreachable"));
    }

    #[test]
    fn an_unreachable_host_without_a_reason_still_says_something() {
        // `ssh` sometimes fails without saying why — a `ProxyCommand`
        // that cannot be run, for instance.
        let outcome = render_result(
            "prod",
            &ConnectionTestResult::Unreachable {
                reason: String::new(),
            },
            false,
        );
        assert_eq!(outcome.exit_code, 1);
        assert_eq!(outcome.stdout, "prod: unreachable\n");
        assert!(
            outcome.stderr.contains("no reason given"),
            "stderr: {}",
            outcome.stderr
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
        // The payload is still there — only the exit code changed.
        assert_eq!(outcome.exit_code, 1);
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
