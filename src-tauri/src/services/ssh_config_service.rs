use crate::domain::{ConnectionTestResult, ResolvedHostConfig, SshHost};
use crate::error::AppError;
use std::collections::HashMap;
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
    /// `false` when the environment has no `HOME` — then `~` has nothing
    /// to expand against and no config can be found.
    home_is_set: bool,
}

impl SshConfigService {
    pub fn new() -> Self {
        let (home, home_is_set) = match std::env::var("HOME") {
            Ok(home) => (PathBuf::from(home), true),
            Err(_) => (PathBuf::from("/"), false),
        };
        let config_path = home.join(".ssh/config");
        Self {
            home,
            config_path,
            home_is_set,
        }
    }

    /// The service for a given home directory.
    ///
    /// [`SshConfigService::new`] reads `HOME` from the environment; this
    /// one is *told* where the home is. The tests need that: a test
    /// cannot move the process's `HOME` without disturbing the tests
    /// running beside it.
    pub fn in_home(home: PathBuf) -> Self {
        let config_path = home.join(".ssh/config");
        Self {
            home,
            config_path,
            home_is_set: true,
        }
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
        Ok(self.load_config().await?.hosts)
    }

    /// The config's hosts, its `Host` patterns, and whether it was there.
    ///
    /// "The config says no" and "there is no config" are different
    /// answers, so the difference is kept: `config_found` says which one
    /// it is.
    pub async fn load_config(&self) -> Result<SshConfigContents, AppError> {
        let content = match tokio::fs::read_to_string(&self.config_path).await {
            Ok(c) => c,
            // No config at all is not an error — `ssh` works without one.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(SshConfigContents::missing())
            }
            Err(e) => {
                return Err(AppError::Io {
                    path: self.config_path.display().to_string(),
                    reason: e.to_string(),
                })
            }
        };

        let mut collected = Collected::default();
        collect_blocks(
            &content,
            &self.config_path,
            &self.home,
            &mut collected,
            0,
        )
        .await?;
        Ok(SshConfigContents {
            hosts: build_hosts(&collected.blocks),
            // The pattern list of every block — what says whether a name
            // the user typed is one `ssh` would accept.
            patterns: collected
                .blocks
                .iter()
                .map(|block| block.patterns.clone())
                .collect(),
            config_found: true,
        })
    }

    /// Does the SSH config define this name?
    ///
    /// The name is matched the way `ssh` matches it: against every `Host`
    /// block's pattern list, case-insensitively. A literal alias is a
    /// pattern that matches exactly one name, so both go through the
    /// same check — `Host prod*` defines `prod` the way `ssh` reads it.
    ///
    /// `Err` when there is no config to ask — the error says why, because
    /// "there is no config" is a different answer from "that name is not
    /// in the config".
    pub async fn known_alias(&self, name: &str) -> Result<bool, AppError> {
        let contents = self.load_config().await?;
        if !contents.config_found {
            return Err(self.no_config_error());
        }
        Ok(contents.knows(name))
    }

    /// The error for "there is no SSH config to read".
    fn no_config_error(&self) -> AppError {
        if self.home_is_set {
            AppError::SshConfigMissing {
                path: self.config_path.display().to_string(),
            }
        } else {
            AppError::SshHomeUnset
        }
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

/// What the SSH config says.
pub struct SshConfigContents {
    /// The hosts the config names literally, in the order it names them.
    pub hosts: Vec<SshHost>,
    /// The pattern list of every `Host` block — `Host prod*` is `["prod*"]`.
    pub patterns: Vec<Vec<String>>,
    /// `false` when there was no SSH config to read.
    pub config_found: bool,
}

impl SshConfigContents {
    /// A config that was not there.
    fn missing() -> Self {
        Self {
            hosts: Vec::new(),
            patterns: Vec::new(),
            config_found: false,
        }
    }

    /// Does the config define this name?
    ///
    /// A name is known when a `Host` block's pattern list matches it. The
    /// fallback `*` does not count: it matches every name, so it cannot
    /// tell a typo from a real host.
    pub fn knows(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.patterns
            .iter()
            .any(|list| list.iter().any(|pattern| pattern_matches(pattern, &name)))
    }
}

/// Does a `Host` pattern match a name?
///
/// The name is lowercased already — `ssh` matches host names
/// case-insensitively.
///
/// A negated pattern (`!foo`) excludes a name rather than naming one,
/// and the bare `*` is the fallback: it matches everything, so it proves
/// nothing.
fn pattern_matches(pattern: &str, lowered_name: &str) -> bool {
    if pattern.starts_with('!') || pattern == "*" {
        return false;
    }
    matches_pattern(&pattern.to_lowercase(), lowered_name)
}

/// What the parser accumulates while it walks the config files.
#[derive(Default)]
struct Collected {
    /// The `Host` blocks, in the order the config lists them.
    ///
    /// The blocks are kept whole — every block that applies to a name
    /// contributes its options to that name, so a block that names
    /// nothing (`Host *`) still matters.
    blocks: Vec<HostBlock>,
    /// The files that were read — the same file twice is read once.
    seen: Vec<PathBuf>,
}

/// Collect the blocks of one config file, following its `Include`s.
///
/// `collected.seen` holds the files that were already read — the same
/// file twice (a config that includes itself, or two includes of one
/// file) is read once.
async fn collect_blocks(
    content: &str,
    path: &Path,
    home: &Path,
    collected: &mut Collected,
    depth: usize,
) -> Result<(), AppError> {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if collected.seen.contains(&canonical) {
        return Ok(());
    }
    collected.seen.push(canonical);

    for item in parse_ssh_config(content) {
        match item {
            ConfigItem::Host(block) => {
                collected.blocks.push(block);
            }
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
                            Box::pin(collect_blocks(
                                &text, &file, home, collected, depth + 1,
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

/// The hosts the config names.
///
/// A name is listed once, even when several blocks name it — `ssh` has
/// one host there, and the GUI's picker would show it twice.
///
/// The options of a host are the options of *every* block that applies
/// to it, merged keyword by keyword.
fn build_hosts(blocks: &[HostBlock]) -> Vec<SshHost> {
    let mut hosts = Vec::new();
    for block in blocks {
        for alias in &block.aliases {
            push_host(&mut hosts, blocks, alias);
        }
    }
    hosts
}

/// Add a host — the first definition of an alias wins.
///
/// A config can name the same alias twice: two included files that both
/// define it, say. `ssh` takes the first value it finds for a keyword,
/// so the alias is defined once — listing it twice would show it twice
/// in the GUI's picker.
///
/// The name is compared case-insensitively: `ssh` matches host names
/// that way, so `Host Prod` and `Host prod` are one host.
fn push_host(hosts: &mut Vec<SshHost>, blocks: &[HostBlock], alias: &str) {
    if hosts
        .iter()
        .any(|known| known.alias.eq_ignore_ascii_case(alias))
    {
        return;
    }
    hosts.push(build_host(alias, &merged_options(blocks, alias)));
}

/// The options that apply to one name.
///
/// `ssh` reads a config in order and keeps the **first** value it finds
/// for a keyword, so the options of every block that matches the name
/// are merged keyword by keyword — the earlier block wins.
///
/// `IdentityFile` is the exception: `ssh` accumulates it, so every
/// value is kept.
#[derive(Default)]
struct MergedOptions {
    /// The first value of each keyword.
    values: HashMap<String, String>,
    /// Every `IdentityFile` value, in the order the config lists them.
    identity_files: Vec<String>,
}

impl MergedOptions {
    /// Add one keyword-value pair.
    ///
    /// The first value of a keyword wins; `IdentityFile` accumulates.
    fn add(&mut self, key: &str, value: &str) {
        if key == "identityfile" {
            self.identity_files.push(value.to_string());
            return;
        }
        self.values
            .entry(key.to_string())
            .or_insert_with(|| value.to_string());
    }

    /// The value of a keyword — the first one that was set.
    fn value(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }
}

/// The options that apply to `name`.
///
/// Every block whose pattern list matches the name contributes, in the
/// order the config lists the blocks — `ssh` keeps the first value it
/// finds for a keyword.
fn merged_options(blocks: &[HostBlock], name: &str) -> MergedOptions {
    let mut merged = MergedOptions::default();
    for block in blocks {
        if !block_applies_to(block, name) {
            continue;
        }
        for (key, value) in &block.options {
            merged.add(key, value);
        }
    }
    merged
}

/// Does a `Host` block apply to this name?
///
/// The block applies when one of its patterns matches the name and none
/// of its negated patterns does: `Host prod !dev` is about `prod` and
/// not about `dev`.
///
/// The name is matched case-insensitively — `ssh` matches host names
/// that way, so `Host Prod` applies to `prod`.
fn block_applies_to(block: &HostBlock, name: &str) -> bool {
    let name = name.to_lowercase();
    let mut applies = false;
    for pattern in &block.patterns {
        if let Some(excluded) = pattern.strip_prefix('!') {
            if matches_pattern(&excluded.to_lowercase(), &name) {
                return false;
            }
        } else if matches_pattern(&pattern.to_lowercase(), &name) {
            applies = true;
        }
    }
    applies
}

/// One thing a config file says.
enum ConfigItem {
    /// A `Host` block — the aliases it names, the patterns it matches and
    /// the options it sets.
    ///
    /// The block keeps the place it stands in the file: `ssh` reads a
    /// config in order, and the first definition of an alias wins.
    Host(HostBlock),
    /// An `Include` directive — the patterns it names.
    Include(Vec<String>),
}

/// One `Host` block of the config.
///
/// The block keeps its pattern list even when it names nothing:
/// `Host *` sets options for every host, and those options belong to
/// the hosts the config names elsewhere.
struct HostBlock {
    /// The aliases the block names — one per literal name.
    ///
    /// A pattern is not an alias (`Host *` names every host, it does not
    /// name one), but it is what says whether a name the user typed is
    /// one `ssh` would accept.
    aliases: Vec<String>,
    /// The block's pattern list — `Host prod*` is `["prod*"]`.
    patterns: Vec<String>,
    /// The options the block sets, in the order the file lists them.
    ///
    /// A list, not a map: a keyword may be set twice in one block, and
    /// `ssh` keeps the **first** value it sees.
    options: Vec<(String, String)>,
}

/// Minimal SSH config parser — extracts `Host` blocks and `Include`
/// directives.
///
/// The keywords of an SSH config are case-insensitive, so they are stored
/// lowercased: `Hostname` and `HostName` are the same keyword, and a
/// config that spells it the other way used to lose its host and its
/// user.
///
/// A line is split into its keyword and its value by [`split_keyword_value`]
/// — the rules it follows are the ones `ssh` follows.
///
/// The options of a block are kept even when the block names no host:
/// `Host *` sets options for every host. This parser used to drop them
/// — an SSH config is a flat list of "first match wins" keywords, and
/// this was not that — and the blocks are merged that way now, keyword
/// by keyword (see [`merged_options`]).
///
/// A `Match` block ends the current `Host` block. Its options belong to
/// a condition this parser does not evaluate, and letting them fall into
/// the `Host` block above would report a host and a user the config
/// never gave it.
fn parse_ssh_config(content: &str) -> Vec<ConfigItem> {
    let mut items = Vec::new();
    let mut aliases: Vec<String> = Vec::new();
    let mut patterns: Vec<String> = Vec::new();
    let mut options: Vec<(String, String)> = Vec::new();
    // Where the current block goes in `items`. The block is only complete
    // when the next `Host` (or the end of the file) comes, but it has to
    // keep the place it stands in: `ssh` reads a config in order, and an
    // `Include` between two blocks is read between them.
    let mut block_at = 0;

    for line in content.lines() {
        let (key, value) = match split_keyword_value(line) {
            Some(pair) => pair,
            None => continue,
        };

        if key.eq_ignore_ascii_case("Host") {
            // The previous block ends here.
            flush_block(
                &mut items,
                &mut aliases,
                &mut patterns,
                &mut options,
                block_at,
            );
            let written: Vec<String> = value.split_whitespace().map(str::to_string).collect();
            for alias in &written {
                // A pattern is not an alias — `Host *` matches every host,
                // it does not name one.
                if alias.contains('*') || alias.contains('?') {
                    continue;
                }
                // A negated pattern excludes a name, it does not name
                // one either: `Host prod !dev` is about `prod`.
                if alias.starts_with('!') {
                    continue;
                }
                aliases.push(alias.to_string());
            }
            patterns = written;
            block_at = items.len();
        } else if key.eq_ignore_ascii_case("Match") {
            // A `Match` block is a conditional block: its options apply
            // when the condition holds, which this parser does not
            // evaluate. Dropping them beats attributing them to the
            // `Host` block above.
            flush_block(
                &mut items,
                &mut aliases,
                &mut patterns,
                &mut options,
                block_at,
            );
            block_at = items.len();
        } else if key.eq_ignore_ascii_case("Include") {
            items.push(ConfigItem::Include(
                value.split_whitespace().map(str::to_string).collect(),
            ));
        } else if !patterns.is_empty() {
            // A block is open — its options are recorded.
            //
            // The block counts even when it names nothing: `Host *` sets
            // options for every host, and `ssh` applies them. Dropping
            // them (because the block has no literal alias) is what made
            // `Host *` + `User`/`IdentityFile` invisible.
            //
            // The keywords are case-insensitive.
            options.push((key.to_ascii_lowercase(), value));
        }
    }

    flush_block(
        &mut items,
        &mut aliases,
        &mut patterns,
        &mut options,
        block_at,
    );
    items
}

/// End the current block — its aliases, patterns and options become a
/// block item.
///
/// The item goes to `at`, the place the block stands in the file.
fn flush_block(
    items: &mut Vec<ConfigItem>,
    aliases: &mut Vec<String>,
    patterns: &mut Vec<String>,
    options: &mut Vec<(String, String)>,
    at: usize,
) {
    let aliases = std::mem::take(aliases);
    let patterns = std::mem::take(patterns);
    let options = std::mem::take(options);
    if patterns.is_empty() {
        // No block was open — nothing to record.
        return;
    }
    items.insert(
        at,
        ConfigItem::Host(HostBlock {
            aliases,
            patterns,
            options,
        }),
    );
}

/// Split a config line into its keyword and its value.
///
/// The rules are the ones `ssh` follows — they were checked against the
/// OpenSSH on this machine (`ssh -G` on OpenSSH 10.2), not guessed:
///
/// - The keyword and its value may be separated by whitespace **or** by
///   an `=`: `HostName p.example.com` and `HostName=p.example.com` say
///   the same thing. The `=` may also stand on its own, with whitespace
///   around it: `HostName = p.example.com` is the same as well.
/// - A `#` starts a comment when it **begins a token** — at the start of
///   the line, or right after the whitespace or the `=` that separated it
///   from the keyword. A `#` inside a token is an ordinary character:
///   `HostName p.example#bar.com` names that host, it does not cut the
///   line short.
///
/// `None` for a line that carries no keyword — an empty line, a comment,
/// or a keyword with no value at all (`ssh` rejects those with "no
/// argument after keyword"; dropping the line keeps the keyword unset,
/// which is what a reader of the config would take from it).
fn split_keyword_value(line: &str) -> Option<(String, String)> {
    let rest = line.trim_start();

    // A comment line.
    if rest.starts_with('#') {
        return None;
    }

    // The keyword ends at the first whitespace or `=`.
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let keyword = rest[..end].to_string();

    // The value may be separated from the keyword by whitespace, by an
    // `=`, or by both.
    let value = rest[end..].trim_start();
    let value = value.strip_prefix('=').unwrap_or(value).trim_start();

    // The comment, if there is one.
    let value = match comment_start(value) {
        Some(at) => &value[..at],
        None => value,
    };
    let value = value.trim_end();

    if value.is_empty() {
        return None;
    }

    Some((keyword, value.to_string()))
}

/// Where the comment of a value starts.
///
/// A `#` begins a comment when it starts a token — at the beginning of the
/// value, or right after whitespace. A `#` inside a token is an ordinary
/// character, so `p.example#bar.com` is a hostname and not a hostname
/// followed by a comment.
fn comment_start(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'#' && (at == 0 || bytes[at - 1].is_ascii_whitespace()) {
            return Some(at);
        }
        at += 1;
    }
    None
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

/// Build a host from the options that apply to it.
///
/// The options are the merged ones — every block that applies to the
/// name, keyword by keyword, first value first. The keywords are
/// lowercased: the keywords of an SSH config are case-insensitive.
fn build_host(alias: &str, options: &MergedOptions) -> SshHost {
    SshHost {
        alias: alias.to_string(),
        user: options.value("user"),
        hostname: options.value("hostname"),
        port: options.value("port").and_then(|p| p.parse().ok()),
        identity_files: options.identity_files.clone(),
        proxy_jump: options.value("proxyjump"),
        forward_agent: options.value("forwardagent").map(|v| v.eq_ignore_ascii_case("yes")),
        server_alive_interval: options
            .value("serveraliveinterval")
            .and_then(|v| v.parse().ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The aliases a config file names.
    fn aliases(items: Vec<ConfigItem>) -> Vec<String> {
        items
            .into_iter()
            .flat_map(|item| match item {
                ConfigItem::Host(block) => block.aliases,
                ConfigItem::Include(_) => Vec::new(),
            })
            .collect()
    }

    /// The blocks a config file holds.
    fn blocks(items: Vec<ConfigItem>) -> Vec<HostBlock> {
        items
            .into_iter()
            .filter_map(|item| match item {
                ConfigItem::Host(block) => Some(block),
                ConfigItem::Include(_) => None,
            })
            .collect()
    }

    /// The hosts a config file names.
    ///
    /// Built the way the service builds them — the options of every
    /// block that applies to a name, merged.
    fn hosts_of(items: Vec<ConfigItem>) -> Vec<SshHost> {
        build_hosts(&blocks(items))
    }

    /// The pattern lists a config file holds.
    fn patterns(items: Vec<ConfigItem>) -> Vec<Vec<String>> {
        items
            .into_iter()
            .filter_map(|item| match item {
                ConfigItem::Host(block) => Some(block.patterns),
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
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].hostname.as_deref(), Some("p.example.com"));
    }

    #[test]
    fn a_keyword_is_case_insensitive() {
        // `Hostname` is the same keyword as `HostName` — `ssh` does not
        // care about the case, so the parser must not either. A config
        // that spells it the other way used to lose its host and user.
        let items = parse_ssh_config(
            "Host prod\n  Hostname p.example.com\n  USER gopher\n  Port 2222\n",
        );
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].hostname.as_deref(), Some("p.example.com"));
        assert_eq!(hosts[0].user.as_deref(), Some("gopher"));
        assert_eq!(hosts[0].port, Some(2222));
    }

    #[test]
    fn a_match_block_does_not_leak_into_the_host_block_above() {
        // The options of a `Match` block belong to a condition this
        // parser does not evaluate. Letting them fall into the `Host`
        // block above reported a host and a user the config never gave
        // it.
        let items = parse_ssh_config(
            "Host prod\n  HostName p.example.com\n  User gopher\n\
             Match host foo\n  User nobody\n  HostName wrong.example.com\n",
        );
        let hosts = hosts_of(items);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].hostname.as_deref(), Some("p.example.com"));
        assert_eq!(hosts[0].user.as_deref(), Some("gopher"));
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
    fn a_host_block_keeps_its_patterns() {
        // The pattern is not a host — but it is what says whether a name
        // the user typed is one `ssh` would accept.
        let items = parse_ssh_config("Host prod* web\n  HostName p.example.com\n");
        assert_eq!(
            patterns(items),
            vec![vec!["prod*".to_string(), "web".to_string()]]
        );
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

    /// The hosts of a config, read the way the service reads it.
    async fn collect(content: &str, path: &Path, home: &Path) -> Vec<SshHost> {
        let mut collected = Collected::default();
        collect_blocks(content, path, home, &mut collected, 0)
            .await
            .unwrap();
        build_hosts(&collected.blocks)
    }

    /// The aliases a list of hosts holds.
    fn aliases_of(hosts: &[SshHost]) -> Vec<String> {
        hosts.iter().map(|h| h.alias.clone()).collect()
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
        let hosts = collect(&content, &config, home).await;

        assert_eq!(aliases_of(&hosts), vec!["prod"]);
    }

    #[tokio::test]
    async fn a_glob_include_finds_every_file_it_matches() {
        // The glob is expanded against the directory — end to end, not
        // only in the matcher.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let config_dir = home.join(".ssh/config.d");
        std::fs::create_dir_all(&config_dir).unwrap();
        let config = home.join(".ssh/config");
        std::fs::write(&config, "Include ~/.ssh/config.d/*\n").unwrap();
        std::fs::write(config_dir.join("one"), "Host prod\n  HostName p.example.com\n").unwrap();
        std::fs::write(config_dir.join("two"), "Host web\n  HostName w.example.com\n").unwrap();

        let content = std::fs::read_to_string(&config).unwrap();
        let hosts = collect(&content, &config, home).await;

        assert_eq!(aliases_of(&hosts), vec!["prod", "web"]);
        assert_eq!(
            hosts[0].hostname.as_deref(),
            Some("p.example.com")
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
        let hosts = collect(&content, &config, home).await;

        assert_eq!(aliases_of(&hosts), vec!["prod"]);
    }

    #[tokio::test]
    async fn an_include_cycle_ends() {
        // a includes b, b includes a. Without the "already read" set the
        // walk would go round and round — a command the user runs by
        // hand would hang.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        let a = home.join(".ssh/a");
        let b = home.join(".ssh/b");
        std::fs::write(&a, "Include ~/.ssh/b\nHost prod\n").unwrap();
        std::fs::write(&b, "Include ~/.ssh/a\nHost web\n").unwrap();

        let content = std::fs::read_to_string(&a).unwrap();
        let hosts = collect(&content, &a, home).await;

        // The `Include` stands before `Host prod` in the file, and `ssh`
        // reads a config in order — so b's host comes first.
        assert_eq!(aliases_of(&hosts), vec!["web", "prod"]);
    }

    #[tokio::test]
    async fn an_include_that_names_no_file_is_skipped() {
        // `ssh` skips a file it cannot read; so does the parser.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        let config = home.join(".ssh/config");
        std::fs::write(&config, "Include ~/.ssh/nowhere\nHost prod\n").unwrap();

        let content = std::fs::read_to_string(&config).unwrap();
        let hosts = collect(&content, &config, home).await;

        assert_eq!(aliases_of(&hosts), vec!["prod"]);
    }

    #[tokio::test]
    async fn an_include_with_an_absolute_path_is_followed() {
        // A path that is not under ~/.ssh/ is followed too — `ssh` does
        // the same.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(elsewhere.join("prod"), "Host prod\n").unwrap();
        let config = home.join(".ssh/config");
        std::fs::write(
            &config,
            format!("Include {}\n", elsewhere.join("prod").display()),
        )
        .unwrap();

        let content = std::fs::read_to_string(&config).unwrap();
        let hosts = collect(&content, &config, home).await;

        assert_eq!(aliases_of(&hosts), vec!["prod"]);
    }

    #[tokio::test]
    async fn a_chain_of_includes_stops_at_the_depth_limit() {
        // A config that includes the next file over and over must end —
        // the depth limit is what ends it.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        let chain = 20;
        for index in 0..chain {
            let mut text = format!("Host h{index}\n");
            if index + 1 < chain {
                text.push_str(&format!("Include ~/.ssh/f{}\n", index + 1));
            }
            std::fs::write(home.join(format!(".ssh/f{index}")), text).unwrap();
        }

        let first = home.join(".ssh/f0");
        let content = std::fs::read_to_string(&first).unwrap();
        let hosts = collect(&content, &first, home).await;

        let aliases = aliases_of(&hosts);
        assert!(!aliases.is_empty());
        assert!(
            aliases.len() <= MAX_INCLUDE_DEPTH + 1,
            "the chain ran deeper than the limit: {}",
            aliases.len()
        );
        assert!(
            aliases.len() < chain,
            "the chain did not stop: {}",
            aliases.len()
        );
    }

    #[tokio::test]
    async fn an_alias_defined_in_two_files_is_listed_once() {
        // Two included files define the same alias. `ssh` has one host
        // there; listing it twice would show it twice in the picker.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let config_dir = home.join(".ssh/config.d");
        std::fs::create_dir_all(&config_dir).unwrap();
        let config = home.join(".ssh/config");
        std::fs::write(&config, "Include ~/.ssh/config.d/*\n").unwrap();
        std::fs::write(config_dir.join("one"), "Host prod\n  HostName p.example.com\n").unwrap();
        std::fs::write(config_dir.join("two"), "Host prod\n  HostName other.example.com\n").unwrap();

        let content = std::fs::read_to_string(&config).unwrap();
        let hosts = collect(&content, &config, home).await;

        assert_eq!(aliases_of(&hosts), vec!["prod"]);
        // The first definition wins — the one the file order names first.
        assert_eq!(
            hosts[0].hostname.as_deref(),
            Some("p.example.com")
        );
    }

    #[tokio::test]
    async fn a_host_pattern_defines_the_names_it_matches() {
        // `ssh prod` works with `Host prod*` in the config — so `prod`
        // is a name the config knows.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(
            home.join(".ssh/config"),
            "Host prod*\n  HostName p.example.com\n",
        )
        .unwrap();

        let service = SshConfigService::in_home(home.to_path_buf());
        assert!(service.known_alias("prod").await.unwrap());
        assert!(!service.known_alias("dev").await.unwrap());
    }

    #[tokio::test]
    async fn the_fallback_pattern_defines_nothing() {
        // `Host *` matches every name, so it cannot tell a typo from a
        // real host: it proves nothing.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(
            home.join(".ssh/config"),
            "Host *\n  ServerAliveInterval 60\n",
        )
        .unwrap();

        let service = SshConfigService::in_home(home.to_path_buf());
        assert!(!service.known_alias("prod").await.unwrap());
    }

    #[tokio::test]
    async fn an_alias_is_matched_case_insensitively() {
        // `ssh PROD` works with `Host prod` in the config.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/config"), "Host prod\n").unwrap();

        let service = SshConfigService::in_home(home.to_path_buf());
        assert!(service.known_alias("PROD").await.unwrap());
        assert!(service.known_alias("prod").await.unwrap());
    }

    #[tokio::test]
    async fn a_missing_config_is_not_an_unknown_alias() {
        // "There is no config" is a different answer from "that name is
        // not in the config" — the first one is about the machine, the
        // second one is about the name.
        let dir = tempfile::tempdir().unwrap();
        let service = SshConfigService::in_home(dir.path().to_path_buf());

        let error = service.known_alias("prod").await.unwrap_err();
        assert_eq!(error.kind(), "SshConfigMissing");
    }

    #[tokio::test]
    async fn a_config_without_hosts_is_not_a_missing_config() {
        // An empty config is a config: it says "no host by that name".
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/config"), "").unwrap();

        let service = SshConfigService::in_home(home.to_path_buf());
        assert!(!service.known_alias("prod").await.unwrap());
    }

    #[test]
    fn the_blocks_of_one_alias_are_merged() {
        // `ssh` takes the first value it finds for a keyword, but it
        // takes it from *every* block that matches: a second `Host prod`
        // block still contributes the keywords the first one did not
        // set. Keeping only the first block reported a `User` with no
        // `HostName` — `ssh` would have had both.
        let items = parse_ssh_config(
            "Host prod\n  User gopher\nHost prod\n  HostName p.example.com\n",
        );
        let hosts = hosts_of(items);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].user.as_deref(), Some("gopher"));
        assert_eq!(hosts[0].hostname.as_deref(), Some("p.example.com"));
    }

    #[test]
    fn the_first_value_of_a_keyword_wins() {
        // A block that sets `Port` twice keeps the first value — that
        // is what `ssh` does.
        let items = parse_ssh_config("Host prod\n  Port 2222\n  Port 3333\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].port, Some(2222));
    }

    #[test]
    fn a_keyword_spelled_two_ways_is_one_keyword() {
        // `HostName` and `hostname` are the same keyword, so the second
        // one does not overwrite the first — the keywords are
        // case-insensitive, and the value that wins is the first one.
        let items = parse_ssh_config(
            "Host prod\n  HostName p.example.com\n  hostname other.example.com\n",
        );
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].hostname.as_deref(), Some("p.example.com"));
    }

    #[test]
    fn identity_files_accumulate() {
        // `IdentityFile` is the keyword `ssh` accumulates: every value is
        // kept, not just the first one.
        let items = parse_ssh_config(
            "Host prod\n  IdentityFile ~/.ssh/id_ed25519\n  IdentityFile ~/.ssh/id_rsa\n",
        );
        let hosts = hosts_of(items);
        assert_eq!(
            hosts[0].identity_files,
            vec![
                "~/.ssh/id_ed25519".to_string(),
                "~/.ssh/id_rsa".to_string()
            ]
        );
    }

    #[test]
    fn the_options_of_the_fallback_block_apply_to_every_host() {
        // `Host *` sets options for every host — that is what it is
        // for. Dropping them (because the block names no host) hid the
        // `User` and the `IdentityFile` of the very common
        // `Host *` + `User` shape.
        let items = parse_ssh_config(
            "Host *\n  User gopher\n  IdentityFile ~/.ssh/id_ed25519\n\
             Host prod\n  HostName p.example.com\n",
        );
        let hosts = hosts_of(items);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].alias, "prod");
        assert_eq!(hosts[0].user.as_deref(), Some("gopher"));
        assert_eq!(hosts[0].hostname.as_deref(), Some("p.example.com"));
        assert_eq!(
            hosts[0].identity_files,
            vec!["~/.ssh/id_ed25519".to_string()]
        );
    }

    #[test]
    fn the_fallback_block_names_no_host() {
        // `Host *` matches every host — it does not name one, so it does
        // not show up in the list.
        let items = parse_ssh_config("Host *\n  User gopher\n");
        assert!(hosts_of(items).is_empty());
    }

    #[test]
    fn the_earlier_block_wins_the_keyword() {
        // `ssh` keeps the first value it finds for a keyword, so a
        // `Host *` block at the top of the file beats the specific
        // block below it. That is why `Host *` belongs at the end of a
        // config — and the rule is the rule either way round.
        let items = parse_ssh_config("Host *\n  User gopher\nHost prod\n  User root\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].user.as_deref(), Some("gopher"));

        let items = parse_ssh_config("Host prod\n  User root\nHost *\n  User gopher\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].user.as_deref(), Some("root"));
    }

    #[test]
    fn an_alias_named_in_two_cases_is_one_host() {
        // `ssh` matches host names case-insensitively: `Host Prod` and
        // `Host prod` are one host, so the list shows it once — and
        // both blocks still contribute their options to it.
        let items = parse_ssh_config(
            "Host Prod\n  HostName p.example.com\nHost prod\n  User gopher\n",
        );
        let hosts = hosts_of(items);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].hostname.as_deref(), Some("p.example.com"));
        assert_eq!(hosts[0].user.as_deref(), Some("gopher"));
    }

    #[test]
    fn a_negated_pattern_excludes_the_name() {
        // `Host prod !dev` is about `prod` and not about `dev`.
        let items = parse_ssh_config("Host prod !dev\n  User gopher\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].alias, "prod");
        assert_eq!(hosts[0].user.as_deref(), Some("gopher"));
    }

    // --- the `keyword=value` form and the comment rule ---
    //
    // Both were checked against the OpenSSH on this machine (`ssh -G` on
    // OpenSSH 10.2), not read off the source: `ssh` accepts the `=` form,
    // and it starts a comment only at a `#` that begins a token.

    #[test]
    fn an_equals_sign_may_separate_the_keyword_from_its_value() {
        // `ssh` accepts `HostName=example.com` — the keyword and the value
        // do not need whitespace between them. The parser used to drop
        // such a line whole, and the host lost its hostname and its user.
        let items = parse_ssh_config(
            "Host prod\n  HostName=example.com\n  Port=2222\n  User=gopher\n",
        );
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].hostname.as_deref(), Some("example.com"));
        assert_eq!(hosts[0].port, Some(2222));
        assert_eq!(hosts[0].user.as_deref(), Some("gopher"));
    }

    #[test]
    fn the_equals_sign_may_stand_on_its_own() {
        // `HostName = example.com` — the `=` is a separator, and the
        // whitespace around it does not change that.
        let items = parse_ssh_config("Host prod\n  HostName = example.com\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].hostname.as_deref(), Some("example.com"));
    }

    #[test]
    fn an_equals_sign_inside_a_value_is_part_of_the_value() {
        // The `=` separates the keyword from the value — it does not split
        // the value. `HostName a=b` is the host `a=b`.
        let items = parse_ssh_config("Host prod\n  HostName a=b\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].hostname.as_deref(), Some("a=b"));
    }

    #[test]
    fn an_equals_sign_may_separate_a_host_line_too() {
        // `Host=prod` names one host, exactly like `Host prod` does.
        let items = parse_ssh_config("Host=prod\n  HostName p.example.com\n");
        assert_eq!(aliases(items), vec!["prod"]);
    }

    #[test]
    fn a_hash_inside_a_value_is_not_a_comment() {
        // `ssh` starts a comment at a `#` that begins a token. A `#` inside
        // a token is an ordinary character — `p.example#bar.com` is the
        // hostname. The parser used to cut the value at the first `#`,
        // wherever it was.
        let items = parse_ssh_config("Host prod\n  HostName p.example#bar.com\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].hostname.as_deref(), Some("p.example#bar.com"));
    }

    #[test]
    fn a_hash_after_whitespace_starts_a_comment() {
        // `Port 22 # the default` — the comment starts at the `#`, and the
        // value is `22`.
        let items = parse_ssh_config("Host prod\n  Port 22 # the default\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].port, Some(22));
    }

    #[test]
    fn a_hash_after_an_equals_sign_starts_a_comment() {
        // The `#` begins the value, so the whole value is the comment:
        // `ssh` reads that as "no value at all", and so does the parser —
        // the keyword stays unset instead of becoming an empty string.
        let items = parse_ssh_config("Host prod\n  HostName= # nothing\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].hostname, None);
    }

    #[test]
    fn a_keyword_without_a_value_carries_nothing() {
        // `ssh` rejects such a line ("no argument after keyword"). The
        // parser drops it — an empty value would be worse than no value.
        let items = parse_ssh_config("Host prod\n  HostName\n  Port 22\n");
        let hosts = hosts_of(items);
        assert_eq!(hosts[0].hostname, None);
        assert_eq!(hosts[0].port, Some(22));
    }
}
