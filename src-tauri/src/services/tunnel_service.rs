use crate::domain::{Tunnel, TunnelState};
use crate::error::AppError;
use crate::services::managed_pid_service::ManagedPIDService;
use crate::services::profile_service::ProfileService;
use crate::services::reconnect_service::{ReconnectDecision, ReconnectService};
use crate::ssh::ssh_command_builder::SshCommandBuilder;
use crate::ssh::ssh_process_manager::{SshEvent, SshProcessHandle, SshProcessManaging};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};
use tracing::{info, warn};
use uuid::Uuid;

/// TunnelService — tunnel lifecycle orchestrator. Mirrors Swift engine `TunnelService`.
pub struct TunnelService {
    profile_service: Arc<RwLock<ProfileService>>,
    ssh_manager: Arc<dyn SshProcessManaging>,
    reconnect: Arc<ReconnectService>,
    managed_pid: Arc<ManagedPIDService>,

    /// Wrapped in `Arc` so observation tasks can clone the handle.
    tunnels: Arc<Mutex<HashMap<Uuid, Tunnel>>>,
    /// Per-profile "generation" counter — incremented at start. Observation tasks
    /// check this in handleProcessExit to drop stale events from previous processes.
    generations: Arc<Mutex<HashMap<Uuid, u64>>>,
    /// Set of profile IDs whose user explicitly requested stop. Observation
    /// tasks early-return when this contains the profile.
    user_requested_stop: Arc<Mutex<std::collections::HashSet<Uuid>>>,
}

impl TunnelService {
    pub fn new(
        profile_service: Arc<RwLock<ProfileService>>,
        ssh_manager: Arc<dyn SshProcessManaging>,
        reconnect: Arc<ReconnectService>,
        managed_pid: Arc<ManagedPIDService>,
    ) -> Self {
        Self {
            profile_service,
            ssh_manager,
            reconnect,
            managed_pid,
            tunnels: Arc::new(Mutex::new(HashMap::new())),
            generations: Arc::new(Mutex::new(HashMap::new())),
            user_requested_stop: Arc::new(Mutex::new(std::collections::HashSet::new())),
        }
    }

    pub async fn list(&self) -> Vec<Tunnel> {
        let t = self.tunnels.lock().await;
        t.values().cloned().collect()
    }

    pub async fn get(&self, id: &Uuid) -> Option<Tunnel> {
        self.tunnels.lock().await.get(id).cloned()
    }

    /// Start the tunnel of a profile.
    ///
    /// The `&Arc<Self>` is what lets the observation task restart the tunnel
    /// by itself when the ssh process dies (see [`TunnelService::reconnect`]).
    pub async fn start(self: &Arc<Self>, profile_id: Uuid) -> Result<(), AppError> {
        // Defense-in-depth: clear stale user_stop flag
        self.reconnect.mark_user_stop(profile_id, false).await;
        self.user_requested_stop.lock().await.remove(&profile_id);

        match self.launch(profile_id, None).await? {
            Some((handle, generation)) => self.observe(handle, profile_id, generation),
            // A disabled profile is skipped silently — the GUI relies on
            // it (the command answers "nothing was started").
            None => {}
        }
        Ok(())
    }

    /// Launch the ssh process of a profile.
    ///
    /// `expected_generation` — when it is set, the launch is abandoned
    /// unless the profile's generation still matches. It is how the
    /// reconnect path knows that nobody has restarted the tunnel by hand in
    /// the meantime: without it a reconnect and a manual start could both
    /// spawn an ssh process, and the first one would be orphaned.
    ///
    /// Returns the process handle and the generation it belongs to — the
    /// caller watches the process with [`TunnelService::observe`].
    async fn launch(
        &self,
        profile_id: Uuid,
        expected_generation: Option<u64>,
    ) -> Result<Option<(SshProcessHandle, u64)>, AppError> {
        let profile = {
            let ps = self.profile_service.read().await;
            ps.get(&profile_id).await.ok_or_else(|| AppError::ProfileNotFound { id: profile_id.to_string() })?
        };
        if !profile.behavior.enabled {
            info!(profile_id = %profile_id, "profile disabled, skipping start");
            return Ok(None);
        }

        // Build command
        let cmd = SshCommandBuilder::new()
            .build(&profile)
            .map_err(|e| AppError::SshConfigResolutionFailed { alias: profile.ssh_host_alias.clone(), reason: e })?;
        let exe_path = cmd.executable.clone();

        // Bump generation BEFORE launching
        let generation = {
            let mut g = self.generations.lock().await;
            let cur = g.get(&profile_id).copied().unwrap_or(0);
            if let Some(expected) = expected_generation {
                if cur != expected {
                    // Somebody else has restarted this profile in the
                    // meantime — their ssh process is the live one.
                    info!(profile_id = %profile_id, "the tunnel was restarted already — not reconnecting");
                    return Ok(None);
                }
            }
            let next = cur + 1;
            g.insert(profile_id, next);
            next
        };

        let handle = self.ssh_manager.launch(profile_id, cmd).await?;
        let pid = handle.pid;

        // Track managed PID
        if let Some(pid) = pid {
            self.managed_pid.track(pid, exe_path, profile_id).await.ok();
        }

        // Update tunnel state
        {
            let mut tunnels = self.tunnels.lock().await;
            tunnels.insert(profile_id, Tunnel {
                profile_id,
                state: TunnelState::Running,
                pid,
                started_at: Some(chrono::Utc::now()),
                stopped_at: None,
                last_error: None,
            });
        }

        Ok(Some((handle, generation)))
    }

    /// Watch an ssh process and record what happens to it.
    ///
    /// The task ends with the process: when the ssh process exits, the
    /// tunnel is closed out and — unless the user asked for the stop — the
    /// profile may be brought back (see [`TunnelService::reconnect`]).
    ///
    /// **The generation travels with the task.** The events of a process
    /// that has been replaced still arrive here, and they are dropped: the
    /// generation of the task no longer matches the profile's, so the dead
    /// first process cannot flip the state of the live one.
    fn observe(self: &Arc<Self>, mut handle: SshProcessHandle, profile_id: Uuid, generation: u64) {
        let reconn = self.reconnect.clone();
        let managed = self.managed_pid.clone();
        let tunnels = self.tunnels.clone();
        let generations = self.generations.clone();
        let user_stopped = self.user_requested_stop.clone();
        let profile_service = self.profile_service.clone();
        let service = Arc::clone(self);
        let pid = handle.pid;

        tokio::spawn(async move {
            while let Some(event) = handle.events.recv().await {
                match event {
                    SshEvent::Stdout(line) => {
                        tracing::debug!("ssh stdout: {}", line);
                    }
                    SshEvent::Stderr(line) => {
                        tracing::debug!("ssh stderr: {}", line);
                    }
                    SshEvent::Terminated { exit_code, signal } => {
                        // A stale process: its events belong to a launch
                        // that has been replaced. Dropping them here — before
                        // **any** state write — is what keeps a dead first
                        // process from flipping the state of the live one.
                        let current_gen = generations.lock().await.get(&profile_id).copied().unwrap_or(0);
                        if current_gen != generation { return; }

                        // The ssh process is gone — it must not stay in the
                        // registry, or the next engine would sweep a pid
                        // that is still in use.
                        if let Some(pid) = pid { managed.clear(pid).await.ok(); }

                        // Did the user ask for this? The flag is consumed
                        // here — this is the only place that reads it.
                        let user_stopped = user_stopped.lock().await.remove(&profile_id);

                        let success = exit_code == Some(0);
                        let now = chrono::Utc::now();
                        {
                            let mut t = tunnels.lock().await;
                            if let Some(tunnel) = t.get_mut(&profile_id) {
                                if user_stopped {
                                    // The user asked for it — a clean stop.
                                    tunnel.mark_stopped(now);
                                } else {
                                    tunnel.state = if success { TunnelState::Stopped } else { TunnelState::Error };
                                    tunnel.stopped_at = Some(now);
                                    tunnel.pid = None;
                                    tunnel.last_error = if !success { Some(format!("ssh exited: code={exit_code:?} signal={signal:?}")) } else { None };
                                }
                            }
                        }

                        // The user asked for it — do not bring it back.
                        if user_stopped { return; }

                        if !success {
                            // The profile may want to be brought back.
                            let profile = { profile_service.read().await.get(&profile_id).await };
                            if let Some(p) = profile {
                                if p.behavior.auto_reconnect {
                                    let decision = reconn.on_process_exited(profile_id).await;
                                    if let ReconnectDecision::Reconnect { after_ms } = decision {
                                        let service = Arc::clone(&service);
                                        let generation = current_gen;
                                        tokio::spawn(async move {
                                            service.reconnect(profile_id, generation, after_ms).await;
                                        });
                                    }
                                }
                            }
                        }
                        return;
                    }
                }
            }
        });
    }

    /// Bring a tunnel back after its ssh process died.
    ///
    /// Three things have to hold, or the tunnel stays down:
    ///
    /// - the user has not stopped it in the meantime,
    /// - the profile still exists, is enabled and still wants reconnects,
    /// - its generation has not moved — somebody else has not restarted it.
    async fn reconnect(self: &Arc<Self>, profile_id: Uuid, generation: u64, after_ms: u64) {
        tokio::time::sleep(Duration::from_millis(after_ms)).await;

        if self.user_requested_stop.lock().await.contains(&profile_id) {
            info!(profile_id = %profile_id, "auto-reconnect cancelled: the user stopped the tunnel");
            return;
        }

        let profile = { self.profile_service.read().await.get(&profile_id).await };
        let Some(profile) = profile else { return };
        if !profile.behavior.enabled || !profile.behavior.auto_reconnect { return; }

        // Only a tunnel that is still down may be brought back.
        let state = { self.tunnels.lock().await.get(&profile_id).map(|t| t.state) };
        if !matches!(state, Some(TunnelState::Error)) {
            info!(profile_id = %profile_id, "auto-reconnect cancelled: the tunnel is not down any more");
            return;
        }

        info!(profile = %profile.name, "auto-reconnect starting");
        match self.launch(profile_id, Some(generation)).await {
            Ok(Some((handle, generation))) => {
                self.observe(handle, profile_id, generation);
                // The backoff starts over for the next failure.
                self.reconnect.cancel(profile_id).await;
            }
            // Somebody else got there first, or the profile was disabled in
            // the meantime.
            Ok(None) => {}
            Err(e) => {
                warn!(profile = %profile.name, error = %e, "auto-reconnect failed");
            }
        }
    }

    /// Stop the tunnel of a profile.
    ///
    /// The promise is that the ssh process is gone when this returns: the
    /// process is signalled, and the tunnel is waited for — **bounded** — to
    /// reach `Stopped`. A stop that cannot be carried out says so instead
    /// of reporting a success.
    pub async fn stop(self: &Arc<Self>, profile_id: Uuid) -> Result<(), AppError> {
        // The user asked for it: nothing may bring this tunnel back. The
        // flag is set *before* the state is looked at, so that a `.terminated`
        // event racing with this call is seen as a user-requested stop.
        self.user_requested_stop.lock().await.insert(profile_id);
        self.reconnect.mark_user_stop(profile_id, true).await;
        self.reconnect.cancel(profile_id).await;

        // What is the tunnel doing right now?
        let state = { self.tunnels.lock().await.get(&profile_id).map(|t| t.state) };
        match state {
            // Nothing was ever started for this profile.
            None => return Ok(()),
            // Already stopped — stopping it again is a no-op.
            Some(TunnelState::Stopped) => return Ok(()),
            // The ssh process is already gone; only the state is stale.
            Some(TunnelState::Error) => {
                let mut tunnels = self.tunnels.lock().await;
                if let Some(tunnel) = tunnels.get_mut(&profile_id) {
                    tunnel.mark_stopped(chrono::Utc::now());
                }
                return Ok(());
            }
            Some(_) => {}
        }

        // SIGTERM (and SIGKILL if the process does not go away).
        self.ssh_manager.terminate(profile_id).await?;

        // `Stopping` — unless the process already died while we were
        // signalling it, in which case the observation task has said
        // `Stopped` already.
        {
            let mut tunnels = self.tunnels.lock().await;
            if let Some(tunnel) = tunnels.get_mut(&profile_id) {
                if tunnel.state != TunnelState::Stopped {
                    tunnel.mark_stopping();
                }
            }
        }

        // Wait — bounded — for the tunnel to actually stop.
        self.wait_for_stopped(profile_id).await
    }

    /// Wait for the tunnel to reach `Stopped`.
    ///
    /// The observation task does the state change, when the reaper reports
    /// that the ssh process is gone.
    async fn wait_for_stopped(&self, profile_id: Uuid) -> Result<(), AppError> {
        let deadline = std::time::Instant::now() + STOP_TIMEOUT;
        loop {
            let state = { self.tunnels.lock().await.get(&profile_id).map(|t| t.state) };
            match state {
                Some(TunnelState::Stopped) | None => return Ok(()),
                _ => {}
            }
            if std::time::Instant::now() >= deadline {
                return Err(AppError::TunnelStopTimeout {
                    profile_id: profile_id.to_string(),
                    timeout_ms: STOP_TIMEOUT.as_millis() as u64,
                });
            }
            tokio::time::sleep(STOP_POLL_INTERVAL).await;
        }
    }

    /// Stop every tunnel.
    ///
    /// The tunnels that are already down keep their diagnostics — an `Error`
    /// tunnel's `last_error` and a `Stopped` tunnel's `stopped_at` are the
    /// history the user wants to see (Swift engine's `stopAll`).
    pub async fn stop_all(self: &Arc<Self>) -> Result<(), AppError> {
        let ids: Vec<Uuid> = {
            let tunnels = self.tunnels.lock().await;
            tunnels.keys().copied().collect()
        };

        // Every tunnel is marked as user-requested — including the ones
        // that are already down: a `.terminated` event that is still on its
        // way must not resurrect them.
        for id in &ids {
            self.user_requested_stop.lock().await.insert(*id);
            self.reconnect.mark_user_stop(*id, true).await;
        }
        // No scheduled reconnect may bring any of them back.
        self.reconnect.cancel_all().await;

        let mut first_error: Option<AppError> = None;
        for id in ids {
            // Only the live ones are stopped — the others keep their
            // diagnostics.
            let state = { self.tunnels.lock().await.get(&id).map(|t| t.state) };
            let live = matches!(
                state,
                Some(TunnelState::Starting)
                    | Some(TunnelState::Running)
                    | Some(TunnelState::Reconnecting)
                    | Some(TunnelState::Stopping)
            );
            if !live {
                continue;
            }
            if let Err(e) = self.stop(id).await {
                // One tunnel that refuses to stop must not keep the others
                // running.
                if first_error.is_none() {
                    first_error = Some(e);
                }
            }
        }
        match first_error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// How long a stop waits for the ssh process to go away.
///
/// The process gets five seconds to answer `SIGTERM`; the wait covers that
/// plus the handover to the observation task.
const STOP_TIMEOUT: Duration = Duration::from_secs(8);

/// How often the tunnel state is checked while waiting for it to stop.
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(50);
