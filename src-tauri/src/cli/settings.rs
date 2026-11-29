//! The `settings` subcommand.
//!
//! Configuration commands: they never start a tunnel. When an engine is
//! running they go through IPC; otherwise they operate on the JSON files
//! through the same `SettingsService` the engine uses (spec §7.1).

use crate::cli::command::SettingsCommand;
use crate::cli::engine_link::EngineLink;
use crate::cli::output::json_line;
use crate::cli::owner::Owner;
use crate::cli::{block_on, CliOutcome};
use crate::error::AppError;
use crate::ipc::method as methods;
use crate::persistence::atomic_json_store::AtomicJsonStore;
use crate::persistence::settings_dao::{JsonSettingsDAO, SettingsDAO};
use crate::services::settings_service::SettingsService;
use crate::settings::{AppSettings, Theme};
use serde_json::Value;
use std::sync::Arc;

/// Run the `settings` subcommand.
///
/// Builds a tokio runtime of its own — see [`crate::cli::run`]: this must
/// not be called from inside another runtime.
pub fn run(cmd: SettingsCommand) -> CliOutcome {
    block_on(async move {
        match cmd {
            SettingsCommand::Show { json } => show(json).await,
            SettingsCommand::Set { assignment } => set(assignment).await,
        }
    })
}

/// The settings a `settings set` assignment may change (spec §6.5).
///
/// The vocabulary lives here, next to the parser, so that the key a user
/// types and the field it writes to cannot drift apart — and so that
/// `settings show` and `settings set` agree on what exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    GeneralLaunchAtLogin,
    GeneralShowMenuBarIcon,
    GeneralQuitOnWindowClose,
    GeneralTheme,
    SshConfigPath,
    SshResolveIncludes,
    TunnelDefaultAutoReconnect,
    TunnelDefaultPortConflictCheck,
    TunnelExitOnForwardFailure,
    BackoffInitialDelayMs,
    BackoffMultiplier,
    BackoffMaxDelayMs,
    BackoffMaxAttempts,
}

impl Field {
    /// Every settable field.
    const ALL: &'static [Field] = &[
        Field::GeneralLaunchAtLogin,
        Field::GeneralShowMenuBarIcon,
        Field::GeneralQuitOnWindowClose,
        Field::GeneralTheme,
        Field::SshConfigPath,
        Field::SshResolveIncludes,
        Field::TunnelDefaultAutoReconnect,
        Field::TunnelDefaultPortConflictCheck,
        Field::TunnelExitOnForwardFailure,
        Field::BackoffInitialDelayMs,
        Field::BackoffMultiplier,
        Field::BackoffMaxDelayMs,
        Field::BackoffMaxAttempts,
    ];

    /// The key that names this field.
    fn key(self) -> &'static str {
        match self {
            Field::GeneralLaunchAtLogin => "general.launch_at_login",
            Field::GeneralShowMenuBarIcon => "general.show_menu_bar_icon",
            Field::GeneralQuitOnWindowClose => "general.quit_on_window_close",
            Field::GeneralTheme => "general.theme",
            Field::SshConfigPath => "ssh.config_path",
            Field::SshResolveIncludes => "ssh.resolve_includes",
            Field::TunnelDefaultAutoReconnect => "tunnel.default_auto_reconnect",
            Field::TunnelDefaultPortConflictCheck => "tunnel.default_port_conflict_check",
            Field::TunnelExitOnForwardFailure => "tunnel.exit_on_forward_failure",
            Field::BackoffInitialDelayMs => "tunnel.backoff_policy.initial_delay_ms",
            Field::BackoffMultiplier => "tunnel.backoff_policy.multiplier",
            Field::BackoffMaxDelayMs => "tunnel.backoff_policy.max_delay_ms",
            Field::BackoffMaxAttempts => "tunnel.backoff_policy.max_attempts",
        }
    }

    /// The field a key names — `None` for an unknown key.
    fn from_key(key: &str) -> Option<Field> {
        Field::ALL.iter().copied().find(|f| f.key() == key)
    }

    /// The keys of every settable field — for an error message.
    fn known_keys() -> String {
        Field::ALL
            .iter()
            .map(|f| f.key())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Read this field's value from its textual form.
    ///
    /// **The field decides how the value is read** — never the spelling of
    /// the value itself.
    fn parse(self, raw: &str) -> Result<Assignment, AppError> {
        let value = raw.trim();
        match self {
            Field::GeneralLaunchAtLogin => Ok(Assignment::GeneralLaunchAtLogin(read_boolean(
                self.key(),
                value,
            )?)),
            Field::GeneralShowMenuBarIcon => Ok(Assignment::GeneralShowMenuBarIcon(read_boolean(
                self.key(),
                value,
            )?)),
            Field::GeneralQuitOnWindowClose => Ok(Assignment::GeneralQuitOnWindowClose(read_boolean(
                self.key(),
                value,
            )?)),
            Field::GeneralTheme => Ok(Assignment::GeneralTheme(read_theme(self.key(), value)?)),
            Field::SshConfigPath => Ok(Assignment::SshConfigPath(value.to_string())),
            Field::SshResolveIncludes => {
                Ok(Assignment::SshResolveIncludes(read_boolean(self.key(), value)?))
            }
            Field::TunnelDefaultAutoReconnect => Ok(Assignment::TunnelDefaultAutoReconnect(
                read_boolean(self.key(), value)?,
            )),
            Field::TunnelDefaultPortConflictCheck => Ok(Assignment::TunnelDefaultPortConflictCheck(
                read_boolean(self.key(), value)?,
            )),
            Field::TunnelExitOnForwardFailure => Ok(Assignment::TunnelExitOnForwardFailure(
                read_boolean(self.key(), value)?,
            )),
            Field::BackoffInitialDelayMs => Ok(Assignment::BackoffInitialDelayMs(read_integer(
                self.key(),
                value,
            )?)),
            Field::BackoffMultiplier => {
                Ok(Assignment::BackoffMultiplier(read_decimal(self.key(), value)?))
            }
            Field::BackoffMaxDelayMs => Ok(Assignment::BackoffMaxDelayMs(read_integer(
                self.key(),
                value,
            )?)),
            Field::BackoffMaxAttempts => Ok(Assignment::BackoffMaxAttempts(read_optional_integer(
                self.key(),
                value,
            )?)),
        }
    }

    /// The field's value, spelled the way `settings set` accepts it.
    fn value(self, settings: &AppSettings) -> String {
        match self {
            Field::GeneralLaunchAtLogin => settings.general.launch_at_login.to_string(),
            Field::GeneralShowMenuBarIcon => settings.general.show_menu_bar_icon.to_string(),
            Field::GeneralQuitOnWindowClose => settings.general.quit_on_window_close.to_string(),
            Field::GeneralTheme => format!("{:?}", settings.general.theme),
            Field::SshConfigPath => settings.ssh.config_path.clone(),
            Field::SshResolveIncludes => settings.ssh.resolve_includes.to_string(),
            Field::TunnelDefaultAutoReconnect => settings.tunnel.default_auto_reconnect.to_string(),
            Field::TunnelDefaultPortConflictCheck => {
                settings.tunnel.default_port_conflict_check.to_string()
            }
            Field::TunnelExitOnForwardFailure => settings.tunnel.exit_on_forward_failure.to_string(),
            Field::BackoffInitialDelayMs => settings.tunnel.backoff_policy.initial_delay_ms.to_string(),
            Field::BackoffMultiplier => format!("{:?}", settings.tunnel.backoff_policy.multiplier),
            Field::BackoffMaxDelayMs => settings.tunnel.backoff_policy.max_delay_ms.to_string(),
            Field::BackoffMaxAttempts => match settings.tunnel.backoff_policy.max_attempts {
                Some(attempts) => attempts.to_string(),
                // `null` is what `settings set` accepts for "no limit".
                None => "null".to_string(),
            },
        }
    }
}

/// A validated `settings set` assignment — the field it writes to and the
/// value, already type-checked.
#[derive(Debug, Clone, PartialEq)]
enum Assignment {
    GeneralLaunchAtLogin(bool),
    GeneralShowMenuBarIcon(bool),
    GeneralQuitOnWindowClose(bool),
    GeneralTheme(Theme),
    SshConfigPath(String),
    SshResolveIncludes(bool),
    TunnelDefaultAutoReconnect(bool),
    TunnelDefaultPortConflictCheck(bool),
    TunnelExitOnForwardFailure(bool),
    BackoffInitialDelayMs(u64),
    BackoffMultiplier(f64),
    BackoffMaxDelayMs(u64),
    BackoffMaxAttempts(Option<u32>),
}

impl Assignment {
    /// Write the value into the settings.
    fn apply(&self, settings: &mut AppSettings) {
        match self {
            Assignment::GeneralLaunchAtLogin(v) => settings.general.launch_at_login = *v,
            Assignment::GeneralShowMenuBarIcon(v) => settings.general.show_menu_bar_icon = *v,
            Assignment::GeneralQuitOnWindowClose(v) => settings.general.quit_on_window_close = *v,
            Assignment::GeneralTheme(v) => settings.general.theme = *v,
            Assignment::SshConfigPath(v) => settings.ssh.config_path = v.clone(),
            Assignment::SshResolveIncludes(v) => settings.ssh.resolve_includes = *v,
            Assignment::TunnelDefaultAutoReconnect(v) => {
                settings.tunnel.default_auto_reconnect = *v
            }
            Assignment::TunnelDefaultPortConflictCheck(v) => {
                settings.tunnel.default_port_conflict_check = *v
            }
            Assignment::TunnelExitOnForwardFailure(v) => {
                settings.tunnel.exit_on_forward_failure = *v
            }
            Assignment::BackoffInitialDelayMs(v) => {
                settings.tunnel.backoff_policy.initial_delay_ms = *v
            }
            Assignment::BackoffMultiplier(v) => settings.tunnel.backoff_policy.multiplier = *v,
            Assignment::BackoffMaxDelayMs(v) => settings.tunnel.backoff_policy.max_delay_ms = *v,
            Assignment::BackoffMaxAttempts(v) => settings.tunnel.backoff_policy.max_attempts = *v,
        }
    }
}

/// Apply one `dotted.key=value` assignment.
///
/// Keys mirror the `AppSettings` structure. Values are parsed per field
/// type; `general.theme` takes the Rust serde spelling (`System` / `Light` /
/// `Dark`), not the lowercase form.
///
/// An unknown key or a value of the wrong type is a **usage error** — never
/// silently ignored (spec §6.5).
pub fn apply_setting(settings: &mut AppSettings, key: &str, raw: &str) -> Result<(), AppError> {
    let field = Field::from_key(key).ok_or_else(|| unknown_key(key))?;
    field.parse(raw)?.apply(settings);
    Ok(())
}

/// The error for a key that is not in the vocabulary.
fn unknown_key(key: &str) -> AppError {
    crate::cli::usage(format!(
        "unknown settings key: {key} (known keys: {})",
        Field::known_keys()
    ))
}

/// Read a boolean field's value.
///
/// **The one place** that knows how a boolean is spelled — the same
/// vocabulary `profile --set` uses (spec §6.3).
fn read_boolean(key: &str, raw: &str) -> Result<bool, AppError> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(crate::cli::usage(format!(
            "{key} expects a boolean value (true/false/1/0/yes/no), got {raw:?}"
        ))),
    }
}

/// Read an integer field's value.
fn read_integer(key: &str, raw: &str) -> Result<u64, AppError> {
    raw.parse::<u64>().map_err(|_| {
        crate::cli::usage(format!("{key} expects an integer, got {raw:?}"))
    })
}

/// Read a floating-point field's value.
///
/// `NaN` and the infinities are rejected: JSON cannot spell them, so they
/// would be written to disk as `null` — a silently different setting.
fn read_decimal(key: &str, raw: &str) -> Result<f64, AppError> {
    let value = raw.parse::<f64>().map_err(|_| {
        crate::cli::usage(format!("{key} expects a number, got {raw:?}"))
    })?;
    if !value.is_finite() {
        return Err(crate::cli::usage(format!(
            "{key} expects a finite number, got {raw:?}"
        )));
    }
    Ok(value)
}

/// Read an optional integer field's value — `null` means "no limit".
fn read_optional_integer(key: &str, raw: &str) -> Result<Option<u32>, AppError> {
    if raw == "null" {
        return Ok(None);
    }
    raw.parse::<u32>().map(Some).map_err(|_| {
        crate::cli::usage(format!("{key} expects an integer or null, got {raw:?}"))
    })
}

/// Read the theme — the Rust serde spelling, not the lowercase form.
fn read_theme(key: &str, raw: &str) -> Result<Theme, AppError> {
    match raw {
        "System" => Ok(Theme::System),
        "Light" => Ok(Theme::Light),
        "Dark" => Ok(Theme::Dark),
        _ => Err(crate::cli::usage(format!(
            "{key} expects one of System, Light or Dark, got {raw:?}"
        ))),
    }
}

/// `settings show` — the current settings.
async fn show(json: bool) -> CliOutcome {
    let settings = match read_settings().await {
        Ok(s) => s,
        Err(e) => return CliOutcome::error(&e),
    };
    if json {
        CliOutcome::ok(json_line(
            &serde_json::to_value(&settings).unwrap_or(Value::Null),
        ))
    } else {
        CliOutcome::ok(render_settings(&settings))
    }
}

/// `settings set <dotted.key>=<value> …` — change a setting.
async fn set(assignments: Vec<String>) -> CliOutcome {
    if assignments.is_empty() {
        return CliOutcome::usage("no settings given");
    }

    // Every assignment is parsed and type-checked before the engine is
    // asked to change anything — a typo must not reach the engine.
    let mut parsed: Vec<Assignment> = Vec::with_capacity(assignments.len());
    for assignment in &assignments {
        let (key, value) = match assignment.split_once('=') {
            Some((key, value)) => (key.trim(), value.trim()),
            None => {
                return CliOutcome::usage(format!(
                    "invalid assignment: {assignment} (expected KEY=VALUE)"
                ))
            }
        };
        let field = match Field::from_key(key) {
            Some(field) => field,
            None => return CliOutcome::usage_error(&unknown_key(key)),
        };
        match field.parse(value) {
            Ok(a) => parsed.push(a),
            Err(e) => return CliOutcome::usage_error(&e),
        }
    }

    // The engine is the only writer while it runs (spec §7.1).
    let mut owner = match Owner::acquire().await {
        Ok(owner) => owner,
        Err(e) => return CliOutcome::error(&e),
    };

    let current = match read_settings_from(&mut owner).await {
        Ok(s) => s,
        Err(e) => return CliOutcome::error(&e),
    };

    // The assignments are applied to a copy: the original stays the
    // baseline the offline path diffs against, so a no-op never hits the
    // disk (spec §6.5).
    let mut next = current.clone();
    for assignment in &parsed {
        assignment.apply(&mut next);
    }

    // A no-op says so. The offline path's diff-then-write guard returns
    // `Ok(())` without touching the disk, so without this a script
    // could not tell "written" from "nothing changed" — both said
    // "settings updated".
    if next == current {
        return CliOutcome::ok(reply("settings unchanged\n", &parsed));
    }

    match write_settings(&mut owner, current, next).await {
        Ok(()) => CliOutcome::ok(reply("settings updated\n", &parsed)),
        Err(e) => CliOutcome::error(&e),
    }
}

/// The answer to a `settings set` — the status line plus any note.
///
/// `ssh.config_path` is stored but nothing reads it yet: the SSH config
/// is still read from `~/.ssh/config` (see `SshConfigService::new`).
/// The CLI says so instead of letting the user believe the path took
/// effect. Adopting the path needs `SshConfigService::at(path)` and `~`
/// expansion — a separate task.
///
/// `ssh.resolve_includes` is stored but nothing reads it either: the
/// `Include` directives are always followed, the way `ssh` follows them.
/// A stored `false` that changes nothing is a setting that lies, so it
/// gets the same note.
fn reply(status: &str, assignments: &[Assignment]) -> String {
    let mut out = status.to_string();
    if assignments
        .iter()
        .any(|assignment| matches!(assignment, Assignment::SshConfigPath(_)))
    {
        out.push_str(
            "note: ssh.config_path is saved, but nothing reads it yet — the SSH config is still read from ~/.ssh/config\n",
        );
    }
    if assignments
        .iter()
        .any(|assignment| matches!(assignment, Assignment::SshResolveIncludes(_)))
    {
        out.push_str(
            "note: ssh.resolve_includes is saved, but nothing reads it yet — Include directives are always followed\n",
        );
    }
    out
}

/// Render the settings as `key = value` lines.
///
/// The keys are the ones `settings set` accepts, in the same order — so
/// what is printed can be pasted back.
fn render_settings(settings: &AppSettings) -> String {
    let mut out = String::new();
    for field in Field::ALL {
        out.push_str(&format!("{} = {}\n", field.key(), field.value(settings)));
    }
    out
}

/// The current settings — from the engine when one is running, from the
/// files otherwise.
///
/// A read never takes the engine lock: it only probes for an engine and
/// falls back to the files. Taking the lock would make a read block a
/// starting engine for no reason.
async fn read_settings() -> Result<AppSettings, AppError> {
    match EngineLink::open_existing().await? {
        Some(mut link) => settings_from_engine(&mut link).await,
        None => settings_from_disk().await,
    }
}

/// The current settings, from whoever owns them.
async fn read_settings_from(owner: &mut Owner) -> Result<AppSettings, AppError> {
    match owner.engine() {
        Some(link) => settings_from_engine(link).await,
        None => settings_from_disk().await,
    }
}

/// Read the settings from the engine.
async fn settings_from_engine(link: &mut EngineLink) -> Result<AppSettings, AppError> {
    let value = link.call(methods::GET_SETTINGS, serde_json::json!({})).await?;
    serde_json::from_value(value).map_err(|e| AppError::Decode {
        path: "<ipc>".into(),
        reason: e.to_string(),
    })
}

/// Read the settings from the files.
async fn settings_from_disk() -> Result<AppSettings, AppError> {
    settings_dao().await?.load().await
}

/// Write the settings back — through the engine when it owns them.
async fn write_settings(
    owner: &mut Owner,
    current: AppSettings,
    next: AppSettings,
) -> Result<(), AppError> {
    match owner.engine() {
        Some(link) => {
            link.call(
                methods::UPDATE_SETTINGS,
                serde_json::json!({ "settings": next }),
            )
            .await?;
            Ok(())
        }
        None => {
            // The offline path reuses the engine's own service — same
            // diff-then-write guard, so a no-op never reaches the disk.
            let mut service = SettingsService::new(settings_dao().await?, current);
            service.update(|s| *s = next).await
        }
    }
}

/// The settings DAO over the application's data directory.
async fn settings_dao() -> Result<Arc<dyn SettingsDAO>, AppError> {
    let dir = crate::app_paths::app_data_dir();
    let store = AtomicJsonStore::new(&dir).await?;
    Ok(Arc::new(JsonSettingsDAO::new(store)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_field_vocabulary_is_pinned() {
        // `Field::ALL` is a list next to the enum, so the two can drift
        // apart without the compiler noticing: a new variant that is not
        // added to `ALL` would be neither settable nor shown, and
        // `from_key` would call it unknown. The count is pinned so that
        // adding a field means adding it to the list.
        assert_eq!(Field::ALL.len(), 13);
    }

    #[test]
    fn every_field_is_reachable_by_its_key() {
        // The round trip: the key a field prints must find the field
        // again. A duplicate key would break it.
        for field in Field::ALL {
            assert_eq!(
                Field::from_key(field.key()),
                Some(*field),
                "the key {:?} does not find its own field",
                field.key()
            );
        }
    }

    #[test]
    fn a_config_path_is_announced_as_not_adopted_yet() {
        // The note says the truth: the path is stored, nothing reads it.
        let with_path = reply(
            "settings updated\n",
            &[Assignment::SshConfigPath("/tmp/x".to_string())],
        );
        assert!(with_path.contains("ssh.config_path"), "reply: {with_path}");
        assert!(
            with_path.contains("nothing reads it yet"),
            "reply: {with_path}"
        );

        // Other assignments say nothing about it.
        let without_path = reply("settings updated\n", &[Assignment::GeneralTheme(Theme::Dark)]);
        assert_eq!(without_path, "settings updated\n");
    }

    #[test]
    fn a_resolve_includes_is_announced_as_not_adopted_yet() {
        // `Include` directives are always followed — a stored `false`
        // that changes nothing is a setting that lies, so the CLI says
        // so instead of letting the user believe it took effect.
        let with_flag = reply(
            "settings updated\n",
            &[Assignment::SshResolveIncludes(false)],
        );
        assert!(
            with_flag.contains("ssh.resolve_includes"),
            "reply: {with_flag}"
        );
        assert!(
            with_flag.contains("nothing reads it yet"),
            "reply: {with_flag}"
        );

        // Other assignments say nothing about it.
        let without_flag = reply("settings updated\n", &[Assignment::GeneralTheme(Theme::Dark)]);
        assert_eq!(without_flag, "settings updated\n");
    }
}
