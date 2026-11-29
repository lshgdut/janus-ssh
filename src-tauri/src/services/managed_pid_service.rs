use crate::domain::ManagedPID;
use crate::error::AppError;
use crate::persistence::managed_pid_dao::ManagedPIDDAO;
use crate::posix;
use chrono::Utc;
use std::sync::Arc;
use uuid::Uuid;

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

    /// Sweep the entries whose process is gone.
    ///
    /// Returns the number of processes that were killed.
    pub async fn sweep_orphans(&self) -> Result<usize, AppError> {
        let entries = self.dao.load_all().await?;
        let mut killed = 0;
        for entry in entries {
            // **A non-positive pid is not a process — and it must never
            // reach the kill.**
            //
            // `process_is_alive` answers "no" for every pid `<= 0`, so
            // such an entry always lands here. But the kill below sends
            // the signal to `-pid`:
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
            // not be able to take the app down. Delete the bogus entry
            // and signal nothing.
            if entry.pid <= 0 {
                self.dao.delete(entry.pid).await?;
                continue;
            }
            if !posix::process_is_alive(entry.pid) {
                // Best-effort: send SIGKILL via negative-pid (process group)
                // SAFETY: the pid is one this engine recorded, and it is
                // positive — a non-positive one is handled above.
                unsafe { posix::kill(-entry.pid, posix::SIGKILL) };
                self.dao.delete(entry.pid).await?;
                killed += 1;
            }
        }
        Ok(killed)
    }
}
