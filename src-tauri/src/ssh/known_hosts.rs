use std::path::{Path, PathBuf};

/// The file name inside the data directory.
pub const KNOWN_HOSTS_FILE: &str = "known_hosts";

/// Where Janus keeps the host keys of the hosts it has accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KnownHosts {
    /// A file in the data directory that Janus owns.
    Dedicated(PathBuf),
    /// The data directory could not be written — `/dev/null` plus
    /// `StrictHostKeyChecking=no`.
    FallbackToNull,
}

impl KnownHosts {
    /// Resolve against the real data directory.
    pub fn resolve() -> Self {
        Self::resolve_in(&crate::app_paths::app_data_dir())
    }

    /// Resolve against a given directory.
    ///
    /// The file is created if it is missing and pinned to mode 0600 either
    /// way — `ssh` refuses to use a known-hosts file other users can write
    /// to. What it already holds is never touched: the accepted keys are
    /// the whole point of the file.
    pub fn resolve_in(dir: &Path) -> Self {
        let path = dir.join(KNOWN_HOSTS_FILE);
        match ensure_private_file(&path) {
            Ok(()) => KnownHosts::Dedicated(path),
            Err(reason) => {
                // Not an error the user has to act on: connecting still
                // works, it is just no longer protected against a host whose
                // key changed. The log is what says so.
                tracing::warn!(
                    path = %path.display(),
                    %reason,
                    "cannot use a Janus known_hosts file — host key checking is off"
                );
                KnownHosts::FallbackToNull
            }
        }
    }

    /// The `-o` options this resolution adds to the ssh command.
    ///
    /// Both branches carry `StrictHostKeyChecking`, so the builder must not
    /// add one of its own: `ssh` keeps the **first** value it sees for an
    /// option, and a second one would be dead.
    pub fn ssh_options(&self) -> Vec<String> {
        match self {
            KnownHosts::Dedicated(path) => vec![
                "-o".to_string(),
                // A host that is new is accepted and written down; a host
                // whose key *changed* is refused.
                "StrictHostKeyChecking=accept-new".to_string(),
                "-o".to_string(),
                format!("UserKnownHostsFile={}", path.display()),
            ],
            // There is nothing to check against and nowhere to write the key
            // down, so the check is off entirely. This is the "connect
            // anyway" branch.
            KnownHosts::FallbackToNull => vec![
                "-o".to_string(),
                "StrictHostKeyChecking=no".to_string(),
                "-o".to_string(),
                "UserKnownHostsFile=/dev/null".to_string(),
            ],
        }
    }
}

/// Create the file if it is missing and pin it to mode 0600.
///
/// `Err` carries the reason, for the log line — the caller falls back
/// rather than failing the launch.
fn ensure_private_file(path: &Path) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "the path has no parent directory".to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;

    // `append` rather than `write`: opening for write alone is not the
    // problem, but a truncating open would be — the keys already in the
    // file must survive.
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;

    // fchmod on the open handle: the path form races with a rename. A newly
    // created file's mode is masked by the umask and an existing file keeps
    // whatever mode it had, so the mode is pinned either way.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("cannot chmod 0600 {}: {e}", path.display()))?;
    }

    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode_of(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_missing_file_is_created_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KNOWN_HOSTS_FILE);

        let resolved = KnownHosts::resolve_in(dir.path());

        assert_eq!(resolved, KnownHosts::Dedicated(path.clone()));
        assert!(path.exists(), "the file was not created");
        assert_eq!(mode_of(&path), 0o600);
    }

    #[test]
    fn an_existing_file_keeps_the_keys_it_holds() {
        // The accepted keys are the whole point of the file — a resolve
        // that truncated it would make every known host look new again.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KNOWN_HOSTS_FILE);
        std::fs::write(&path, "prod ssh-ed25519 AAAA\n").unwrap();

        let resolved = KnownHosts::resolve_in(dir.path());

        assert_eq!(resolved, KnownHosts::Dedicated(path.clone()));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "prod ssh-ed25519 AAAA\n"
        );
    }

    #[test]
    fn a_world_readable_file_is_made_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KNOWN_HOSTS_FILE);
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        KnownHosts::resolve_in(dir.path());

        assert_eq!(mode_of(&path), 0o600);
    }

    #[test]
    fn a_directory_that_cannot_be_created_falls_back() {
        // A regular file where the data directory should be: nothing can
        // be created under it.
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "not a directory").unwrap();

        let resolved = KnownHosts::resolve_in(&blocker.join("data"));

        assert_eq!(resolved, KnownHosts::FallbackToNull);
    }

    #[test]
    fn the_dedicated_options_point_ssh_at_the_file() {
        let options =
            KnownHosts::Dedicated(PathBuf::from("/data/known_hosts")).ssh_options();

        assert_eq!(
            options,
            vec![
                "-o".to_string(),
                "StrictHostKeyChecking=accept-new".to_string(),
                "-o".to_string(),
                "UserKnownHostsFile=/data/known_hosts".to_string(),
            ]
        );
    }

    #[test]
    fn the_fallback_options_turn_the_check_off() {
        let options = KnownHosts::FallbackToNull.ssh_options();

        assert_eq!(
            options,
            vec![
                "-o".to_string(),
                "StrictHostKeyChecking=no".to_string(),
                "-o".to_string(),
                "UserKnownHostsFile=/dev/null".to_string(),
            ]
        );
    }
}
