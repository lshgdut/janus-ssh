use crate::domain::Profile;
use crate::ssh::known_hosts::KnownHosts;

/// The environment variable that overrides the ssh executable.
///
/// The default is the system ssh. The override has two uses: a test can
/// point it at a fake ssh that never connects, and a user whose ssh lives
/// somewhere else (`/opt/homebrew/bin/ssh`, a mitmproxy wrapper) can point
/// it there.
pub const SSH_BIN_ENV: &str = "JANUS_SSH_BIN";

/// The ssh executable used when [`SSH_BIN_ENV`] is not set.
pub const DEFAULT_SSH_BIN: &str = "/usr/bin/ssh";

/// Mirrors `SSHCommandBuilder` from the Swift engine.
/// Builds the argv + env for `/usr/bin/ssh -N -T -L ...` invocations.
#[derive(Debug, Clone)]
pub struct SshCommand {
    pub executable: String,
    pub arguments: Vec<String>,
    pub environment: Vec<(String, String)>,
    pub working_directory: String,
}

/// The ssh executable to run.
///
/// [`SSH_BIN_ENV`] wins when it is set to something; the system ssh is the
/// default.
pub fn ssh_executable() -> String {
    match std::env::var(SSH_BIN_ENV) {
        Ok(path) if !path.trim().is_empty() => path,
        _ => DEFAULT_SSH_BIN.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct SshCommandBuilder {
    known_hosts: KnownHosts,
}

impl SshCommandBuilder {
    /// The builder for the real data directory.
    pub fn new() -> Self {
        Self::with_known_hosts(KnownHosts::resolve())
    }

    /// The builder for a known-hosts file the caller already resolved.
    pub fn with_known_hosts(known_hosts: KnownHosts) -> Self {
        Self { known_hosts }
    }

    /// Build the SSH command for a profile. Mandatory flags:
    ///   `-N -T -o ExitOnForwardFailure=yes -o BatchMode=yes`
    /// plus the host-key options of [`KnownHosts`] and the per-profile
    /// `-L <forward>` arguments.
    pub fn build(&self, profile: &Profile) -> Result<SshCommand, String> {
        let mut args = vec![
            "-N".to_string(),            // no remote command
            "-T".to_string(),            // no remote tty
            "-o".to_string(), "ExitOnForwardFailure=yes".to_string(),
            "-o".to_string(), "BatchMode=yes".to_string(),
            "-o".to_string(), "ServerAliveInterval=60".to_string(),
            "-o".to_string(), "ServerAliveCountMax=3".to_string(),
        ];

        // `StrictHostKeyChecking` and `UserKnownHostsFile` come from the
        // resolution, not from here — see `KnownHosts::ssh_options`.
        args.extend(self.known_hosts.ssh_options());

        for fwd in &profile.forwards {
            args.push("-L".to_string());
            args.push(fwd.ssh_argument());
        }

        args.push(profile.ssh_host_alias.clone());

        Ok(SshCommand {
            executable: ssh_executable(),
            arguments: args,
            environment: vec![
                ("SSH_AUTH_SOCK".to_string(), std::env::var("SSH_AUTH_SOCK").unwrap_or_default()),
                ("SSH_AGENT_PID".to_string(), std::env::var("SSH_AGENT_PID").unwrap_or_default()),
                ("HOME".to_string(), std::env::var("HOME").unwrap_or_default()),
                ("USER".to_string(), std::env::var("USER").unwrap_or_default()),
                ("PATH".to_string(), std::env::var("PATH").unwrap_or_default()),
                ("LANG".to_string(), std::env::var("LANG").unwrap_or_default()),
                ("LC_ALL".to_string(), std::env::var("LC_ALL").unwrap_or_default()),
                ("TMPDIR".to_string(), std::env::var("TMPDIR").unwrap_or_default()),
            ],
            working_directory: std::env::var("HOME").unwrap_or_else(|_| "/".to_string()),
        })
    }
}

impl Default for SshCommandBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Behavior, PortForward};
    use chrono::Utc;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn profile() -> Profile {
        Profile {
            id: Uuid::new_v4(),
            name: "test".to_string(),
            ssh_host_alias: "prod".to_string(),
            forwards: vec![PortForward {
                id: Uuid::new_v4(),
                local_host: "127.0.0.1".to_string(),
                local_port: 15432,
                remote_host: "10.20.0.15".to_string(),
                remote_port: 5432,
                label: None,
            }],
            behavior: Behavior::default(),
            project_id: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn args_of(known_hosts: KnownHosts) -> Vec<String> {
        SshCommandBuilder::with_known_hosts(known_hosts)
            .build(&profile())
            .unwrap()
            .arguments
    }

    #[test]
    fn the_dedicated_file_is_passed_to_ssh() {
        let args = args_of(KnownHosts::Dedicated(PathBuf::from("/data/known_hosts")));

        assert!(args.contains(&"UserKnownHostsFile=/data/known_hosts".to_string()));
        assert!(args.contains(&"StrictHostKeyChecking=accept-new".to_string()));
    }

    #[test]
    fn the_fallback_turns_the_host_key_check_off() {
        let args = args_of(KnownHosts::FallbackToNull);

        assert!(args.contains(&"UserKnownHostsFile=/dev/null".to_string()));
        assert!(args.contains(&"StrictHostKeyChecking=no".to_string()));
    }

    #[test]
    fn the_host_key_option_is_set_once() {
        // `ssh` takes the **first** value it sees for an option, so two
        // `StrictHostKeyChecking` flags would leave the second one dead —
        // and which one wins would be an accident of the argument order.
        for known_hosts in [
            KnownHosts::Dedicated(PathBuf::from("/data/known_hosts")),
            KnownHosts::FallbackToNull,
        ] {
            let args = args_of(known_hosts);
            let settings = args
                .iter()
                .filter(|a| a.starts_with("StrictHostKeyChecking="))
                .count();
            assert_eq!(settings, 1, "expected exactly one, got {args:?}");
        }
    }

    #[test]
    fn the_mandatory_flags_are_still_there() {
        let args = args_of(KnownHosts::Dedicated(PathBuf::from("/data/known_hosts")));

        for flag in [
            "-N",
            "-T",
            "ExitOnForwardFailure=yes",
            "BatchMode=yes",
            "ServerAliveInterval=60",
            "ServerAliveCountMax=3",
        ] {
            assert!(args.contains(&flag.to_string()), "missing {flag} in {args:?}");
        }
    }

    #[test]
    fn the_forwards_and_the_alias_still_come_last() {
        let args = args_of(KnownHosts::Dedicated(PathBuf::from("/data/known_hosts")));

        assert!(args.contains(&"127.0.0.1:15432:10.20.0.15:5432".to_string()));
        assert_eq!(args.last().map(String::as_str), Some("prod"));
    }
}
