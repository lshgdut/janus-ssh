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
/// Mirrors Tauri v2's `app.path().app_data_dir()` — which is literally
/// `dirs::data_dir().join(identifier)` — except that Tauri first consults the
/// `app > appDirectoriesOverride` config key. This repo does not set that key,
/// so the two agree; we deliberately do not honour it, because the CLI and the
/// headless daemon have no Tauri config to read.
///
/// Per platform the default resolves to:
/// - macOS   → `~/Library/Application Support/top.lshgdut.janus-ssh`
/// - Linux   → `$XDG_DATA_HOME/top.lshgdut.janus-ssh` (or `~/.local/share/…`)
/// - Windows → `%APPDATA%\top.lshgdut.janus-ssh`
///
/// The GUI, the headless daemon and the CLI all go through this function, so
/// all three agree on where the data lives. `JANUS_DATA_DIR` overrides
/// everything.
pub fn app_data_dir() -> PathBuf {
    app_data_dir_from(|| std::env::var(DATA_DIR_ENV).ok())
}

/// Split out from [`app_data_dir`] so the override branch can be tested
/// without mutating process-wide environment state.
fn app_data_dir_from(lookup: impl FnOnce() -> Option<String>) -> PathBuf {
    resolve_data_dir(lookup().as_deref(), &base_data_dir())
}

/// Resolve the data directory from an optional override and a base directory.
///
/// An empty override is treated as "not set" — an empty `PathBuf` would
/// silently mean "the current directory".
pub fn resolve_data_dir(override_dir: Option<&str>, base: &Path) -> PathBuf {
    match override_dir.filter(|s| !s.trim().is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => base.join(IDENTIFIER),
    }
}

/// Where the socket, endpoint file and lock file live.
pub fn run_dir() -> PathBuf {
    app_data_dir().join("run")
}

fn base_data_dir() -> PathBuf {
    if let Some(dir) = dirs::data_dir() {
        return dir;
    }
    // `dirs::data_dir()` 失败（HOME 未设置等）——退回 home 目录推导，
    // 至少是一个绝对路径；再不行就退到当前目录，但一定要 `tracing::warn`
    // 响一声 —— 静默落到相对路径会让数据落在奇怪的地方。
    let fallback = dirs::home_dir()
        .map(|h| h.join(".local").join("share"))
        .unwrap_or_else(|| {
            tracing::warn!("cannot resolve the data directory; falling back to the current directory");
            PathBuf::from(".")
        });
    tracing::warn!(fallback = %fallback.display(), "dirs::data_dir() failed; using fallback");
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_override_wins() {
        let dir = app_data_dir_from(|| Some("/tmp/janus-override".to_string()));
        assert_eq!(dir, PathBuf::from("/tmp/janus-override"));
    }

    #[test]
    fn empty_env_override_is_ignored() {
        let base = base_data_dir();
        let dir = app_data_dir_from(|| Some(String::new()));
        assert_eq!(dir, base.join(IDENTIFIER));
    }

    #[test]
    fn whitespace_env_override_is_ignored() {
        let base = base_data_dir();
        let dir = app_data_dir_from(|| Some("   ".to_string()));
        assert_eq!(dir, base.join(IDENTIFIER));
    }
}
