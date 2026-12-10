use crate::domain::{RunFailure, RunReport, Tunnel, TunnelState};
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
///
/// **The locks are taken in one order only**: `tunnels` → `generations` →
/// `user_requested_stop`. No path takes them the other way round, so no
/// two of them can wait for each other.
pub struct TunnelService {
    profile_service: Arc<RwLock<ProfileService>>,
    ssh_manager: Arc<dyn SshProcessManaging>,
    reconnect: Arc<ReconnectService>,
    managed_pid: Arc<ManagedPIDService>,

    /// Wrapped in `Arc` so observation tasks can clone the handle.
    tunnels: Arc<Mutex<HashMap<Uuid, Tunnel>>>,
    /// Per-profile "generation" counter — incremented at start. Observation tasks
    /// check this in handleProcessExit to drop stale events from previous processes.
    ///
    /// The generation names the **live process** of a profile: it moves
    /// when a process is started, and it moves **back** when a launch
    /// fails and no process was created.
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
        // **The state, the pid and the generation are read together.**
        //
        // The generation names the live process of a profile, and the
        // state says whether a launch is on its way. Read one after the
        // other, they can disagree — and a start that acted on a stale
        // generation would spawn a second ssh process next to the one
        // that is coming up. The first one would be orphaned: nobody
        // would watch it, and it would hold its ports for good.
        let (state, pid, generation) = self.snapshot(&profile_id).await;

        // **A tunnel that is up is not started again.**
        //
        // A second ssh process would orphan the first one: the launch
        // bumps the generation, the first observation task drops every
        // event of the live process from then on, and the process keeps
        // running with nobody watching it (spec §7.2, risk R8). The CLI
        // has the same guard — the GUI/API path did not, and the
        // `Reconnecting` state made the path reachable.
        //
        // A **dead** pid does not count: the tunnel's state can lag
        // behind reality (the observation task only learns that the ssh
        // process died when the process manager reports the exit), and a
        // start must not be blocked by a process that is not there any
        // more.
        if let Some(pid) = pid {
            if matches!(state, Some(TunnelState::Running) | Some(TunnelState::Stopping))
                && crate::posix::process_is_alive(pid)
            {
                let name = self.profile_name(&profile_id).await;
                return Err(AppError::ProfileAlreadyRunning { name, pid });
            }
        }

        // **A launch that is on its way is not started again.** Its ssh
        // process is coming up — and it is the launch that owns the
        // profile. A second start here would spawn a second process, and
        // the one that is coming up would be orphaned.
        //
        // The tunnel is not `Running` yet, so there is nothing to report
        // as "already running": the start is simply already on its way.
        if state == Some(TunnelState::Starting) {
            info!(profile_id = %profile_id, "the tunnel is already starting");
            return Ok(());
        }

        // Defense-in-depth: clear stale user_stop flag
        self.reconnect.mark_user_stop(profile_id, false).await;
        self.user_requested_stop.lock().await.remove(&profile_id);

        // **The launch is guarded by the generation.** The manual start
        // goes through the same check the reconnect does: a launch that
        // took over the profile in the meantime owns it, and its ssh
        // process is the live one.
        match self.launch(profile_id, generation).await? {
            LaunchOutcome::Started { handle, generation } => {
                self.observe(handle, profile_id, generation)
            }
            // A disabled profile is skipped silently — the GUI relies on
            // it (the command answers "nothing was started").
            LaunchOutcome::Disabled => {}
            // The user stopped it while it was starting — the stop path
            // owns the state.
            LaunchOutcome::Stopped => {}
            // Somebody else owns the tunnel: their ssh process is the
            // live one, and a second one would orphan it.
            LaunchOutcome::Superseded => {
                info!(profile_id = %profile_id, "the tunnel was started by somebody else");
            }
        }
        Ok(())
    }

    /// The state, the pid and the generation of a profile — read together.
    ///
    /// **The three of them are read under the same locks.** The
    /// generation names the live process of a profile and the state says
    /// whether a launch is on its way; read one after the other they
    /// could disagree, and the caller would act on a pair that never
    /// existed.
    async fn snapshot(&self, profile_id: &Uuid) -> (Option<TunnelState>, Option<i32>, u64) {
        let tunnels = self.tunnels.lock().await;
        let generations = self.generations.lock().await;
        let (state, pid) = match tunnels.get(profile_id) {
            Some(tunnel) => (Some(tunnel.state), tunnel.pid),
            None => (None, None),
        };
        let generation = generations.get(profile_id).copied().unwrap_or(0);
        (state, pid, generation)
    }

    /// The name of a profile — its id when the profile is gone.
    async fn profile_name(&self, profile_id: &Uuid) -> String {
        let profile = { self.profile_service.read().await.get(profile_id).await };
        profile
            .map(|p| p.name)
            .unwrap_or_else(|| profile_id.to_string())
    }

    /// Launch the ssh process of a profile.
    ///
    /// `expected_generation` — the generation this launch is allowed to
    /// take over. The launch is abandoned unless the profile's generation
    /// still matches: somebody else has restarted the tunnel in the
    /// meantime, and their ssh process is the live one. Without it a
    /// reconnect and a manual start could both spawn an ssh process, and
    /// the first one would be orphaned.
    ///
    /// Returns what the launch did — the process handle and the generation
    /// it belongs to (the caller watches the process with
    /// [`TunnelService::observe`]), or the reason there is nothing to watch.
    async fn launch(
        &self,
        profile_id: Uuid,
        expected_generation: u64,
    ) -> Result<LaunchOutcome, AppError> {
        let profile = {
            let ps = self.profile_service.read().await;
            ps.get(&profile_id).await.ok_or_else(|| AppError::ProfileNotFound { id: profile_id.to_string() })?
        };
        if !profile.behavior.enabled {
            info!(profile_id = %profile_id, "profile disabled, skipping start");
            return Ok(LaunchOutcome::Disabled);
        }

        // Build command
        let cmd = SshCommandBuilder::new()
            .build(&profile)
            .map_err(|e| AppError::SshConfigResolutionFailed { alias: profile.ssh_host_alias.clone(), reason: e })?;
        // The binary that is really run — the one the registry is checked
        // against when an orphan is reaped.
        let exe_path = cmd.executable.clone();

        // **The generation is bumped and the launch is announced
        // together.**
        //
        // The generation names the live process of a profile: it moves
        // when a process is started, and it moves **back** when a launch
        // fails and no process was created.
        //
        // The **state** moves with it: while the ssh process is coming up
        // the tunnel says `Starting`. That is what tells a start that
        // lands in this window that there is already a launch on its way
        // — without it, a manual start would spawn a second process and
        // orphan the one that is coming up.
        //
        // Both are done **under one lock**, and the flag the user sets is
        // checked under the same one: a stop that lands between the check
        // and the spawn must not be undone by a tunnel that comes up
        // afterwards — the CLI would say "stopped" while the ssh process
        // runs.
        let (generation, previous_state) = {
            let mut tunnels = self.tunnels.lock().await;
            let mut generations = self.generations.lock().await;
            if self.user_requested_stop.lock().await.contains(&profile_id) {
                info!(profile_id = %profile_id, "not starting: the user stopped the tunnel");
                return Ok(LaunchOutcome::Stopped);
            }
            let current = generations.get(&profile_id).copied().unwrap_or(0);
            if current != expected_generation {
                // Somebody else has restarted this profile in the
                // meantime — their ssh process is the live one.
                info!(profile_id = %profile_id, "the tunnel was restarted already — not starting a second process");
                return Ok(LaunchOutcome::Superseded);
            }
            let next = current + 1;
            generations.insert(profile_id, next);

            // **The launch is announced.**
            let previous_state = match tunnels.get_mut(&profile_id) {
                Some(tunnel) => {
                    let previous = tunnel.state;
                    tunnel.state = TunnelState::Starting;
                    Some(previous)
                }
                None => {
                    tunnels.insert(
                        profile_id,
                        Tunnel {
                            profile_id,
                            state: TunnelState::Starting,
                            pid: None,
                            started_at: None,
                            stopped_at: None,
                            last_error: None,
                        },
                    );
                    None
                }
            };
            (next, previous_state)
        };

        let handle = match self.ssh_manager.launch(profile_id, cmd).await {
            Ok(handle) => handle,
            Err(e) => {
                // **The generation goes back.** The generation names the
                // live process of a profile — and no process was
                // started. A generation that stayed bumped would strand
                // the tunnel: the retry that is waiting for it would
                // find a generation that is not its own, and would give
                // up on a tunnel that is still waiting to come back.
                //
                // The rollback is **conditional**: a launch that came
                // along in the meantime owns the profile now, and its
                // generation must not be undone.
                let mut tunnels = self.tunnels.lock().await;
                let mut generations = self.generations.lock().await;
                if generations.get(&profile_id) == Some(&generation) {
                    generations.insert(profile_id, generation.saturating_sub(1));
                    // **The launch is over** — the state goes back to
                    // what it was before the launch announced itself. A
                    // tunnel that says `Starting` forever is a tunnel
                    // that is coming up and never comes.
                    let remove = match tunnels.get_mut(&profile_id) {
                        Some(tunnel) if tunnel.state == TunnelState::Starting => match previous_state {
                            Some(previous) => {
                                tunnel.state = previous;
                                false
                            }
                            None => true,
                        },
                        _ => false,
                    };
                    if remove {
                        tunnels.remove(&profile_id);
                    }
                }
                return Err(e);
            }
        };
        let pid = handle.pid;

        // The same race, one step later: the stop may have landed while
        // the process was coming up. The check above cannot cover that
        // window, and a tunnel that comes up after the user asked for it
        // to stop is exactly the bug this closes — the process we just
        // started is ours, so it is terminated here.
        if self.user_requested_stop.lock().await.contains(&profile_id) {
            info!(profile_id = %profile_id, "the tunnel was stopped while it was starting — killing it");
            // **This launch's own process** — not whatever happens to be
            // registered for the profile: a newer process may have taken
            // the slot, and killing that one would be a bug of its own.
            if let Some(pid) = pid {
                self.ssh_manager.terminate_pid(profile_id, pid).await.ok();
            }
            // **The tunnel is stopped.** Nothing else is going to write
            // it: the observation task is never started for a process
            // that was killed on its way up, and a stop that is waiting
            // for `Stopped` would wait out its whole timeout for a state
            // that was never coming.
            self.mark_stopped_after_launch(profile_id, generation).await;
            return Ok(LaunchOutcome::Stopped);
        }

        // Track managed PID
        if let Some(pid) = pid {
            // **The path of the binary that is really running.** It is
            // the proof the orphan sweep needs: the path the process is
            // running *now* has to be the path that was recorded here,
            // or the sweep cannot tell our ssh from somebody else's.
            let recorded = crate::posix::process_exe_path(pid).unwrap_or(exe_path);
            self.managed_pid.track(pid, recorded, profile_id).await.ok();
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

        Ok(LaunchOutcome::Started { handle, generation })
    }

    /// Write `Stopped` for a launch that was killed on its way up.
    ///
    /// The tunnel was announced as `Starting`, and the process it started
    /// is gone: the tunnel is stopped. **Nobody else writes it** — the
    /// observation task is never created for a process that was killed
    /// before it came up — and a stop that is waiting for `Stopped` would
    /// wait out its whole timeout for a state that was never coming.
    ///
    /// The generation is checked: a launch that came along in the
    /// meantime owns the profile now, and its state is not ours to write.
    async fn mark_stopped_after_launch(&self, profile_id: Uuid, generation: u64) {
        let mut tunnels = self.tunnels.lock().await;
        let generations = self.generations.lock().await;
        if generations.get(&profile_id).copied() != Some(generation) {
            return;
        }
        if let Some(tunnel) = tunnels.get_mut(&profile_id) {
            tunnel.mark_stopped(chrono::Utc::now());
        }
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
        let managed = self.managed_pid.clone();
        let tunnels = self.tunnels.clone();
        let generations = self.generations.clone();
        let user_stopped = self.user_requested_stop.clone();
        let service = Arc::clone(self);
        let pid = handle.pid;
        // When the process came up — the proxy for how long it lived.
        let alive_from = std::time::Instant::now();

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

                        // **Does the tunnel come back?**
                        //
                        // The decision is made **before** the state is
                        // written: the write below has to know whether the
                        // tunnel is `Reconnecting` (a retry is on its way)
                        // or `Error` (nothing is coming).
                        //
                        // A **clean** exit counts as well: an ssh session
                        // that ends by itself is a tunnel that is down, and
                        // a tunnel that is supposed to stay up comes back.
                        // The user's own stop is the one thing that ends a
                        // tunnel for good.
                        let retry_after = if user_stopped {
                            None
                        } else {
                            service.plan_reconnect(profile_id, alive_from).await
                        };

                        // The state.
                        {
                            let mut t = tunnels.lock().await;
                            // **The generation is checked again, here.**
                            //
                            // The plan above awaited — the profile
                            // service, the reconnect service — and a
                            // manual start that landed in that window
                            // has already written `Running`. Writing
                            // `Reconnecting` over it would clear the pid
                            // of a live process: the tunnel would say
                            // it is waiting for a retry that nobody is
                            // going to make, while its ssh process keeps
                            // forwarding ports. Nothing would ever
                            // converge it either — the new observation
                            // task has no events to write.
                            //
                            // The check is **inside** the lock, right
                            // before the write: a check that is made
                            // earlier is a check that can be stale.
                            let current = generations.lock().await.get(&profile_id).copied().unwrap_or(0);
                            if current != generation {
                                info!(profile_id = %profile_id, "the tunnel was restarted while the state was being decided — not writing");
                                return;
                            }
                            if let Some(tunnel) = t.get_mut(&profile_id) {
                                if user_stopped || tunnel.state == TunnelState::Stopping {
                                    // The user asked for it — and the
                                    // process is gone, so the tunnel is
                                    // stopped. (A stop that is already on
                                    // its way owns the state: it is
                                    // finished here, not reopened.)
                                    tunnel.mark_stopped(now);
                                } else if retry_after.is_some() {
                                    // The backoff window: the tunnel is
                                    // down, and it is coming back. **The
                                    // reason it went down is kept** — the
                                    // user has to see why the tunnel is
                                    // not up. A clean exit is not a fault,
                                    // so it has no reason to keep.
                                    let reason = if success {
                                        None
                                    } else {
                                        Some(format!(
                                            "ssh exited: code={exit_code:?} signal={signal:?}"
                                        ))
                                    };
                                    tunnel.mark_reconnecting(now, reason);
                                } else if success {
                                    // It ended by itself, and it ended
                                    // well. The state is written through
                                    // the same helper the stop path uses —
                                    // there is exactly one place that knows
                                    // what a finished tunnel looks like.
                                    tunnel.mark_stopped(now);
                                } else {
                                    // It died badly — the reason is kept.
                                    tunnel.mark_failed(
                                        now,
                                        format!("ssh exited: code={exit_code:?} signal={signal:?}"),
                                    );
                                }
                            }
                        }

                        // The user asked for it — do not bring it back.
                        if user_stopped { return; }

                        if let Some(after_ms) = retry_after {
                            let service = Arc::clone(&service);
                            let generation = current_gen;
                            tokio::spawn(async move {
                                service.reconnect(profile_id, generation, after_ms).await;
                            });
                        }
                        return;
                    }
                }
            }
        });
    }

    /// Plan the next attempt — the delay before it, if there is one.
    ///
    /// `None` means "nothing is coming back": the profile does not want a
    /// reconnect, or the attempt budget the user configured is used up.
    ///
    /// `alive_from` is when the ssh process came up. A process that ran
    /// for a while was a **working** tunnel: the failures that follow
    /// each other are what the backoff counts, so its next failure
    /// starts at the first step again.
    async fn plan_reconnect(
        &self,
        profile_id: Uuid,
        alive_from: std::time::Instant,
    ) -> Option<u64> {
        let profile = { self.profile_service.read().await.get(&profile_id).await };
        let profile = profile?;
        if !profile.behavior.auto_reconnect {
            return None;
        }
        if alive_from.elapsed() >= WORKING_TUNNEL_THRESHOLD {
            self.reconnect.reset_attempts(profile_id).await;
        }
        match self.reconnect.on_process_exited(profile_id).await {
            ReconnectDecision::Reconnect { after_ms } => Some(after_ms),
            ReconnectDecision::Skip => None,
        }
    }

    /// The retry chain is over — the tunnel is not coming back.
    ///
    /// The state must not keep saying `Reconnecting`: a tunnel that
    /// promises a retry that is not on its way is a lie — and the
    /// daemon's idle watchdog would believe it and keep a daemon alive
    /// for a tunnel that is never coming back.
    ///
    /// **The terminal state may only be written to the tunnel that was
    /// waiting for this very retry.** Two things have to hold, and they
    /// are checked under the same lock as the write — a check that is
    /// made earlier is a check that can be stale:
    ///
    /// - the **generation** is the one the retry was armed with: a
    ///   newer launch owns the profile now, and its state is not ours
    ///   to write;
    /// - the tunnel still says **`Reconnecting`**: that is the state the
    ///   armed retry left it in. A tunnel that says `Running` has a
    ///   live ssh process, a tunnel that says `Stopped` was stopped by
    ///   the user — writing `Error` over either of them would report a
    ///   tunnel that is down while its process is alive and still
    ///   forwarding ports. The daemon's idle watchdog would believe
    ///   the tunnel, walk away from it — and take the ssh process with
    ///   it.
    async fn give_up(&self, profile_id: Uuid, generation: u64, reason: impl Into<String>) {
        let mut tunnels = self.tunnels.lock().await;
        let generations = self.generations.lock().await;
        if generations.get(&profile_id).copied() != Some(generation) {
            info!(profile_id = %profile_id, "not giving up: the tunnel was restarted in the meantime");
            return;
        }
        if let Some(tunnel) = tunnels.get_mut(&profile_id) {
            if tunnel.state == TunnelState::Reconnecting {
                tunnel.mark_failed(chrono::Utc::now(), reason);
            } else {
                info!(
                    profile_id = %profile_id,
                    state = ?tunnel.state,
                    "not giving up: the tunnel is not waiting for a retry any more"
                );
            }
        }
    }

    /// Bring a tunnel back after its ssh process died.
    ///
    /// Three things have to hold, or the tunnel stays down:
    ///
    /// - the user has not stopped it in the meantime,
    /// - the profile still exists, is enabled and still wants reconnects,
    /// - its generation has not moved — somebody else has not restarted it.
    ///
    /// **The chain is a loop, not a task per attempt.** A launch that
    /// failed for a reason that may pass (the ssh config could not be
    /// resolved) is followed by another attempt, with the next backoff
    /// step — and the loop keeps the whole chain in one task. Spawning
    /// the next attempt from here would make this function recursive,
    /// and the compiler cannot prove that such a task is `Send` — which
    /// is exactly what a task has to be.
    async fn reconnect(self: &Arc<Self>, profile_id: Uuid, generation: u64, after_ms: u64) {
        let mut after_ms = after_ms;
        loop {
            tokio::time::sleep(Duration::from_millis(after_ms)).await;

            if self.user_requested_stop.lock().await.contains(&profile_id) {
                info!(profile_id = %profile_id, "auto-reconnect cancelled: the user stopped the tunnel");
                return;
            }

            let profile = { self.profile_service.read().await.get(&profile_id).await };
            let Some(profile) = profile else {
                // The profile is gone — there is nothing to reconnect to.
                self.give_up(profile_id, generation, "the profile is gone").await;
                return;
            };
            if !profile.behavior.enabled {
                self.give_up(profile_id, generation, "the profile is disabled").await;
                return;
            }
            if !profile.behavior.auto_reconnect {
                self.give_up(profile_id, generation, "auto-reconnect is off").await;
                return;
            }

            // Only a tunnel that is still down may be brought back.
            //
            // `Reconnecting` counts: that is the state a tunnel is in while
            // it waits for this very attempt.
            let state = { self.tunnels.lock().await.get(&profile_id).map(|t| t.state) };
            if !matches!(
                state,
                Some(TunnelState::Error) | Some(TunnelState::Reconnecting)
            ) {
                info!(profile_id = %profile_id, "auto-reconnect cancelled: the tunnel is not down any more");
                return;
            }

            info!(profile = %profile.name, "auto-reconnect starting");
            match self.launch(profile_id, generation).await {
                Ok(LaunchOutcome::Started { handle, generation }) => {
                    self.observe(handle, profile_id, generation);
                    // The backoff is **not** reset here. The counter counts the
                    // failures that follow each other: resetting it here would
                    // make every retry wait the *first* step again, and a
                    // server that is down would be retried once a second,
                    // forever. The counter is reset when the user starts the
                    // tunnel by hand, and when a tunnel that worked for a
                    // while dies again.
                    return;
                }
                // Somebody else got there first — their ssh process is the
                // live one.
                Ok(LaunchOutcome::Superseded) => return,
                // The user stopped it while it was starting — the stop path
                // owns the state.
                Ok(LaunchOutcome::Stopped) => return,
                // The profile was disabled in the meantime.
                Ok(LaunchOutcome::Disabled) => {
                    self.give_up(profile_id, generation, "the profile is disabled").await;
                    return;
                }
                Err(e) => {
                    warn!(profile = %profile.name, error = %e, "auto-reconnect failed");
                    match &e {
                        // **The ssh config could not be resolved.** A
                        // half-written `~/.ssh/config`, an `Include` that
                        // matches nothing, a host that is being edited —
                        // those are **temporary**. Giving up here would
                        // strand a tunnel that is perfectly fine; it gets
                        // the normal backoff and tries again.
                        AppError::SshConfigResolutionFailed { .. } => {
                            match self.reconnect.next_attempt(profile_id).await {
                                Some(next_ms) => {
                                    info!(
                                        profile = %profile.name,
                                        "the ssh config could not be resolved — the tunnel tries again"
                                    );
                                    after_ms = next_ms;
                                    continue;
                                }
                                None => {
                                    self.give_up(
                                        profile_id,
                                        generation,
                                        format!("the ssh config could not be resolved: {e}"),
                                    )
                                    .await;
                                    return;
                                }
                            }
                        }
                        // **The ssh process could not be started at all**:
                        // the binary is missing, the spawn was refused.
                        // Retrying it would only produce the same answer —
                        // that is not "the server is down". The reason is
                        // what the user needs to see.
                        _ => {
                            self.give_up(
                                profile_id,
                                generation,
                                format!("the ssh process could not be started: {e}"),
                            )
                            .await;
                            return;
                        }
                    }
                }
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

        // SIGTERM (and SIGKILL if the process does not go away) — **always**.
        // The state below may well say "stopped" while a process is on its
        // way up: a reconnect that is between its checks and its spawn. A
        // stop that only signals the process it can see would leave that
        // one running — and the user would be told "stopped" while the
        // tunnel is up.
        self.ssh_manager.terminate(profile_id).await?;

        // **The state and the generation are read together.** The
        // generation is the guard for every write below: a start that
        // lands while the stop is waiting owns the profile now, and its
        // tunnel must not be closed out by a stop that is on its way out.
        //
        // The two are read under the same locks on purpose — read one
        // after the other, they could describe two different moments, and
        // the guard would be a guard against nothing.
        let (state, generation) = {
            let tunnels = self.tunnels.lock().await;
            let generations = self.generations.lock().await;
            let state = tunnels.get(&profile_id).map(|t| t.state);
            let generation = generations.get(&profile_id).copied().unwrap_or(0);
            (state, generation)
        };

        match state {
            // Nothing was ever started for this profile.
            None => return Ok(()),
            // Already stopped — stopping it again is a no-op.
            Some(TunnelState::Stopped) => return Ok(()),
            // The ssh process is already gone; only the state is stale.
            //
            // A tunnel that is **reconnecting** is in the same boat: its
            // process died and the retry is waiting. The stop flag
            // cancels the retry, and there is no process left to kill —
            // so the tunnel is stopped right here instead of waiting for
            // an observation task that will never come.
            Some(TunnelState::Error) | Some(TunnelState::Reconnecting) => {
                self.mark_stopped_if_ours(profile_id, generation).await;
                return Ok(());
            }
            Some(_) => {}
        }

        // `Stopping` — unless the process already died while we were
        // signalling it, in which case the observation task has said
        // `Stopped` already.
        {
            let mut tunnels = self.tunnels.lock().await;
            let generations = self.generations.lock().await;
            if generations.get(&profile_id).copied() != Some(generation) {
                // The tunnel was restarted while the stop was on its
                // way: the tunnel that is there now belongs to somebody
                // else, and it is not ours to stop.
                info!(profile_id = %profile_id, "the tunnel was restarted while it was being stopped");
                return Ok(());
            }
            if let Some(tunnel) = tunnels.get_mut(&profile_id) {
                if tunnel.state != TunnelState::Stopped {
                    tunnel.mark_stopping();
                }
            }
        }

        // Wait — bounded — for the tunnel to actually stop.
        match self.wait_for_stopped(profile_id).await {
            Ok(()) => Ok(()),
            Err(e) => {
                // The tunnel is stuck: the ssh process did not go away.
                // Leaving it in `Stopping` would make the CLI's "is it
                // running?" check — and the daemon's idle watchdog — take
                // a stuck tunnel for a live one, and a second start would
                // be refused for good. `Error` says "not running, and here
                // is why".
                let now = chrono::Utc::now();
                {
                    let mut tunnels = self.tunnels.lock().await;
                    let generations = self.generations.lock().await;
                    // **The generation is checked under the same lock as
                    // the write.**
                    //
                    // A start that landed while the stop was waiting owns
                    // the profile now: its ssh process is alive and
                    // forwarding ports, and a tunnel that says `Error`
                    // looks idle to the daemon's idle watchdog — which
                    // would then walk away from it and take the ssh
                    // process with it. **The live tunnel is not ours to
                    // close out.**
                    if generations.get(&profile_id).copied() != Some(generation) {
                        info!(
                            profile_id = %profile_id,
                            "not marking the tunnel failed: it was restarted while the stop was waiting"
                        );
                        return Err(e);
                    }
                    if let Some(tunnel) = tunnels.get_mut(&profile_id) {
                        if tunnel.state != TunnelState::Stopped {
                            tunnel.mark_failed(
                                now,
                                format!(
                                    "the ssh process did not stop within {}ms",
                                    STOP_TIMEOUT.as_millis()
                                ),
                            );
                        }
                    }
                }
                Err(e)
            }
        }
    }

    /// Write `Stopped` — but only if the tunnel is still the one we stopped.
    ///
    /// The generation is the guard: a start that landed in the meantime
    /// owns the profile, and its tunnel must not be closed out by a stop
    /// that is on its way out.
    async fn mark_stopped_if_ours(&self, profile_id: Uuid, generation: u64) {
        let mut tunnels = self.tunnels.lock().await;
        let generations = self.generations.lock().await;
        if generations.get(&profile_id).copied() != Some(generation) {
            return;
        }
        if let Some(tunnel) = tunnels.get_mut(&profile_id) {
            tunnel.mark_stopped(chrono::Utc::now());
        }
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
                    profile_ids: profile_id.to_string(),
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
    ///
    /// Answers how many tunnels were stopped — the count has to be the
    /// tunnels that were **stopped**, not the ones that happened to be
    /// running a moment before the call.
    pub async fn stop_all(self: &Arc<Self>) -> Result<usize, AppError> {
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

        let mut failed: Vec<Uuid> = Vec::new();
        let mut first_error: Option<AppError> = None;
        let mut stopped = 0usize;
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
            match self.stop(id).await {
                Ok(()) => stopped += 1,
                Err(e) => {
                    // One tunnel that refuses to stop must not keep the others
                    // running.
                    failed.push(id);
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                }
            }
        }
        match first_error {
            // Every tunnel that refused to stop timed out — the only way
            // `stop` fails today. The error names **all** of them: the user
            // has to know which ones are still running (spec §7.2).
            Some(AppError::TunnelStopTimeout { .. }) => Err(AppError::TunnelStopTimeout {
                profile_ids: failed
                    .iter()
                    .map(|id| id.to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
                timeout_ms: STOP_TIMEOUT.as_millis() as u64,
            }),
            // Something else went wrong — that is the more interesting
            // answer, and it is passed on as it is.
            Some(e) => Err(e),
            None => Ok(stopped),
        }
    }

    /// Start the tunnels of several profiles — one after the other.
    ///
    /// Every profile goes through [`TunnelService::start`], so the engine
    /// invariants (`generations`, `user_requested_stop`) hold exactly as they
    /// do for a single start. Nothing here spawns ssh itself.
    ///
    /// A profile that is already up (or on its way up, or on its way down)
    /// is **skipped**, not started again — a second process would orphan the
    /// first. A disabled profile is skipped too: the engine starts it
    /// silently, and reporting it as started would be a lie.
    ///
    /// One failure does not stop the batch: the reason goes into the report
    /// and the next profile is tried.
    pub async fn start_many(self: &Arc<Self>, ids: &[Uuid]) -> Result<RunReport, AppError> {
        let mut report = RunReport::default();
        for id in ids {
            let profile = { self.profile_service.read().await.get(id).await };
            let Some(profile) = profile else {
                report.failed.push(RunFailure {
                    name: id.to_string(),
                    error: format!("profile not found: {id}"),
                });
                continue;
            };
            if !profile.behavior.enabled {
                report.skipped.push(profile.name);
                continue;
            }
            let state = self.get(id).await.map(|t| t.state);
            if matches!(
                state,
                Some(TunnelState::Running)
                    | Some(TunnelState::Starting)
                    | Some(TunnelState::Reconnecting)
                    | Some(TunnelState::Stopping)
            ) {
                report.skipped.push(profile.name);
                continue;
            }
            match self.start(*id).await {
                Ok(()) => report.changed.push(profile.name),
                Err(e) => report.failed.push(RunFailure {
                    name: profile.name,
                    error: e.to_string(),
                }),
            }
        }
        Ok(report)
    }

    /// Stop the tunnels of several profiles — one after the other.
    ///
    /// Every profile goes through [`TunnelService::stop`], so a user-requested
    /// stop stays a user-requested stop and auto-reconnect cannot bring it
    /// back. The live ones are stopped; the rest are skipped.
    ///
    /// **`Error` is stopped, not skipped.** Its ssh process is gone and
    /// nothing is coming back, but the tunnel still *says* it failed — and a
    /// project group whose only live-looking member is in `Error` offers
    /// "Stop all". Skipping it made that button a silent no-op: the report
    /// came back with `changed` and `failed` both empty, and the user got no
    /// feedback at all. [`TunnelService::stop`] handles it: no pid is tracked
    /// for the profile, so `terminate` is a no-op, and the `Error` /
    /// `Reconnecting` branch clears the stale state.
    ///
    /// A profile that does not exist is **failed**, exactly as in
    /// [`TunnelService::start_many`] — the two halves of a batch have to
    /// agree on what an unknown id means.
    pub async fn stop_many(self: &Arc<Self>, ids: &[Uuid]) -> Result<RunReport, AppError> {
        let mut report = RunReport::default();
        for id in ids {
            let profile = { self.profile_service.read().await.get(id).await };
            let Some(profile) = profile else {
                report.failed.push(RunFailure {
                    name: id.to_string(),
                    error: format!("profile not found: {id}"),
                });
                continue;
            };
            let name = profile.name;
            let state = self.get(id).await.map(|t| t.state);
            if !matches!(
                state,
                Some(TunnelState::Running)
                    | Some(TunnelState::Starting)
                    | Some(TunnelState::Reconnecting)
                    | Some(TunnelState::Error)
            ) {
                report.skipped.push(name);
                continue;
            }
            match self.stop(*id).await {
                Ok(()) => report.changed.push(name),
                Err(e) => report.failed.push(RunFailure {
                    name,
                    error: e.to_string(),
                }),
            }
        }
        Ok(report)
    }
}

/// What a launch did.
enum LaunchOutcome {
    /// The ssh process is up — the caller watches it.
    Started {
        handle: SshProcessHandle,
        generation: u64,
    },
    /// The profile is disabled — nothing was started, on purpose.
    Disabled,
    /// The user stopped the tunnel while it was starting.
    Stopped,
    /// Somebody else has the tunnel: their ssh process is the live one.
    Superseded,
}

/// How long a stop waits for the ssh process to go away.
///
/// The process gets five seconds to answer `SIGTERM`; the wait covers that
/// plus the handover to the observation task.
const STOP_TIMEOUT: Duration = Duration::from_secs(8);

/// How long an ssh process has to live to count as a **working** tunnel.
///
/// The backoff counts the failures that follow each other. A process that
/// survived this long was doing its job — the next failure of that tunnel
/// starts the backoff over instead of continuing to escalate towards the
/// ceiling.
const WORKING_TUNNEL_THRESHOLD: Duration = Duration::from_secs(60);

/// How often the tunnel state is checked while waiting for it to stop.
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(50);
