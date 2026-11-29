use crate::domain::{ConnectionTestResult, ResolvedHostConfig, SshHost};
use crate::error::AppError;
use std::path::{Path, PathBuf};

/// How deep `Include` directives may nest.
///
/// OpenSSH allows 50 levels; this limit is only there to stop a config
/// that includes itself from looping forever.
const MAX_INCLUDE_DEPTH: usize = 16;

/// SSHConfigService — ~/.ssh/config parsing + connection tests.
/// Mirrors Swift engine `SSHConfigManager` / `SSHConfigProviding`.
pub struct SshConfigService {
    /// The user's home directory — `~` is expanded against it.
    home: PathBuf,
    /// The config file — `~/.ssh/config`.
    config_path: PathBuf,
}

impl SshConfigService {
    pub fn new() -> Self {
        let home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/"));
        let config_path = home.join(".ssh/config");
        Self { home, config_path }
    }

    /// The hosts the SSH config defines — every file it includes included.
    ///
    /// `Include` directives are followed the way `ssh` follows them: the
    /// included files' `Host` blocks are part of the same config. This
    /// matters: the common layout keeps the real hosts in
    /// `~/.ssh/config.d/*` and only holds the `Include` lines in
    /// `~/.ssh/config` — a parser that stopped at the first file would
    /// report *no* hosts at all.
    ///
    /// A file that cannot be read is skipped — `ssh` skips it too.
    pub async fn load_hosts(&self) -> Result<Vec<SshHost>, AppError> {
        let content = match tokio::fs::read_to_string(&self.config_path).await {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(AppError::Io {
                    path: self.config_path.display().to_string(),
                    reason: e.to_string(),
                })
            }
        };

        let mut hosts = Vec::new();
        let mut seen = Vec::new();
        collect_hosts(
            &content,
            &self.config_path,
            &self.home,
            &mut hosts,
            &mut seen,
            0,
        )
        .await?;
        Ok(hosts)
    }

    pub async fn resolve_host(&self, alias: &str) -> Result<ResolvedHostConfig, AppError> {
        // TODO: integrate with cc-switch-style ssh -G invocation.
        // For now return a stub with the alias.
        Ok(ResolvedHostConfig {
            alias: alias.to_string(),
            user: None,
            hostname: Some(alias.to_string()),
            port: Some(22),
            identity_files: vec![],
            proxy_jump: None,
            proxy_command: None,
        })
    }

    pub async fn test_connection(&self, alias: &str) -> Result<ConnectionTestResult, AppError> {
        let start = std::time::Instant::now();
        let output = tokio::process::Command::new("/usr/bin/ssh")
            .args([
                "-o", "BatchMode=yes",
                "-o", "ConnectTimeout=5",
                alias, "exit",
            ])
            .output()
            .await
            .map_err(|e| AppError::SshSpawnFailed { underlying: e.to_string() })?;

        let elapsed = start.elapsed().as_millis() as u32;
        if output.status.success() {
            Ok(ConnectionTestResult::Reachable { latency_ms: elapsed })
        } else {
            let reason = String::from_utf8_lossy(&output.stderr).to_string();
            Ok(ConnectionTestResult::Unreachable { reason })
        }
    }
}

/// Collect the hosts of one config file, following its `Include`s.
///
/// `seen` holds the files that were already read — the same file twice
/// (a config that includes itself, or two includes of one file) is read
/// once.
async fn collect_hosts(
    content: &str,
    path: &Path,
    home: &Path,
    hosts: &mut Vec<SshHost>,
    seen: &mut Vec<PathBuf>,
    depth: usize,
) -> Result<(), AppError> {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if seen.contains(&canonical) {
        return Ok(());
    }
    seen.push(canonical);

    for item in parse_ssh_config(content) {
        match item {
            ConfigItem::Host(host) => hosts.push(host),
            ConfigItem::Include(patterns) => {
                if depth >= MAX_INCLUDE_DEPTH {
                    continue;
                }
                for pattern in patterns {
                    for file in expand_include(&pattern, home) {
                        // A file that cannot be read is skipped — `ssh`
                        // skips it too.
                        if let Ok(text) = tokio::fs::read_to_string(&file).await {
                            // Boxed: the recursion would otherwise make
                            // the future infinitely sized.
                            Box::pin(collect_hosts(
                                &text, &file, home, hosts, seen, depth + 1,
                            ))
                            .await?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// One thing a config file says.
enum ConfigItem {
    /// A `Host` block.
    Host(SshHost),
    /// An `Include` directive — the patterns it names.
    Include(Vec<String>),
}

/// Minimal SSH config parser — extracts `Host` blocks and `Include`
/// directives.
///
/// `Match` blocks and the other keywords are not understood yet, and the
/// options of a `Host *` pattern are dropped — an SSH config is a flat
/// list of "first match wins" keywords, and this is not that.
fn parse_ssh_config(content: &str) -> Vec<ConfigItem> {
    let mut items = Vec::new();
    let mut aliases: Vec<String> = Vec::new();
    let mut options: std::collections::HashMap<String, String> = std::collections::HashMap::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (key, value) = match trimmed.split_once(char::is_whitespace) {
            Some((k, v)) => (k, strip_comment(v).trim()),
            None => continue,
        };

        if key.eq_ignore_ascii_case("Host") {
            // The previous block ends here.
            for alias in std::mem::take(&mut aliases) {
                items.push(ConfigItem::Host(build_host(&alias, &options)));
            }
            options.clear();
            for alias in value.split_whitespace() {
                // A pattern is not an alias — `Host *` matches every host,
                // it does not name one.
                if alias.contains('*') || alias.contains('?') {
                    continue;
                }
                aliases.push(alias.to_string());
            }
        } else if key.eq_ignore_ascii_case("Include") {
            items.push(ConfigItem::Include(
                value.split_whitespace().map(str::to_string).collect(),
            ));
        } else if !aliases.is_empty() {
            options.insert(key.to_string(), value.to_string());
        }
    }

    for alias in aliases {
        items.push(ConfigItem::Host(build_host(&alias, &options)));
    }
    items
}

/// A config line's value, without its trailing comment.
///
/// `#` starts a comment in an SSH config wherever it appears.
fn strip_comment(value: &str) -> &str {
    match value.find('#') {
        Some(at) => value[..at].trim_end(),
        None => value,
    }
}

/// The files an `Include` pattern names.
///
/// `~` is expanded to the home directory; a relative path is relative to
/// `~/.ssh/` (the way `ssh` reads it); a pattern whose last component
/// holds a `*` or a `?` is matched against the files in that directory.
fn expand_include(pattern: &str, home: &Path) -> Vec<PathBuf> {
    let expanded = expand_tilde(pattern, home);
    let path = if Path::new(&expanded).is_absolute() {
        PathBuf::from(expanded)
    } else {
        home.join(".ssh").join(expanded)
    };

    let name = match path.file_name() {
        Some(name) => name.to_string_lossy().to_string(),
        None => return Vec::new(),
    };
    if !name.contains('*') && !name.contains('?') {
        return vec![path];
    }

    let dir = match path.parent() {
        Some(dir) => dir.to_path_buf(),
        None => return Vec::new(),
    };
    let mut files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .flatten()
            .filter(|entry| {
                matches_pattern(&name, &entry.file_name().to_string_lossy())
            })
            .map(|entry| entry.path())
            .collect(),
        Err(_) => Vec::new(),
    };
    files.sort();
    files
}

/// A path with `~` expanded to the home directory.
fn expand_tilde(path: &str, home: &Path) -> String {
    if path == "~" {
        return home.display().to_string();
    }
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest).display().to_string(),
        None => path.to_string(),
    }
}

/// Does `name` match a pattern with `*` and `?`?
///
/// `*` matches any run of characters, `?` exactly one. Neither matches
/// a leading `.` — the way a shell glob behaves.
fn matches_pattern(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    matches_at(&pattern, 0, &name, 0)
}

fn matches_at(pattern: &[char], pi: usize, name: &[char], ni: usize) -> bool {
    if pi == pattern.len() {
        return ni == name.len();
    }
    match pattern[pi] {
        '*' => {
            // A wildcard never matches a leading dot.
            if ni == 0 && name.first() == Some(&'.') {
                return false;
            }
            (ni..=name.len()).any(|skip| matches_at(pattern, pi + 1, name, skip))
        }
        '?' => {
            if ni < name.len() && !(ni == 0 && name[ni] == '.') {
                matches_at(pattern, pi + 1, name, ni + 1)
            } else {
                false
            }
        }
        literal => {
            if ni < name.len() && name[ni] == literal {
                matches_at(pattern, pi + 1, name, ni + 1)
            } else {
                false
            }
        }
    }
}

fn build_host(alias: &str, options: &std::collections::HashMap<String, String>) -> SshHost {
    SshHost {
        alias: alias.to_string(),
        user: options.get("User").cloned(),
        hostname: options.get("HostName").cloned(),
        port: options.get("Port").and_then(|p| p.parse().ok()),
        identity_files: options.get("IdentityFile").cloned().map(|s| vec![s]).unwrap_or_default(),
        proxy_jump: options.get("ProxyJump").cloned(),
        forward_agent: options.get("ForwardAgent").map(|v| v.eq_ignore_ascii_case("yes")),
        server_alive_interval: options.get("ServerAliveInterval").and_then(|v| v.parse().ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The aliases a config file names.
    fn aliases(items: Vec<ConfigItem>) -> Vec<String> {
        items
            .into_iter()
            .filter_map(|item| match item {
                ConfigItem::Host(host) => Some(host.alias),
                ConfigItem::Include(_) => None,
            })
            .collect()
    }

    #[test]
    fn a_host_block_names_one_alias() {
        let items = parse_ssh_config("Host prod\n  HostName p.example.com\n");
        assert_eq!(aliases(items), vec!["prod"]);
    }

    #[test]
    fn a_host_line_may_name_several_aliases() {
        // `Host foo bar` defines two hosts — the parser used to read it
        // as one alias spelled "foo bar".
        let items = parse_ssh_config("Host foo bar\n  User gopher\n");
        assert_eq!(aliases(items), vec!["foo", "bar"]);
    }

    #[test]
    fn a_pattern_is_not_an_alias() {
        let items = parse_ssh_config("Host *\n  ServerAliveInterval 60\nHost prod\n");
        assert_eq!(aliases(items), vec!["prod"]);
    }

    #[test]
    fn a_trailing_comment_is_not_part_of_the_value() {
        let items = parse_ssh_config("Host prod # the production box\n  HostName p.example.com\n");
        assert_eq!(aliases(items), vec!["prod"]);

        let items = parse_ssh_config("Host prod\n  HostName p.example.com # where it lives\n");
        let hosts: Vec<SshHost> = items
            .into_iter()
            .filter_map(|item| match item {
                ConfigItem::Host(host) => Some(host),
                ConfigItem::Include(_) => None,
            })
            .collect();
        assert_eq!(hosts[0].hostname.as_deref(), Some("p.example.com"));
    }

    #[test]
    fn an_include_directive_names_its_patterns() {
        let items = parse_ssh_config("Include ~/.ssh/config.d/* ~/.ssh/other\n");
        let patterns: Vec<String> = items
            .into_iter()
            .filter_map(|item| match item {
                ConfigItem::Include(patterns) => Some(patterns),
                ConfigItem::Host(_) => None,
            })
            .flatten()
            .collect();
        assert_eq!(patterns, vec!["~/.ssh/config.d/*", "~/.ssh/other"]);
    }

    #[test]
    fn a_glob_matches_the_files_of_its_directory() {
        assert!(matches_pattern("*", "config"));
        assert!(matches_pattern("conf*", "config"));
        assert!(matches_pattern("conf?g", "config"));
        assert!(!matches_pattern("conf?", "config"));
        assert!(matches_pattern("*.conf", "other.conf"));
        // A wildcard never matches a leading dot.
        assert!(!matches_pattern("*", ".hidden"));
    }

    #[test]
    fn an_include_is_resolved_against_the_home_directory() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();

        let files = expand_include("~/.ssh/one", home);
        assert_eq!(files, vec![home.join(".ssh/one")]);

        // A relative path is relative to ~/.ssh/.
        let files = expand_include("one", home);
        assert_eq!(files, vec![home.join(".ssh/one")]);
    }

    #[tokio::test]
    async fn the_hosts_of_an_included_file_are_collected() {
        // The layout most machines have: ~/.ssh/config holds the
        // `Include` lines, the hosts live in ~/.ssh/config.d/.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let config_dir = home.join(".ssh/config.d");
        std::fs::create_dir_all(&config_dir).unwrap();
        let config = home.join(".ssh/config");
        std::fs::write(&config, "Include ~/.ssh/config.d/*\n").unwrap();
        std::fs::write(config_dir.join("prod"), "Host prod\n  HostName p.example.com\n").unwrap();

        let content = std::fs::read_to_string(&config).unwrap();
        let mut hosts = Vec::new();
        let mut seen = Vec::new();
        collect_hosts(&content, &config, home, &mut hosts, &mut seen, 0)
            .await
            .unwrap();

        assert_eq!(
            hosts.iter().map(|h| h.alias.as_str()).collect::<Vec<_>>(),
            vec!["prod"]
        );
    }

    #[tokio::test]
    async fn a_file_that_is_included_twice_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let config_dir = home.join(".ssh/config.d");
        std::fs::create_dir_all(&config_dir).unwrap();
        let config = home.join(".ssh/config");
        std::fs::write(
            &config,
            "Include ~/.ssh/config.d/one\nInclude ~/.ssh/config.d/one\n",
        )
        .unwrap();
        std::fs::write(config_dir.join("one"), "Host prod\n").unwrap();

        let content = std::fs::read_to_string(&config).unwrap();
        let mut hosts = Vec::new();
        let mut seen = Vec::new();
        collect_hosts(&content, &config, home, &mut hosts, &mut seen, 0)
            .await
            .unwrap();

        assert_eq!(
            hosts.iter().map(|h| h.alias.as_str()).collect::<Vec<_>>(),
            vec!["prod"]
        );
    }
}
