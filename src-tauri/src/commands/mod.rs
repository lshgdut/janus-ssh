//! The command layer (ADR-0011: `commands → services → DAOs`).
//!
//! `api` holds the transport-agnostic command bodies — they are callable
//! from any entry point (the Tauri IPC handlers below, and the local engine
//! IPC server in `ipc/`). The `profile` / `project` / `tunnel` /
//! `ssh_config` / `settings` modules are the Tauri adapters; they need the
//! `tauri` crate, so they sit behind the `gui` feature.

pub mod api;

#[cfg(feature = "gui")]
pub mod profile;
#[cfg(feature = "gui")]
pub mod project;
#[cfg(feature = "gui")]
pub mod settings;
#[cfg(feature = "gui")]
pub mod ssh_config;
#[cfg(feature = "gui")]
pub mod tunnel;

#[cfg(feature = "gui")]
pub use profile::*;
#[cfg(feature = "gui")]
pub use project::*;
#[cfg(feature = "gui")]
pub use settings::*;
#[cfg(feature = "gui")]
pub use ssh_config::*;
#[cfg(feature = "gui")]
pub use tunnel::*;
