//! Parsing for port-forward specs and `--set` assignments.
//!
//! Both parsers report failures as [`AppError::Validation`] — the backend's
//! one error type — because a malformed spec is the *user's* mistake: the
//! CLI turns that into exit code 2, not 1.

use crate::domain::PortForward;
use crate::error::AppError;

/// A value assigned to a profile field.
#[derive(Debug, Clone, PartialEq)]
pub enum SetValue {
    Str(String),
    Bool(bool),
}

/// The scalar fields `--set` may change (spec §6.3).
///
/// The vocabulary lives here, next to the parser, so that the key a user
/// types and the field it writes to cannot drift apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    SshHostAlias,
    BehaviorEnabled,
    BehaviorAutoReconnect,
    BehaviorAutoStart,
    /// The project a profile belongs to — a name or a UUID.
    ///
    /// A **string** field, not a boolean: the value is resolved against the
    /// project list by the caller, which is the only place that knows it.
    Project,
}

impl Field {
    /// Every settable field.
    pub const ALL: &'static [Field] = &[
        Field::Name,
        Field::SshHostAlias,
        Field::BehaviorEnabled,
        Field::BehaviorAutoReconnect,
        Field::BehaviorAutoStart,
        Field::Project,
    ];

    /// The key that names this field.
    pub fn key(self) -> &'static str {
        match self {
            Field::Name => "name",
            Field::SshHostAlias => "ssh_host_alias",
            Field::BehaviorEnabled => "behavior.enabled",
            Field::BehaviorAutoReconnect => "behavior.auto_reconnect",
            Field::BehaviorAutoStart => "behavior.auto_start",
            Field::Project => "project",
        }
    }

    /// The field a key names — `None` for an unknown key.
    pub fn from_key(key: &str) -> Option<Field> {
        Field::ALL.iter().copied().find(|f| f.key() == key)
    }

    /// Does this field take a boolean?
    pub fn is_boolean(self) -> bool {
        matches!(
            self,
            Field::BehaviorEnabled | Field::BehaviorAutoReconnect | Field::BehaviorAutoStart
        )
    }

    /// The keys of every settable field — for an error message.
    pub fn known_keys() -> String {
        Field::ALL
            .iter()
            .map(|f| f.key())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// A validated `--set` assignment: the field it writes to and the value,
/// already type-checked.
#[derive(Debug, Clone, PartialEq)]
pub enum Assignment {
    Name(String),
    SshHostAlias(String),
    BehaviorEnabled(bool),
    BehaviorAutoReconnect(bool),
    BehaviorAutoStart(bool),
    /// The project a profile belongs to — the raw name or UUID, resolved
    /// against the project list by the caller.
    Project(String),
}

/// Parse a forward spec.
///
/// Accepted shapes:
/// - `local_port:remote_port`
/// - `local_port:remote_host:remote_port`
/// - `local_host:local_port:remote_host:remote_port`
///
/// `local_host` and `remote_host` default to `127.0.0.1`.
pub fn parse_forward_spec(spec: &str) -> Result<PortForward, AppError> {
    let parts: Vec<&str> = spec.split(':').collect();

    let (local_host, local_port, remote_host, remote_port) = match parts.len() {
        2 => {
            let port = parse_port(parts[0])?;
            let remote_port = parse_port(parts[1])?;
            ("127.0.0.1", port, "127.0.0.1", remote_port)
        }
        3 => {
            let port = parse_port(parts[0])?;
            let remote_port = parse_port(parts[2])?;
            ("127.0.0.1", port, parts[1], remote_port)
        }
        4 => {
            let port = parse_port(parts[1])?;
            let remote_port = parse_port(parts[3])?;
            (parts[0], port, parts[2], remote_port)
        }
        _ => {
            return Err(crate::cli::usage(format!(
                "invalid forward spec: {spec} (expected local_port:remote_port, \
                 local_port:remote_host:remote_port or \
                 local_host:local_port:remote_host:remote_port)"
            )))
        }
    };

    if local_host.trim().is_empty() || remote_host.trim().is_empty() {
        return Err(crate::cli::usage(format!(
            "invalid forward spec: {spec} (the host must not be empty)"
        )));
    }

    Ok(PortForward {
        id: uuid::Uuid::new_v4(),
        local_host: local_host.to_string(),
        local_port,
        remote_host: remote_host.to_string(),
        remote_port,
        label: None,
    })
}

fn parse_port(raw: &str) -> Result<u16, AppError> {
    raw.parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| crate::cli::usage(format!("invalid port: {raw}")))
}

/// Parse a `key=value` assignment into a key and a value.
///
/// The **field** decides how the value is read — never the spelling of the
/// value itself. A string field may legitimately hold "yes" or "1", so
/// `name=yes` is the name `yes`, not a boolean. A boolean field takes
/// `true/false/1/0/yes/no` and rejects anything else (see
/// [`read_boolean`]).
pub fn parse_set_assignment(raw: &str) -> Result<(String, SetValue), AppError> {
    let (key, value) = split_assignment(raw)?;
    let parsed = match Field::from_key(&key) {
        Some(field) if field.is_boolean() => SetValue::Bool(read_boolean(field, &value)?),
        _ => SetValue::Str(value),
    };
    Ok((key, parsed))
}

/// Parse and validate one `--set` assignment.
///
/// An unknown key or a value of the wrong type is a usage error — never
/// silently ignored (spec §6.3).
pub fn parse_assignment(raw: &str) -> Result<Assignment, AppError> {
    let (key, value) = split_assignment(raw)?;
    let field = Field::from_key(&key).ok_or_else(|| {
        crate::cli::usage(format!(
            "unknown key: {key} (known keys: {})",
            Field::known_keys()
        ))
    })?;
    match field {
        Field::Name => Ok(Assignment::Name(value)),
        Field::SshHostAlias => Ok(Assignment::SshHostAlias(value)),
        Field::BehaviorEnabled => Ok(Assignment::BehaviorEnabled(read_boolean(field, &value)?)),
        Field::BehaviorAutoReconnect => {
            Ok(Assignment::BehaviorAutoReconnect(read_boolean(field, &value)?))
        }
        Field::BehaviorAutoStart => Ok(Assignment::BehaviorAutoStart(read_boolean(field, &value)?)),
        Field::Project => Ok(Assignment::Project(value)),
    }
}

/// Split a raw assignment into its key and its value.
///
/// The value comes back as it was written (only the surrounding whitespace
/// is trimmed): whether it is a boolean or a string is the *field's*
/// business, not the spelling's.
fn split_assignment(raw: &str) -> Result<(String, String), AppError> {
    let (key, value) = raw
        .split_once('=')
        .ok_or_else(|| crate::cli::usage(format!("invalid assignment: {raw} (expected KEY=VALUE)")))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(crate::cli::usage(format!(
            "invalid assignment: {raw} (empty key)"
        )));
    }
    Ok((key.to_string(), value.trim().to_string()))
}

/// Read a boolean field's value.
///
/// **The one place** that knows how a boolean is spelled and how a value
/// that does not fit its field is reported. A boolean field with a
/// non-boolean value is a typo — reject it instead of storing "maybe" as a
/// flag.
fn read_boolean(field: Field, value: &str) -> Result<bool, AppError> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(crate::cli::usage(format!(
            "{} expects a boolean value (true/false/1/0/yes/no), got {value:?}",
            field.key()
        ))),
    }
}
