//! The `tunnel` subcommand.
//!
//! Tunnel commands never touch the engine directly: they ask whoever owns
//! it — the GUI app or the headless daemon — over IPC. When nobody owns it,
//! a daemon is started on demand, but **only** for a command that really
//! needs a live engine: a command that can answer from the files alone must
//! not leave a background process behind (spec §4.3, §7.2).

use crate::cli::command::TunnelCommand;
use crate::cli::engine_link::{ensure_engine, EngineLink};
use crate::cli::output::{json_line, render_table};
use crate::cli::resolve::find_profile;
use crate::cli::{block_on, decode, load_managed_pids, load_profiles, CliOutcome};
use crate::domain::{ManagedPID, Profile, Tunnel, TunnelState};
use crate::error::AppError;
use crate::ipc::method as methods;
use serde_json::Value;
use uuid::Uuid;

/// Run the `tunnel` subcommand.
///
/// Builds a tokio runtime of its own — see [`crate::cli::run`]: this must
/// not be called from inside another runtime.
pub fn run(cmd: TunnelCommand) -> CliOutcome {
    block_on(async move {
        match cmd {
            TunnelCommand::Start { target, json } => start(&target, json).await,
            TunnelCommand::Stop { target, json } => stop(&target, json).await,
            TunnelCommand::StopAll { json } => stop_all(json).await,
            TunnelCommand::Status { json } => status(json).await,
        }
    })
}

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

    // `TunnelService::start` skips a disabled profile *silently*, so the CLI
    // has to check it itself — otherwise "started" would be a lie.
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

    if json {
        return CliOutcome::ok(json_line(&value));
    }
    // `start_tunnel` answers `null` for a profile the engine skipped.
    match serde_json::from_value::<Option<Tunnel>>(value).ok().flatten() {
        Some(tunnel) => match tunnel.pid {
            Some(pid) => CliOutcome::ok(format!("started {} (pid {pid})\n", profile.name)),
            None => CliOutcome::ok(format!("started {}\n", profile.name)),
        },
        None => CliOutcome::ok(format!("started {}\n", profile.name)),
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
        .any(|t| t.profile_id == profile.id && is_running(t))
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

/// `tunnel stop-all` — stop every tunnel.
async fn stop_all(json: bool) -> CliOutcome {
    // Never start a daemon just to stop nothing.
    let mut link = match EngineLink::open_existing().await {
        Ok(Some(link)) => link,
        Ok(None) => return stopped_all(0, json),
        Err(e) => return CliOutcome::error(&e),
    };

    // How many tunnels are running — the JSON payload says how many were
    // stopped.
    let count = match list_tunnels(&mut link).await {
        Ok(tunnels) => tunnels.iter().filter(|t| is_running(t)).count(),
        Err(e) => return CliOutcome::error(&e),
    };

    match link
        .call(methods::STOP_ALL_TUNNELS, serde_json::json!({}))
        .await
    {
        Ok(_) => stopped_all(count, json),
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
/// The engine is the authority. Without one, the persisted PID registry is
/// the degraded view (spec §7.2).
///
/// **A process that is gone does not count.** The engine's tunnel state can
/// lag behind reality — its observation task only learns that the ssh
/// process died if the process manager reports the exit — and a start must
/// not be blocked by a pid that no longer exists. What the check really
/// protects against is a *live* ssh process being orphaned by a second
/// start, and a dead one cannot be orphaned.
async fn running_pid(id: &Uuid) -> Result<Option<i32>, AppError> {
    let pid = match EngineLink::open_existing().await? {
        Some(mut link) => {
            let tunnels = list_tunnels(&mut link).await?;
            tunnels
                .into_iter()
                .find(|t| t.profile_id == *id && is_running(t))
                .and_then(|t| t.pid)
        }
        None => {
            let entries = load_managed_pids().await?;
            entries
                .into_iter()
                .find(|e| e.profile_id == *id)
                .map(|e| e.pid)
        }
    };
    Ok(pid.filter(|p| process_is_alive(*p)))
}

/// Is this ssh process still alive?
///
/// `kill(pid, 0)` asks the kernel about a process without signalling it:
/// it succeeds while the process exists and fails with `ESRCH` once it is
/// gone.
#[cfg(unix)]
fn process_is_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 does not signal anything — it only asks the kernel
    // whether the process exists.
    let rc = unsafe { crate::ssh::ssh_process_manager::libc_kill(pid, 0) };
    if rc == 0 {
        return true;
    }
    // `EPERM` means the process is there but belongs to another user: it is
    // alive, and definitely not ours to replace. (`EPERM` is 1 on every
    // Unix platform.)
    std::io::Error::last_os_error().raw_os_error() == Some(1)
}

/// Without a way to ask, assume the process is alive.
///
/// The safe direction: a live process must not be orphaned, so refusing to
/// start is the answer that cannot hurt.
#[cfg(not(unix))]
fn process_is_alive(_pid: i32) -> bool {
    true
}

/// Does this tunnel still have a live ssh process?
///
/// `Stopped` and `Error` do not: the process is gone, or never came up.
/// `Stopping` does — the user asked for it to stop, but the process is
/// still around, and starting it again would orphan it.
fn is_running(tunnel: &Tunnel) -> bool {
    matches!(
        tunnel.state,
        TunnelState::Starting
            | TunnelState::Running
            | TunnelState::Reconnecting
            | TunnelState::Stopping
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tunnel_with_a_live_process_is_running() {
        for state in [
            TunnelState::Starting,
            TunnelState::Running,
            TunnelState::Reconnecting,
            TunnelState::Stopping,
        ] {
            assert!(is_running(&tunnel_in(state)), "{state:?} is running");
        }
    }

    #[test]
    fn a_tunnel_without_a_live_process_is_not_running() {
        // `Error` means the ssh process died — starting it again is safe,
        // and stopping it is a no-op.
        for state in [TunnelState::Stopped, TunnelState::Error] {
            assert!(!is_running(&tunnel_in(state)), "{state:?} is not running");
        }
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

    /// The liveness check is what keeps a stale pid from blocking a start.
    #[cfg(unix)]
    #[test]
    fn a_live_process_is_alive_and_a_dead_one_is_not() {
        // A process that is certainly gone.
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let dead_pid = gone.id() as i32;
        gone.wait().unwrap();
        assert!(!process_is_alive(dead_pid), "pid {dead_pid} is gone");

        // A process that is certainly there.
        let mut alive = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let live_pid = alive.id() as i32;
        assert!(process_is_alive(live_pid), "pid {live_pid} is running");
        let _ = alive.kill();
        let _ = alive.wait();

        // A pid that cannot exist.
        assert!(!process_is_alive(0));
        assert!(!process_is_alive(-1));
    }
}
