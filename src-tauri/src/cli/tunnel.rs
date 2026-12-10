//! The `tunnel` subcommand.
//!
//! Tunnel commands never touch the engine directly: they ask whoever owns
//! it — the GUI app or the headless daemon — over IPC. When nobody owns it,
//! a daemon is started on demand, but **only** for a command that really
//! needs a live engine: a command that can answer from the files alone must
//! not leave a background process behind (spec §4.3, §7.2).

use crate::cli::command::TunnelCommand;
use crate::cli::engine_link::{acquire_write_lock, ensure_engine, EngineLink};
use crate::cli::output::{json_line, render_table};
use crate::cli::resolve::{find_profile, find_project};
use crate::cli::{
    block_on, decode, load_managed_pids, load_profiles, load_projects, tunnel_is_running,
    CliOutcome,
};
use crate::domain::{ManagedPID, Profile, Project, RunReport, Tunnel, TunnelState};
use crate::error::AppError;
use crate::ipc::method as methods;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Run the `tunnel` subcommand.
///
/// Builds a tokio runtime of its own — see [`crate::cli::run`]: this must
/// not be called from inside another runtime.
pub fn run(cmd: TunnelCommand) -> CliOutcome {
    block_on(async move {
        match cmd {
            TunnelCommand::Start { target, project, json } => {
                match (target, project) {
                    (Some(target), None) => start(&target, json).await,
                    (None, Some(project)) => start_project(&project, json).await,
                    // clap refuses both at once (`conflicts_with`); this is
                    // the belt to that pair of braces.
                    _ => CliOutcome::usage(TARGET_USAGE),
                }
            }
            TunnelCommand::Stop { target, project, json } => {
                match (target, project) {
                    (Some(target), None) => stop(&target, json).await,
                    (None, Some(project)) => stop_project(&project, json).await,
                    _ => CliOutcome::usage(TARGET_USAGE),
                }
            }
            TunnelCommand::StopAll { json } => stop_all(json).await,
            TunnelCommand::Status { json } => status(json).await,
        }
    })
}

/// What `tunnel start` / `tunnel stop` expect: one profile, or one project.
const TARGET_USAGE: &str =
    "expected a profile (name or UUID) or --project <name|id>";

/// `tunnel start <target>` — start a tunnel.
async fn start(target: &str, json: bool) -> CliOutcome {
    // Resolve the target *first*: a name that does not exist must not
    // start a daemon.
    let profiles = match load_profiles().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let profile = match find_profile(&profiles, target) {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };

    // `TunnelService::start` skips a disabled profile *silently*, so the
    // CLI has to check it itself — otherwise "started" would be a lie.
    //
    // **This check is a courtesy; the engine's answer is the
    // guarantee.** The two read the same thing from two different
    // places: this one reads the profile the CLI can see, the engine
    // reads its own copy when it starts the tunnel. Offline the two
    // reads are **seconds** apart — the CLI reads `profiles.json`, then
    // starts a daemon that reads it again — so the profile may be
    // disabled in between. The early check gives the friendly answer
    // without waiting for a daemon; the engine's answer below is what
    // makes the claim true (spec §7.2).
    if !profile.behavior.enabled {
        return CliOutcome::error(&AppError::ProfileDisabled {
            name: profile.name.clone(),
        });
    }

    // Starting a profile that is already running would orphan the first
    // ssh process: `start()` bumps the generation counter, and the first
    // observation task then drops every event from the original process.
    // The engine has no such guard, so it is the CLI's job (spec §7.2,
    // risk R8).
    match running_pid(&profile.id).await {
        Ok(Some(pid)) => {
            return CliOutcome::error(&AppError::ProfileAlreadyRunning {
                name: profile.name.clone(),
                pid,
            })
        }
        Ok(None) => {}
        Err(e) => return CliOutcome::error(&e),
    }

    // No engine yet? Start one — this is the command that needs a live
    // engine (spec §4.3).
    let mut link = match ensure_engine().await {
        Ok(l) => l,
        Err(e) => return CliOutcome::error(&e),
    };

    let value = match link
        .call(
            methods::START_TUNNEL,
            serde_json::json!({ "profile_id": profile.id.to_string() }),
        )
        .await
    {
        Ok(value) => value,
        Err(e) => return CliOutcome::error(&e),
    };

    // `start_tunnel` answers as soon as the ssh process is **spawned** —
    // the process can still die a moment later. The engine watches it and
    // writes down what happened; the CLI waits for that verdict and
    // reports it, instead of claiming a start that did not happen
    // (spec §8).
    //
    // **The answer is decoded with its errors.** A `null` is the engine
    // saying "I skipped this start" — a tunnel that was never started
    // must not be reported as started. A malformed answer is a *decode*
    // error: it is a different thing, and it is not folded into the
    // skip.
    let started = match decode_started(&value, &profile.name) {
        Ok(tunnel) => tunnel,
        Err(e) => return CliOutcome::error(&e),
    };

    if let Err(e) = confirm_started(&mut link, &profile, &started).await {
        return CliOutcome::error(&e);
    }

    if json {
        return CliOutcome::ok(json_line(&value));
    }
    match started.pid {
        Some(pid) => CliOutcome::ok(format!("started {} (pid {pid})\n", profile.name)),
        None => CliOutcome::ok(format!("started {}\n", profile.name)),
    }
}

/// What the engine's answer to `start_tunnel` means.
///
/// The engine answers `null` when it **skipped** the start — a disabled
/// profile, which `TunnelService::start` skips silently. Reporting
/// "started" for a tunnel that was never started is a lie a script
/// would believe (spec §7.2), so `null` is an error.
///
/// **A malformed answer is a different thing entirely.** It is a
/// decode error, and it is *not* folded into "the engine skipped the
/// start": the two say different things, and a caller has to be able
/// to tell them apart.
fn decode_started(value: &Value, name: &str) -> Result<Tunnel, AppError> {
    match decode(value.clone())? {
        Some(tunnel) => Ok(tunnel),
        None => Err(AppError::ProfileDisabled {
            name: name.to_string(),
        }),
    }
}

/// Wait for the tunnel's verdict on its own start — did the ssh process
/// survive?
///
/// The engine answers `start_tunnel` as soon as the process is spawned.
/// A process that dies right afterwards — the local port is taken, the
/// host refuses the key, the binary is broken — leaves the tunnel in a
/// state that says so, and the reason in `last_error`. The CLI waits a
/// little for that verdict and reports it (spec §8).
///
/// **The wait is bounded, and the bound is the price of an honest
/// answer.** A start that fails returns as soon as the verdict is there —
/// the poll is a few milliseconds apart, so a failure that is already
/// known is reported at once. A start that succeeds waits the whole
/// window: there is no earlier sign that the ssh process will stay up,
/// and a shorter window would report "started" for a tunnel that dies a
/// moment later. A failure that takes longer than the window is not
/// reported by `start` — the tunnel's own state still carries it, and
/// `tunnel status` shows it.
async fn confirm_started(
    link: &mut EngineLink,
    profile: &Profile,
    first: &Tunnel,
) -> Result<(), AppError> {
    // The tunnel the engine answered with is the first sample — it is
    // already the verdict when the process died before the answer was
    // built.
    if let Some(reason) = start_failure(first) {
        return Err(AppError::TunnelStartFailed {
            name: profile.name.clone(),
            reason,
        });
    }

    let deadline = std::time::Instant::now() + START_SETTLE_TIMEOUT;
    loop {
        let tunnels = list_tunnels(link).await?;
        if let Some(tunnel) = tunnels.iter().find(|t| t.profile_id == profile.id) {
            if let Some(reason) = start_failure(tunnel) {
                return Err(AppError::TunnelStartFailed {
                    name: profile.name.clone(),
                    reason,
                });
            }
        }
        if std::time::Instant::now() >= deadline {
            return Ok(());
        }
        tokio::time::sleep(START_POLL_INTERVAL).await;
    }
}

/// Why the tunnel did not come up — `None` when it did.
///
/// **The engine's state is the authority**, and it says what happened to
/// the ssh process:
///
/// - `Running` — the process is up. Nothing to report.
/// - `Error` — the process died badly. The reason is kept in
///   `last_error`.
/// - `Stopped` — the process is gone and nothing is coming back.
/// - `Reconnecting` — the process is gone and a retry is on its way. The
///   reason it went down is kept in `last_error`, so a tunnel that
///   *faulted* is reported — the user has to see why the tunnel is not
///   up. A tunnel that ended cleanly has no reason, and it is up as far
///   as the CLI is concerned (a retry is pending).
/// - `Stopping` — the user asked for it to stop; the process is still
///   winding down.
///
/// The reason is the engine's own wording ("ssh exited: code=Some(255)
/// signal=None") and it is passed on as it is.
fn start_failure(tunnel: &Tunnel) -> Option<String> {
    if let Some(reason) = tunnel.last_error.clone() {
        return Some(reason);
    }
    match tunnel.state {
        TunnelState::Error => Some("the ssh process failed".to_string()),
        TunnelState::Stopped => Some("the ssh process exited".to_string()),
        TunnelState::Starting
        | TunnelState::Running
        | TunnelState::Reconnecting
        | TunnelState::Stopping => None,
    }
}

/// `tunnel stop <target>` — stop a tunnel.
async fn stop(target: &str, json: bool) -> CliOutcome {
    let profiles = match load_profiles().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let profile = match find_profile(&profiles, target) {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };

    // Never start a daemon just to stop something: without an engine there
    // is nothing to stop (spec §7.2).
    let mut link = match EngineLink::open_existing().await {
        Ok(Some(link)) => link,
        Ok(None) => return not_running(profile, json),
        Err(e) => return CliOutcome::error(&e),
    };

    let tunnels = match list_tunnels(&mut link).await {
        Ok(t) => t,
        Err(e) => return CliOutcome::error(&e),
    };
    if !tunnels
        .iter()
        .any(|t| t.profile_id == profile.id && tunnel_is_running(t))
    {
        return not_running(profile, json);
    }

    match link
        .call(
            methods::STOP_TUNNEL,
            serde_json::json!({ "profile_id": profile.id.to_string() }),
        )
        .await
    {
        Ok(_) => {
            if json {
                CliOutcome::ok(json_line(&serde_json::json!({
                    "profile_id": profile.id.to_string(),
                    "stopped": true,
                })))
            } else {
                CliOutcome::ok(format!("stopped {}\n", profile.name))
            }
        }
        Err(e) => CliOutcome::error(&e),
    }
}

/// `tunnel start --project <name|id>` — start every tunnel of a project.
///
/// The group start goes through the engine's own `start_project`, which
/// walks [`crate::services::tunnel_service::TunnelService::start_many`] —
/// one profile after the other, through the same invariants a single start
/// goes through. Nothing here spawns ssh.
async fn start_project(target: &str, json: bool) -> CliOutcome {
    // The project is resolved *first*: a name that does not exist must not
    // start a daemon (the same rule `tunnel start <profile>` follows).
    let project = match resolve_project(target).await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };

    // No engine yet? Start one — this is the command that needs a live
    // engine (spec §4.3).
    let mut link = match ensure_engine().await {
        Ok(l) => l,
        Err(e) => return CliOutcome::error(&e),
    };

    let value = match link
        .call(
            methods::START_PROJECT,
            serde_json::json!({ "project_id": project.id.to_string() }),
        )
        .await
    {
        Ok(value) => value,
        Err(e) => return CliOutcome::error(&e),
    };
    project_report(&project.name, value, "started", json)
}

/// `tunnel stop --project <name|id>` — stop every tunnel of a project.
///
/// The group stop goes through the engine's own `stop_project`, so a
/// user-requested stop stays a user-requested stop and auto-reconnect cannot
/// bring a tunnel back.
async fn stop_project(target: &str, json: bool) -> CliOutcome {
    let project = match resolve_project(target).await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };

    // Never start a daemon just to stop something: without an engine there
    // is nothing to stop (spec §7.2).
    let mut link = match EngineLink::open_existing().await {
        Ok(Some(link)) => link,
        Ok(None) => return project_not_running(&project.name, json),
        Err(e) => return CliOutcome::error(&e),
    };

    let value = match link
        .call(
            methods::STOP_PROJECT,
            serde_json::json!({ "project_id": project.id.to_string() }),
        )
        .await
    {
        Ok(value) => value,
        Err(e) => return CliOutcome::error(&e),
    };
    project_report(&project.name, value, "stopped", json)
}

/// The project a `--project` value names.
///
/// [`crate::cli::load_projects`] answers from a running engine when there is
/// one and from the files when there is not — a name that matches nothing is
/// [`AppError::ProjectNotFound`], a runtime error (exit code 1).
async fn resolve_project(target: &str) -> Result<Project, AppError> {
    let projects = load_projects().await?;
    find_project(&projects, target).cloned()
}

/// The answer of a group start/stop — the engine's `RunReport`, summarized.
///
/// Every failure is printed with its reason: a report that only counted them
/// would leave the user without the one thing they need to act on. With
/// `--json` the report itself goes out, unchanged.
///
/// A project with no profiles is not an error — the engine answers with an
/// empty report, and so does this.
///
/// **A report with a failure is not a success.** The report goes out on
/// stdout either way, but the exit code says 1 when at least one tunnel
/// failed: the single-profile `tunnel start` exits 1 when its tunnel
/// fails, and a script reading the exit code must not be told that a
/// group where half the tunnels died worked.
fn project_report(name: &str, value: Value, verb: &str, json: bool) -> CliOutcome {
    let report: RunReport = match decode(value) {
        Ok(report) => report,
        Err(e) => return CliOutcome::error(&e),
    };
    let failed = report.failed.len();
    let stdout = if json {
        json_line(&serde_json::to_value(&report).unwrap_or(Value::Null))
    } else {
        let mut out = format!(
            "{verb} {} profile(s) in {name}, skipped {}, failed {}\n",
            report.changed.len(),
            report.skipped.len(),
            report.failed.len()
        );
        for failure in &report.failed {
            out.push_str(&format!("  {}: {}\n", failure.name, failure.error));
        }
        out
    };
    if failed == 0 {
        CliOutcome::ok(stdout)
    } else {
        CliOutcome::partial_failure(stdout, format!("{failed} profile(s) failed"))
    }
}

/// Stopping a project without an engine: nothing is running, so nothing is
/// stopped.
///
/// Idempotent on purpose, exactly like `tunnel stop` of a profile that is
/// not running — a script may call it without asking `status` first (spec
/// §7.2).
fn project_not_running(name: &str, json: bool) -> CliOutcome {
    if json {
        CliOutcome::ok(json_line(
            &serde_json::to_value(RunReport::default()).unwrap_or(Value::Null),
        ))
    } else {
        CliOutcome::ok(format!("project \"{name}\" has no running tunnels\n"))
    }
}

/// `tunnel stop-all` — stop every tunnel.
async fn stop_all(json: bool) -> CliOutcome {
    // Never start a daemon just to stop nothing.
    let mut link = match EngineLink::open_existing().await {
        Ok(Some(link)) => link,
        Ok(None) => return stopped_all(0, json),
        Err(e) => return CliOutcome::error(&e),
    };

    // **The engine reports the count**: it knows which tunnels it
    // stopped. A count taken here, before the call, would be a count of
    // the tunnels that happened to be running a moment ago — and a
    // tunnel that was waiting for its retry would be missing from it,
    // even though it is exactly the tunnel the stop cancels.
    match link
        .call(methods::STOP_ALL_TUNNELS, serde_json::json!({}))
        .await
    {
        Ok(value) => {
            let count = value.as_u64().unwrap_or(0) as usize;
            stopped_all(count, json)
        }
        Err(e) => CliOutcome::error(&e),
    }
}

/// The result of `tunnel stop-all`.
fn stopped_all(count: usize, json: bool) -> CliOutcome {
    if json {
        CliOutcome::ok(json_line(&serde_json::json!({ "stopped": count })))
    } else if count == 0 {
        CliOutcome::ok("no tunnels running\n".to_string())
    } else {
        CliOutcome::ok("stopped all tunnels\n".to_string())
    }
}

/// `tunnel status` — the tunnels, as a table.
async fn status(json: bool) -> CliOutcome {
    match EngineLink::open_existing().await {
        Ok(Some(mut link)) => {
            let tunnels = match list_tunnels(&mut link).await {
                Ok(t) => t,
                Err(e) => return CliOutcome::error(&e),
            };
            if json {
                CliOutcome::ok(json_line(&serde_json::to_value(&tunnels).unwrap_or(Value::Null)))
            } else {
                CliOutcome::ok(render_tunnels(&tunnels))
            }
        }
        // No engine — the degraded view: the PID registry the last engine
        // left behind (spec §7.2, risk R7).
        Ok(None) => {
            let entries = match load_managed_pids().await {
                Ok(e) => e,
                Err(e) => return CliOutcome::error(&e),
            };
            if json {
                CliOutcome::ok(json_line(&serde_json::to_value(&entries).unwrap_or(Value::Null)))
            } else {
                CliOutcome::ok(render_managed_pids(&entries))
            }
        }
        Err(e) => CliOutcome::error(&e),
    }
}

/// Stopping something that is not running is a success.
///
/// Idempotent on purpose: a script may call `stop` without asking `status`
/// first (spec §7.2).
fn not_running(profile: &Profile, json: bool) -> CliOutcome {
    if json {
        CliOutcome::ok(json_line(&serde_json::json!({
            "profile_id": profile.id.to_string(),
            "stopped": false,
            "reason": "not running",
        })))
    } else {
        CliOutcome::ok(format!("profile \"{}\" is not running\n", profile.name))
    }
}

/// The tunnels the engine knows about.
async fn list_tunnels(link: &mut EngineLink) -> Result<Vec<Tunnel>, AppError> {
    let value = link.call(methods::LIST_TUNNELS, serde_json::json!({})).await?;
    decode(value)
}

/// The pid of the tunnel running for `id` — `None` when nothing is.
///
/// **The engine's state is the authority.** The engine watches the ssh
/// process and writes down what happened to it — the state says whether a
/// tunnel is running, so the CLI does not have to guess.
///
/// Without an engine the persisted PID registry is the authority (spec
/// §7.2): it is what the last engine left behind, and the engine clears an
/// entry when the ssh process goes away.
///
/// **The pid is reported as it is — the CLI does not ask the kernel
/// whether it is still alive.** A pid that has been recycled belongs to
/// somebody else's process by then, and `kill(pid, 0)` answers "alive"
/// for it: a start would be refused for a process that is not ours, and
/// refused for good. A second definition of "is it running" — one that
/// says "running" for a process we do not own — is worse than the stale
/// pid it would be meant to catch.
///
/// **What the registry does get is swept** — see [`sweep_registry`]. The
/// sweep only removes entries whose process is *gone*: it can never call a
/// dead pid "running", and without it a stale entry would block a start
/// for good.
async fn running_pid(id: &Uuid) -> Result<Option<i32>, AppError> {
    match EngineLink::open_existing().await? {
        Some(mut link) => {
            let tunnels = list_tunnels(&mut link).await?;
            Ok(tunnels
                .into_iter()
                .find(|t| t.profile_id == *id && tunnel_is_running(t))
                .and_then(|t| t.pid))
        }
        None => {
            // The registry may carry the entries of an engine that died
            // — a crash, a reboot. Sweep them before it is consulted:
            // an entry whose process is gone must not block a start for
            // good (there would be no way to clear it).
            sweep_registry().await?;
            let entries = load_managed_pids().await?;
            Ok(entries
                .into_iter()
                .find(|e| e.profile_id == *id)
                .map(|e| e.pid))
        }
    }
}

/// Prune the PID registry of the entries whose process is gone.
///
/// **Only the dead entries are removed.** A live entry may belong to a
/// tunnel that is still forwarding — killing it here would break a
/// running tunnel. (The engine's own orphan sweep does kill the live
/// ones, but only the process that **owns** the engine may do that — see
/// [`crate::engine::reap_live_orphans`].)
///
/// An engine that died (a crash, a reboot) leaves its entries behind, and
/// offline the registry is the only authority: an entry for a process
/// that is gone would refuse every start, for good, with no way out.
///
/// The registry is only written when **no engine is running**: the
/// engine lock is taken for the sweep, and **every engine role holds
/// that lock for its whole lifetime** — the daemon (`cli/daemon.rs`) and
/// the GUI (`gui.rs`) alike — so this can never write behind an engine
/// that owns the file (spec §4.2). When the lock cannot be taken,
/// somebody else owns the file — and the engine sweeps the registry
/// itself when it starts.
async fn sweep_registry() -> Result<(), AppError> {
    let _lock = match acquire_write_lock(SWEEP_LOCK_TIMEOUT).await {
        Ok(lock) => lock,
        // Somebody else owns the file. An engine sweeps the registry
        // when it starts; another CLI is busy with it for a moment.
        Err(_) => return Ok(()),
    };

    let dir = crate::app_paths::app_data_dir();
    let store = crate::persistence::atomic_json_store::AtomicJsonStore::new(&dir).await?;
    let service = crate::services::managed_pid_service::ManagedPIDService::new(Arc::new(
        crate::persistence::managed_pid_dao::JsonManagedPIDDAO::new(store),
    ));
    match service.prune_dead_entries().await {
        Ok(swept) => {
            tracing::debug!(swept, "the pid registry was pruned");
        }
        Err(e) => {
            // The sweep is a clean-up, not a step the command cannot do
            // without: the registry stays the authority, and the command
            // goes on.
            tracing::warn!(error = %e, "the pid registry could not be pruned");
        }
    }
    Ok(())
}

/// The tunnels as a table.
fn render_tunnels(tunnels: &[Tunnel]) -> String {
    if tunnels.is_empty() {
        return "no tunnels running\n".to_string();
    }
    let rows: Vec<Vec<String>> = tunnels
        .iter()
        .map(|t| {
            vec![
                t.profile_id.to_string(),
                format!("{:?}", t.state),
                t.pid.map(|p| p.to_string()).unwrap_or_default(),
                t.started_at.map(|s| s.to_rfc3339()).unwrap_or_default(),
                t.last_error.clone().unwrap_or_default(),
            ]
        })
        .collect();
    render_table(
        &["PROFILE", "STATE", "PID", "STARTED", "LAST ERROR"],
        &rows,
    )
}

/// The PID registry as a table — the degraded view of the tunnel state.
fn render_managed_pids(entries: &[ManagedPID]) -> String {
    if entries.is_empty() {
        return "no tunnels running\n".to_string();
    }
    let rows: Vec<Vec<String>> = entries
        .iter()
        .map(|e| {
            vec![
                e.profile_id.to_string(),
                e.pid.to_string(),
                e.started_at.to_rfc3339(),
                e.exe_path.clone(),
            ]
        })
        .collect();
    render_table(&["PROFILE", "PID", "STARTED", "EXE"], &rows)
}

/// How long the CLI waits for the tunnel to report on its own start.
///
/// The ssh process can die a moment after it was spawned — the local port
/// is taken, the host refuses the key. The engine writes the verdict into
/// the tunnel's state, and the CLI waits for it here.
///
/// **One second** covers the failures that come up in the first moments:
/// a broken ssh, a refused key, a port that is taken. The cost is that a
/// start which succeeds waits the whole window — there is no earlier sign
/// that the ssh process will stay up.
const START_SETTLE_TIMEOUT: Duration = Duration::from_secs(1);

/// How often the tunnel's state is looked at while waiting for the
/// verdict.
///
/// Short enough that a failure that is already known is reported at once.
const START_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// How long to wait for the engine lock before sweeping the PID
/// registry without it.
///
/// The lock is free unless an engine is running — and an engine owns the
/// registry, so it sweeps it itself. The wait is short: the sweep is a
/// clean-up, and a command must not hang on it.
const SWEEP_LOCK_TIMEOUT: Duration = Duration::from_secs(1);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::RunFailure;

    #[test]
    fn a_tunnel_that_is_up_is_running() {
        // The **state** decides — the engine watches the ssh process and
        // writes down what happened to it.
        for state in [
            TunnelState::Starting,
            TunnelState::Running,
            TunnelState::Reconnecting,
            TunnelState::Stopping,
        ] {
            assert!(tunnel_is_running(&tunnel_in(state)), "{state:?} is running");
        }
    }

    #[test]
    fn a_tunnel_that_is_down_is_not_running() {
        // `Error` means the ssh process died — starting it again is safe,
        // and stopping it is a no-op.
        for state in [TunnelState::Stopped, TunnelState::Error] {
            assert!(!tunnel_is_running(&tunnel_in(state)), "{state:?} is not running");
        }
    }

    #[test]
    fn a_tunnel_that_is_up_did_not_fail() {
        for state in [TunnelState::Starting, TunnelState::Running] {
            assert_eq!(start_failure(&tunnel_in(state)), None, "{state:?}");
        }
    }

    #[test]
    fn a_tunnel_that_went_down_carries_the_reason() {
        // The reason the engine kept — it is what the CLI reports.
        let mut tunnel = tunnel_in(TunnelState::Reconnecting);
        tunnel.last_error = Some("ssh exited: code=Some(255) signal=None".to_string());
        assert_eq!(
            start_failure(&tunnel).as_deref(),
            Some("ssh exited: code=Some(255) signal=None")
        );

        // A tunnel that failed without a reason still failed.
        let failed = tunnel_in(TunnelState::Error);
        assert!(start_failure(&failed).is_some(), "{failed:?}");
    }

    #[test]
    fn a_tunnel_whose_process_is_gone_did_not_start() {
        // The ssh process is gone and nothing is coming back.
        let stopped = tunnel_in(TunnelState::Stopped);
        assert!(start_failure(&stopped).is_some(), "{stopped:?}");
    }

    #[test]
    fn a_tunnel_that_is_waiting_for_its_retry_is_not_a_failure() {
        // The process ended cleanly — there is no fault to report, and a
        // retry is on its way.
        let reconnecting = tunnel_in(TunnelState::Reconnecting);
        assert_eq!(start_failure(&reconnecting), None, "{reconnecting:?}");
    }

    #[test]
    fn a_skipped_start_is_not_a_started_tunnel() {
        // The engine answers `null` when it skipped the start — a
        // disabled profile. "started" for a tunnel that was never
        // started is a lie (spec §7.2).
        let err = decode_started(&Value::Null, "demo").expect_err("a skipped start");
        match err {
            AppError::ProfileDisabled { name } => assert_eq!(name, "demo"),
            other => panic!("expected \"disabled\", got {other:?}"),
        }
    }

    #[test]
    fn a_malformed_answer_is_not_a_skipped_start() {
        // A broken answer is a **decode error** — a different thing, and
        // it is not folded into "the engine skipped the start".
        let err = decode_started(&serde_json::json!({ "nope": 1 }), "demo")
            .expect_err("a broken answer");
        assert_eq!(err.kind(), "Decode", "got: {err:?}");
    }

    #[test]
    fn a_started_tunnel_is_decoded() {
        let tunnel = tunnel_in(TunnelState::Running);
        let value = serde_json::to_value(&tunnel).unwrap();
        let decoded = decode_started(&value, "demo").expect("a started tunnel");
        assert_eq!(decoded.state, TunnelState::Running);
    }

    /// A report with a failure is **not** a success — the exit code says
    /// so, and the report still goes out on stdout.
    #[test]
    fn a_group_report_with_a_failure_is_not_a_success() {
        let report = RunReport {
            changed: vec!["good".to_string()],
            skipped: vec![],
            failed: vec![RunFailure {
                name: "doomed".to_string(),
                error: "the ssh process failed".to_string(),
            }],
        };
        let value = serde_json::to_value(&report).unwrap();

        let outcome = project_report("payments", value, "started", false);
        assert_eq!(outcome.exit_code, 1);
        // The report is still the answer: the counts and the reason.
        assert!(
            outcome.stdout.contains("started 1 profile(s) in payments"),
            "stdout: {}",
            outcome.stdout
        );
        assert!(
            outcome.stdout.contains("doomed: the ssh process failed"),
            "stdout: {}",
            outcome.stdout
        );
    }

    /// The JSON answer keeps the report — only the exit code changes.
    #[test]
    fn a_failed_json_group_report_is_not_a_success() {
        let report = RunReport {
            changed: vec![],
            skipped: vec![],
            failed: vec![RunFailure {
                name: "doomed".to_string(),
                error: "boom".to_string(),
            }],
        };
        let value = serde_json::to_value(&report).unwrap();

        let outcome = project_report("payments", value, "started", true);
        assert_eq!(outcome.exit_code, 1);
        let parsed: Value = serde_json::from_str(outcome.stdout.trim()).unwrap();
        assert_eq!(parsed["failed"][0]["name"], "doomed");
    }

    /// A report with only `changed` and `skipped` is a success — nothing
    /// failed.
    #[test]
    fn a_group_report_without_a_failure_is_a_success() {
        let report = RunReport {
            changed: vec!["good".to_string()],
            skipped: vec!["busy".to_string()],
            failed: vec![],
        };
        let value = serde_json::to_value(&report).unwrap();

        let outcome = project_report("payments", value, "stopped", false);
        assert_eq!(outcome.exit_code, 0);
        assert!(
            outcome.stdout.contains("stopped 1 profile(s) in payments"),
            "stdout: {}",
            outcome.stdout
        );
        assert!(outcome.stderr.is_empty(), "stderr: {}", outcome.stderr);
    }

    fn tunnel_in(state: TunnelState) -> Tunnel {
        Tunnel {
            profile_id: Uuid::nil(),
            state,
            pid: Some(1),
            started_at: None,
            stopped_at: None,
            last_error: None,
        }
    }
}
