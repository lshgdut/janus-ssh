//! Who owns the configuration data — the engine, or this process.
//!
//! Two processes can want to write the same files: the CLI and the engine
//! (the GUI app or the headless daemon). Exactly one of them may write at
//! a time — two writers mean a silent fork (spec §4.2).
//!
//! This module owns that decision, so every configuration command decides
//! the same way. [`Owner::acquire`] implements the chain of spec §4.2:
//!
//! 1. probe the engine → if it answers, it owns the data;
//! 2. otherwise take the engine lock → this process owns the data, and no
//!    engine can start while it holds the lock;
//! 3. if the lock is held, an engine came up in the meantime → probe again
//!    and go through IPC;
//! 4. if that fails too, the engine is busy.

use crate::cli::engine_link::{acquire_write_lock, EngineLink};
use crate::error::AppError;
use crate::ipc::lock::EngineLock;
use serde_json::Value;
use std::time::Duration;

/// How long to wait for the engine lock before falling back to IPC
/// (spec §4.2).
const WRITE_LOCK_TIMEOUT: Duration = Duration::from_secs(3);

/// Who owns the configuration data right now.
pub enum Owner {
    /// A running engine owns the data — every change goes through IPC.
    Engine(EngineLink),
    /// No engine — this process owns the files.
    ///
    /// The lock is held for as long as the owner lives, so no engine can
    /// start (or write) while the change is in flight.
    Offline(EngineLock),
}

impl Owner {
    /// Prepare an owner for a mutating command.
    ///
    /// The probe only reports "no engine" when it *knows* there is none: an
    /// engine that is running but refuses the connection (wrong token,
    /// protocol mismatch) or that this build cannot reach at all comes back
    /// as an **error**, and the error propagates — the CLI refuses to write
    /// the files rather than becoming a second writer.
    pub async fn acquire() -> Result<Owner, AppError> {
        if let Some(link) = EngineLink::open_existing().await? {
            return Ok(Owner::Engine(link));
        }
        match acquire_write_lock(WRITE_LOCK_TIMEOUT).await {
            Ok(lock) => Ok(Owner::Offline(lock)),
            Err(e) => match EngineLink::open_existing().await? {
                // The engine came up while we waited for the lock — it is the
                // only writer, so let it do the writing.
                Some(link) => Ok(Owner::Engine(link)),
                None => Err(e),
            },
        }
    }

    /// The engine's connection — `None` when this process owns the files.
    ///
    /// `&mut self` because an IPC call needs a mutable client, and because
    /// the offline branch must keep its lock alive for the whole command.
    pub fn engine(&mut self) -> Option<&mut EngineLink> {
        match self {
            Owner::Engine(link) => Some(link),
            Owner::Offline(_) => None,
        }
    }

    /// Invoke a method on the engine — for the caller that knows the engine
    /// is the owner.
    ///
    /// Split out so the "the engine owns it" and "we own it" branches of a
    /// command read the same way.
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, AppError> {
        match self.engine() {
            Some(link) => link.call(method, params).await,
            // Unreachable in practice: a caller that has an `Owner` uses
            // `engine()` to find out which branch it is in. Reported as a
            // runtime error, not a usage error — the invocation was fine.
            None => Err(AppError::EngineUnreachable {
                reason: "the engine is not running — the command cannot go through IPC".to_string(),
            }),
        }
    }
}
