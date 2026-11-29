use std::path::{Path, PathBuf};

/// Environment variable that overrides the data directory.
///
/// Used by tests and by anyone who wants an isolated janus-ssh instance.
pub const DATA_DIR_ENV: &str = "JANUS_DATA_DIR";

/// Bundle identifier — must match `identifier` in `src-tauri/tauri.conf.json`.
///
/// Changing it relocates the user's data. Do not change it.
pub const IDENTIFIER: &str = "top.lshgdut.janus-ssh";

/// Resolve the application data directory.
///
/// Mirrors Tauri v2's `app.path().app_data_dir()`:
/// - macOS   → `~/Library/Application Support/top.lshgdut.janus-ssh`
/// - Linux   → `$XDG_DATA_HOME/top.lshgdut.janus-ssh` (or `~/.local/share/…`)
/// - Windows → `%APPDATA%\top.lshgdut.janus-ssh`
///
/// The GUI, the headless daemon and the CLI all go through this function, so
/// all three agree on where the data lives. `JANUS_DATA_DIR` overrides
/// everything.
pub fn app_data_dir() -> PathBuf {
    let override_dir = std::env::var(DATA_DIR_ENV).ok().filter(|s| !s.is_empty());
    resolve_data_dir(override_dir.as_deref(), &base_data_dir())
}

/// Split out from [`app_data_dir`] so it can be tested without mutating
/// process-wide environment state.
pub fn resolve_data_dir(override_dir: Option<&str>, base: &Path) -> PathBuf {
    match override_dir {
        Some(dir) => PathBuf::from(dir),
        None => base.join(IDENTIFIER),
    }
}

/// Where the socket, endpoint file and lock file live.
pub fn run_dir() -> PathBuf {
    app_data_dir().join("run")
}

fn base_data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from("."))
}
