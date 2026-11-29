pub mod app_paths;
pub mod cli;
pub mod commands;
pub mod domain;
pub mod engine;
pub mod error;
#[cfg(feature = "gui")]
pub mod gui;
pub mod ipc;
pub mod persistence;
pub mod posix;
pub mod schema_version;
pub mod services;
pub mod settings;
pub mod ssh;

#[cfg(feature = "gui")]
pub use gui::run;
