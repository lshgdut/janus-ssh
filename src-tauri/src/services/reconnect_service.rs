use crate::settings::{AppSettings, BackoffPolicy};
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq)]
pub enum ReconnectDecision {
    Reconnect { after_ms: u64 },
    Skip,
}

/// ReconnectService — backoff scheduling, mirrors Swift engine.
pub struct ReconnectService {
    /// Where the backoff policy comes from.
    ///
    /// The policy is read **when the decision is made**, not when the
    /// service is built: a change to the settings takes effect on the
    /// next attempt, and a configured `max_attempts` is honoured
    /// instead of being silently ignored (the policy used to be the
    /// hard-coded default, whatever the settings said).
    settings: Arc<RwLock<AppSettings>>,
    user_stopped: Mutex<HashSet<Uuid>>,
    attempt_count: Mutex<std::collections::HashMap<Uuid, u32>>,
}

impl ReconnectService {
    pub fn new(settings: Arc<RwLock<AppSettings>>) -> Self {
        Self {
            settings,
            user_stopped: Mutex::new(HashSet::new()),
            attempt_count: Mutex::new(std::collections::HashMap::new()),
        }
    }

    pub async fn mark_user_stop(&self, profile_id: Uuid, stopped: bool) {
        let mut set = self.user_stopped.lock().await;
        if stopped {
            set.insert(profile_id);
        } else {
            set.remove(&profile_id);
            self.reset_attempts(profile_id).await;
        }
    }

    pub async fn on_process_exited(&self, profile_id: Uuid) -> ReconnectDecision {
        let mut set = self.user_stopped.lock().await;
        if set.remove(&profile_id) {
            self.reset_attempts(profile_id).await;
            return ReconnectDecision::Skip;
        }
        drop(set);

        match self.next_attempt(profile_id).await {
            Some(after_ms) => ReconnectDecision::Reconnect { after_ms },
            None => ReconnectDecision::Skip,
        }
    }

    /// The delay before the next attempt — the attempt is counted.
    ///
    /// The backoff counts the attempts that follow each other, whatever
    /// made them fail: an ssh process that died and a launch that could
    /// not be made are both attempts, and both push the next one further
    /// out.
    ///
    /// `None` when the attempt budget the user configured is used up —
    /// there is nothing left to wait for.
    pub async fn next_attempt(&self, profile_id: Uuid) -> Option<u64> {
        let policy = self.policy().await;

        let mut counts = self.attempt_count.lock().await;
        let attempt = counts.get(&profile_id).copied().unwrap_or(0).saturating_add(1);
        if let Some(max) = policy.max_attempts {
            if attempt > max {
                counts.insert(profile_id, attempt);
                return None;
            }
        }
        counts.insert(profile_id, attempt);

        Some(backoff_delay(attempt, &policy))
    }

    /// Cancel the reconnect attempts of a profile.
    ///
    /// The user stopped it: no scheduled reconnect may bring it back, and
    /// the next start begins at the first backoff step again.
    pub async fn cancel(&self, profile_id: Uuid) {
        self.reset_attempts(profile_id).await;
    }

    /// Start the backoff over for a profile.
    ///
    /// The attempt counter counts the failures that **follow each other**.
    /// A tunnel that worked for a while is not a failing tunnel: its next
    /// failure begins at the first step again — and the attempt budget
    /// (`max_attempts`) is about a run of failures, not about the whole
    /// life of the profile.
    pub async fn reset_attempts(&self, profile_id: Uuid) {
        self.attempt_count.lock().await.insert(profile_id, 0);
    }

    /// Cancel the reconnect attempts of every profile.
    pub async fn cancel_all(&self) {
        self.attempt_count.lock().await.clear();
    }

    /// The backoff policy in force right now.
    async fn policy(&self) -> BackoffPolicy {
        self.settings.read().await.tunnel.backoff_policy.clone()
    }
}

/// The delay before the `attempt`-th retry.
///
/// The steps are `initial_delay × multiplier^(attempt-1)`, capped at
/// `max_delay` — 1s → 2s → 4s → … → 30s with the default policy.
///
/// Two things keep the arithmetic honest:
///
/// - the **exponent** is capped, because `attempt as i32` would wrap for
///   an absurd attempt count and turn the delay back into a fraction of a
///   millisecond. The cap is far past the point where the delay has
///   already reached its ceiling;
/// - the **floor** is applied last: a policy that asks for no delay at
///   all would turn the reconnect loop into a busy loop that spawns ssh
///   processes as fast as the machine can manage — the very thing the
///   backoff exists to prevent.
fn backoff_delay(attempt: u32, policy: &BackoffPolicy) -> u64 {
    let exponent = attempt.saturating_sub(1).min(MAX_EXPONENT) as i32;
    let raw = policy.initial_delay_ms as f64 * policy.multiplier.powi(exponent);
    // `inf` (a huge multiplier) and `NaN` (a multiplier that is not a
    // number) both mean "as long as it takes" — the ceiling.
    let capped = if raw.is_finite() {
        raw.min(policy.max_delay_ms as f64)
    } else {
        policy.max_delay_ms as f64
    };
    (capped as u64).max(MIN_DELAY_MS)
}

/// The largest exponent the backoff is computed with.
///
/// Far above the point where the delay has reached its ceiling — it only
/// exists so that the attempt number cannot wrap.
const MAX_EXPONENT: u32 = 32;

/// The smallest delay a backoff step may produce.
const MIN_DELAY_MS: u64 = 100;
