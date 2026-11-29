use crate::error::AppError;
use crate::posix;
use crate::ssh::ssh_command_builder::SshCommand;
use async_trait::async_trait;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum SshEvent {
    Stdout(String),
    Stderr(String),
    Terminated { exit_code: Option<i32>, signal: Option<i32> },
}

/// Handle to a spawned SSH process. Mirrors `SSHProcessHandle` from the Swift engine.
///
/// The **child itself belongs to the reaper task** inside
/// [`SshProcessManager`]: the reaper waits for it and reports the exit on
/// the event channel. The handle carries only what the caller needs to
/// observe the process — its id, its pid, and the events.
pub struct SshProcessHandle {
    pub id: Uuid,
    pub pid: Option<i32>,
    pub events: mpsc::Receiver<SshEvent>,
}

impl SshProcessHandle {
    pub fn events(&mut self) -> &mut mpsc::Receiver<SshEvent> {
        &mut self.events
    }
}

#[async_trait]
pub trait SshProcessManaging: Send + Sync {
    async fn launch(&self, profile_id: Uuid, cmd: SshCommand) -> Result<SshProcessHandle, AppError>;
    async fn terminate(&self, profile_id: Uuid) -> Result<(), AppError>;
    /// Terminate **one specific process** — the one a handle refers to.
    ///
    /// `terminate` kills whatever is registered for the profile, and
    /// that is not necessarily the process the caller has in hand: a
    /// newer process may have taken the slot in the meantime. A caller
    /// that just spawned a process and wants *that* one gone asks for
    /// it by pid.
    async fn terminate_pid(&self, profile_id: Uuid, pid: i32) -> Result<(), AppError>;
    async fn terminate_all(&self) -> Result<(), AppError>;
    fn terminate_all_now(&self);
}

pub struct SshProcessManager {
    /// Track only running PIDs (not full handles) — needed for `terminate`'s
    /// SIGTERM and for `terminate_all_now`'s synchronous kill. The `Child`
    /// belongs to the reaper task; the manager only needs to know the pid.
    ///
    /// The map is behind an `Arc` because the reaper task — which outlives
    /// `launch` — has to remove the pid when the process is gone.
    live_pids: Arc<tokio::sync::Mutex<std::collections::HashMap<Uuid, i32>>>,
}

impl SshProcessManager {
    pub fn new() -> Self {
        Self {
            live_pids: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }
}

/// How long a politely-stopped ssh process is given to go away before it
/// is killed.
const TERM_GRACE: Duration = Duration::from_secs(5);

/// How often the process is checked while it is winding down.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[async_trait]
impl SshProcessManaging for SshProcessManager {
    async fn launch(&self, profile_id: Uuid, cmd: SshCommand) -> Result<SshProcessHandle, AppError> {
        debug!(profile_id = %profile_id, "spawning ssh");
        let mut command = Command::new(&cmd.executable);
        command
            .args(&cmd.arguments)
            .current_dir(&cmd.working_directory)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // The ssh child leads its own process group, so a group kill takes
        // the helpers it spawned (a `ProxyCommand`, say) with it. It also
        // keeps the tunnel out of the terminal's foreground group: the
        // engine supervises the process, not the terminal.
        #[cfg(unix)]
        command.process_group(0);
        for (k, v) in &cmd.environment {
            if !v.is_empty() {
                command.env(k, v);
            }
        }

        let mut child = command.spawn().map_err(|e| AppError::SshSpawnFailed { underlying: e.to_string() })?;
        let pid = child.id().unwrap_or(0);
        let stdout = child.stdout.take().ok_or_else(|| AppError::SshSpawnFailed { underlying: "no stdout".to_string() })?;
        let stderr = child.stderr.take().ok_or_else(|| AppError::SshSpawnFailed { underlying: "no stderr".to_string() })?;

        let (tx, rx) = mpsc::channel::<SshEvent>(256);

        // Track the PID **before** the reaper starts: the reaper removes it
        // again when the process is gone, and it must not remove a pid that
        // was never there.
        if pid > 0 {
            self.live_pids.lock().await.insert(profile_id, pid as i32);
        }

        // stdout reader
        let tx2 = tx.clone();
        let tx_stdout = tx.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if tx_stdout.send(SshEvent::Stdout(line)).await.is_err() { break; }
            }
        });

        // stderr reader
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if tx2.send(SshEvent::Stderr(line)).await.is_err() { break; }
            }
        });

        // The **reaper** owns the child: it waits for it and reports the
        // exit. Without it nothing ever learns that the ssh process died —
        // the tunnel would stay `Running` forever, holding a pid that no
        // longer exists.
        //
        // The reaper sends on **this launch's own channel**, so the events
        // of a process that has been replaced still land on the old
        // channel and are still dropped by the observation task's
        // generation check. The invariant is untouched.
        let live_pids = self.live_pids.clone();
        let reaper_tx = tx.clone();
        tokio::spawn(async move {
            let status = child.wait().await;

            // The process is gone: stop tracking its pid — unless a newer
            // process has taken the slot in the meantime.
            {
                let mut pids = live_pids.lock().await;
                if pids.get(&profile_id) == Some(&(pid as i32)) {
                    pids.remove(&profile_id);
                }
            }

            let (exit_code, signal) = match status {
                Ok(status) => (status.code(), exit_signal(&status)),
                Err(e) => {
                    warn!(profile_id = %profile_id, error = %e, "cannot wait for the ssh process");
                    (None, None)
                }
            };
            debug!(profile_id = %profile_id, ?exit_code, ?signal, "ssh exited");
            let _ = reaper_tx.send(SshEvent::Terminated { exit_code, signal }).await;
        });

        Ok(SshProcessHandle { id: profile_id, pid: Some(pid as i32), events: rx })
    }

    async fn terminate(&self, profile_id: Uuid) -> Result<(), AppError> {
        let pid = { self.live_pids.lock().await.get(&profile_id).copied() };
        let Some(pid) = pid else {
            // Nothing is tracked for this profile — there is no process to
            // stop. (It may already be gone: the reaper removed it.)
            return Ok(());
        };
        terminate_pid_and_wait(&self.live_pids, profile_id, pid).await;
        Ok(())
    }

    async fn terminate_pid(&self, profile_id: Uuid, pid: i32) -> Result<(), AppError> {
        // A pid of zero is not a process: signalling it would hit the
        // caller's own process group.
        if pid <= 0 {
            return Ok(());
        }
        terminate_pid_and_wait(&self.live_pids, profile_id, pid).await;
        Ok(())
    }

    async fn terminate_all(&self) -> Result<(), AppError> {
        let pids: Vec<(Uuid, i32)> = {
            self.live_pids
                .lock()
                .await
                .iter()
                .map(|(id, pid)| (*id, *pid))
                .collect()
        };
        // Concurrently: stopping ten tunnels must not take ten times the
        // grace period.
        let mut tasks = Vec::with_capacity(pids.len());
        for (id, pid) in pids {
            let live_pids = self.live_pids.clone();
            tasks.push(tokio::spawn(async move {
                terminate_pid_and_wait(&live_pids, id, pid).await;
            }));
        }
        for task in tasks {
            let _ = task.await;
        }
        Ok(())
    }

    fn terminate_all_now(&self) {
        // Sync best-effort SIGKILL on all tracked PIDs. The process group is
        // killed as well as the process itself: the ssh child is the leader
        // of its own group, so the group kill takes its children with it.
        if let Ok(mut pids) = self.live_pids.try_lock() {
            for (_id, pid) in pids.drain() {
                // SAFETY: the pids are the ones we spawned.
                unsafe {
                    posix::kill(-pid, posix::SIGKILL);
                    posix::kill(pid, posix::SIGKILL);
                }
            }
        }
    }
}

/// SIGTERM → wait → SIGKILL.
///
/// The polite way first: an ssh that is in the middle of a port forward
/// gets the chance to close it. A process that does not go away within
/// [`TERM_GRACE`] is killed.
///
/// **The process group is signalled as well**, exactly like the hard kill
/// in `terminate_all_now`: the ssh child leads its own group, so the group
/// signal takes the helpers it spawned (a `ProxyCommand`, say) with it.
/// Signalling only the ssh process would leave those helpers behind — the
/// graceful path has to mean the same thing as the hard one.
async fn terminate_pid_and_wait(
    live_pids: &Arc<tokio::sync::Mutex<std::collections::HashMap<Uuid, i32>>>,
    profile_id: Uuid,
    pid: i32,
) {
    // SAFETY: the pid is one we spawned — and the leader of the group it
    // leads.
    unsafe {
        posix::kill(-pid, posix::SIGTERM);
        posix::kill(pid, posix::SIGTERM);
    }

    let deadline = std::time::Instant::now() + TERM_GRACE;
    while std::time::Instant::now() < deadline {
        if process_is_gone(live_pids, profile_id, pid).await {
            return;
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }

    // It did not go away — kill it.
    warn!(profile_id = %profile_id, pid, "the ssh process ignored SIGTERM — killing it");
    // SAFETY: the pid is one we spawned — and the leader of its group.
    unsafe {
        posix::kill(-pid, posix::SIGKILL);
        posix::kill(pid, posix::SIGKILL);
    }
}

/// Has the process gone away?
///
/// The manager still tracks the pid until the reaper has reaped the child,
/// so "still tracked" means "not gone yet" — even though the process may
/// already be a zombie.
async fn process_is_gone(
    live_pids: &Arc<tokio::sync::Mutex<std::collections::HashMap<Uuid, i32>>>,
    profile_id: Uuid,
    pid: i32,
) -> bool {
    let tracked = { live_pids.lock().await.get(&profile_id).copied() };
    if tracked == Some(pid) {
        // The reaper has not reaped it yet.
        return false;
    }
    // Not tracked any more — either it was never ours, or a newer process
    // took the slot. Ask the kernel.
    !posix::process_is_alive(pid)
}

/// The signal that killed the process, if any.
#[cfg(unix)]
fn exit_signal(status: &std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

/// No signals on this platform — a process either exited or it did not.
#[cfg(not(unix))]
fn exit_signal(_status: &std::process::ExitStatus) -> Option<i32> {
    None
}
