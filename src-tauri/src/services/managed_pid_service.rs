use crate::domain::ManagedPID;
use crate::error::AppError;
use crate::persistence::managed_pid_dao::ManagedPIDDAO;
use crate::posix;
use chrono::Utc;
use std::sync::Arc;
use uuid::Uuid;
use tracing::{info, warn};

/// ManagedPIDService — track + sweep orphan SSH processes.
/// Mirrors Swift engine `ManagedPIDService`.
pub struct ManagedPIDService {
    dao: Arc<dyn ManagedPIDDAO>,
}

impl ManagedPIDService {
    pub fn new(dao: Arc<dyn ManagedPIDDAO>) -> Self {
        Self { dao }
    }

    pub async fn track(&self, pid: i32, exe_path: String, profile_id: Uuid) -> Result<(), AppError> {
        let entry = ManagedPID {
            pid,
            exe_path,
            profile_id,
            started_at: Utc::now(),
        };
        self.dao.upsert(&entry).await
    }

    pub async fn clear(&self, pid: i32) -> Result<(), AppError> {
        self.dao.delete(pid).await
    }

    /// Remove the entries whose process is gone.
    ///
    /// **The live entries are left alone.** A live entry may belong to a
    /// tunnel that is still forwarding — killing it here would break a
    /// running tunnel. This is what the CLI's offline path uses: the
    /// registry is the only authority there, and a stale entry would
    /// refuse every later start, for good, with no way out.
    ///
    /// Returns the number of entries that were removed.
    pub async fn prune_dead_entries(&self) -> Result<usize, AppError> {
        let entries = self.dao.load_all().await?;
        let mut removed = 0;
        for entry in entries {
            // **A non-positive pid is not a process.**
            //
            // `process_is_alive` answers "no" for every pid `<= 0`, so
            // such an entry always lands here. But it must never reach a
            // kill:
            //
            // - `pid == 0` — `-0 == 0`, and `kill(0, …)` signals **every
            //   process in the caller's own process group**, the caller
            //   included. The CLI would die of `SIGKILL` (exit 137) with
            //   no diagnostic at all — and in a script the whole process
            //   group would go with it.
            // - `pid < 0` — `kill(-pid, …)` signals an arbitrary process
            //   or process group; the registry's number is the only thing
            //   that says which one.
            //
            // The registry is a **plain JSON file the user can edit**
            // (`ManagedPID.pid` is an `i32`), so a hand-written `0` must
            // not be able to take the app down. The bogus entry is
            // deleted and nothing is signalled.
            if entry.pid <= 0 || !posix::process_is_alive(entry.pid) {
                self.dao.delete(entry.pid).await?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Kill the processes that are still alive and remove their entries.
    ///
    /// This is the Swift engine's "orphan sweep": the app crashed, its ssh
    /// children are still running and still holding local ports, and a
    /// fresh engine must take them down.
    ///
    /// **Only ever called by a process that owns the engine** (it holds
    /// `engine.lock`), so a live entry is by definition an orphan. The
    /// CLI's offline path must use [`ManagedPIDService::prune_dead_entries`]
    /// instead — there, a live entry may belong to a tunnel that is still
    /// forwarding.
    ///
    /// **A live process is only killed when it can be proven to be ours.**
    /// The registry is a plain JSON file the user can edit, and a pid is
    /// recycled by the system: killing a pid that now belongs to somebody
    /// else is killing an innocent process. The proof is the executable
    /// path — the one recorded when the process was spawned has to be the
    /// one the process is running **now**. When the proof cannot be made,
    /// the entry is removed and the process is left alone: a missed kill
    /// is a stale port, a wrong kill is somebody else's work.
    ///
    /// Returns the number of processes that were killed.
    pub async fn reap_live_orphans(&self) -> Result<usize, AppError> {
        let entries = self.dao.load_all().await?;
        let mut killed = 0;
        for entry in entries {
            // A non-positive pid is not a process — and it must never
            // reach a kill. (See `prune_dead_entries` for the whole story.)
            if entry.pid <= 0 {
                self.dao.delete(entry.pid).await?;
                continue;
            }
            if !posix::process_is_alive(entry.pid) {
                // The process is gone — the entry is garbage.
                self.dao.delete(entry.pid).await?;
                continue;
            }

            // **The process is alive. Is it ours?**
            match prove_ownership(&entry) {
                true => {
                    kill_orphan(entry.pid).await;
                    self.dao.delete(entry.pid).await?;
                    killed += 1;
                }
                false => {
                    // The proof failed — the pid was recycled, or the
                    // kernel will not say what the process is running.
                    // The entry goes; the process stays. **A wrong kill is
                    // worse than a stale port.**
                    warn!(
                        pid = entry.pid,
                        exe_path = %entry.exe_path,
                        "the pid is alive but it cannot be proven to be ours — not killing it"
                    );
                    self.dao.delete(entry.pid).await?;
                }
            }
        }
        Ok(killed)
    }
}

/// Is the process this entry names still **our** ssh process?
///
/// The proof is the **executable path**: the path recorded when the
/// process was spawned has to be the path the process is running now.
/// A pid that was recycled points at a different binary — and a different
/// binary is not ours to kill.
///
/// `false` when the path cannot be read at all: the kernel will not say
/// (the process belongs to another user), or the platform does not know
/// how to answer. **Not knowing is not knowing.**
fn prove_ownership(entry: &ManagedPID) -> bool {
    let expected = entry.exe_path.trim();
    if expected.is_empty() {
        // An entry without a path cannot be proven anything.
        return false;
    }
    let Some(current) = posix::process_exe_path(entry.pid) else {
        return false;
    };
    same_executable(&current, expected)
}

/// Do the two paths name the same file?
///
/// The strings are compared first — that is the usual case, and it is
/// the case the registry is written for. Then the **canonical** paths,
/// because the same binary can be reached by two names (a symlink, a
/// `/private` prefix on macOS). And finally the **device and the
/// inode**: two different paths that lead to the very same file are the
/// very same binary, however they are spelled.
fn same_executable(current: &str, expected: &str) -> bool {
    if current == expected {
        return true;
    }
    let (Ok(current), Ok(expected)) = (
        std::fs::canonicalize(current),
        std::fs::canonicalize(expected),
    ) else {
        // One of them cannot be resolved (the binary was moved, or the
        // path was spelled relatively) — the strings were the only
        // chance, and they did not match.
        return false;
    };
    if current == expected {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(&current), std::fs::metadata(&expected)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Take an orphan down.
///
/// The polite way first: `SIGTERM`, and a moment to answer it. A process
/// that does not go away is killed — it is holding a local port that
/// belongs to a tunnel nobody owns any more.
///
/// **The group is signalled too — but only when the pid leads it.** A
/// `kill(-pid, …)` addresses the process group whose id is `pid`, and
/// there is no such group unless the process leads it; the ssh children
/// this app spawns do (they are given a group of their own), so the
/// helpers they spawned (`ProxyCommand`, say) go with them.
async fn kill_orphan(pid: i32) {
    let group = posix::is_process_group_leader(pid);
    // SAFETY: the pid is positive, and it is the pid of a process this
    // engine proved to be its own.
    unsafe {
        posix::kill(pid, posix::SIGTERM);
        if group {
            posix::kill(-pid, posix::SIGTERM);
        }
    }

    let deadline = std::time::Instant::now() + TERM_GRACE;
    while std::time::Instant::now() < deadline {
        if !posix::process_is_alive(pid) {
            return;
        }
        tokio::time::sleep(TERM_POLL_INTERVAL).await;
    }

    // It did not go away — kill it.
    info!(pid, "the orphan ignored SIGTERM — killing it");
    // SAFETY: as above — the pid is positive and it is ours.
    unsafe {
        posix::kill(pid, posix::SIGKILL);
        if group {
            posix::kill(-pid, posix::SIGKILL);
        }
    }
}

/// How long an orphan is given to answer `SIGTERM`.
///
/// The Swift engine waited half a second; a second is the same idea with
/// a little more room. The wait is bounded either way: an orphan that
/// ignores `SIGTERM` is killed, and the port it holds is freed.
const TERM_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// How often the orphan is looked at while it is winding down.
const TERM_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(25);
