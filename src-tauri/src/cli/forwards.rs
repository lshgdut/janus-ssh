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
}

impl Field {
    /// Every settable field.
    pub const ALL: &'static [Field] = &[
        Field::Name,
        Field::SshHostAlias,
        Field::BehaviorEnabled,
        Field::BehaviorAutoReconnect,
        Field::BehaviorAutoStart,
    ];

    /// The key that names this field.
    pub fn key(self) -> &'static str {
        match self {
            Field::Name => "name",
            Field::SshHostAlias => "ssh_host_alias",
            Field::BehaviorEnabled => "behavior.enabled",
            Field::BehaviorAutoReconnect => "behavior.auto_reconnect",
            Field::BehaviorAutoStart => "behavior.auto_start",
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
/// Booleans accept `true/false/1/0/yes/no`; everything else is a string.
/// A boolean field with a non-boolean value is rejected — see
/// [`Field::is_boolean`].
pub fn parse_set_assignment(raw: &str) -> Result<(String, SetValue), AppError> {
    let (key, value) = raw
        .split_once('=')
        .ok_or_else(|| crate::cli::usage(format!("invalid assignment: {raw} (expected KEY=VALUE)")))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(crate::cli::usage(format!(
            "invalid assignment: {raw} (empty key)"
        )));
    }
    let value = value.trim();

    let parsed = match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => SetValue::Bool(true),
        "false" | "0" | "no" => SetValue::Bool(false),
        _ => {
            // A boolean field with a non-boolean value is a typo — reject it
            // instead of storing "maybe" as a flag.
            if Field::from_key(key).is_some_and(|f| f.is_boolean()) {
                return Err(crate::cli::usage(format!(
                    "{key} expects a boolean value (true/false/1/0/yes/no), got {value:?}"
                )));
            }
            SetValue::Str(value.to_string())
        }
    };
    Ok((key.to_string(), parsed))
}

/// Parse and validate one `--set` assignment.
///
/// An unknown key or a value of the wrong type is a usage error — never
/// silently ignored (spec §6.3).
pub fn parse_assignment(raw: &str) -> Result<Assignment, AppError> {
    let (key, value) = parse_set_assignment(raw)?;
    let field = Field::from_key(&key).ok_or_else(|| {
        crate::cli::usage(format!(
            "unknown key: {key} (known keys: {})",
            Field::known_keys()
        ))
    })?;
    match (field, value) {
        (Field::Name, SetValue::Str(v)) => Ok(Assignment::Name(v)),
        (Field::SshHostAlias, SetValue::Str(v)) => Ok(Assignment::SshHostAlias(v)),
        (Field::BehaviorEnabled, SetValue::Bool(v)) => Ok(Assignment::BehaviorEnabled(v)),
        (Field::BehaviorAutoReconnect, SetValue::Bool(v)) => {
            Ok(Assignment::BehaviorAutoReconnect(v))
        }
        (Field::BehaviorAutoStart, SetValue::Bool(v)) => Ok(Assignment::BehaviorAutoStart(v)),
        (f, SetValue::Str(_)) => Err(crate::cli::usage(format!(
            "{} expects a boolean value",
            f.key()
        ))),
        (f, SetValue::Bool(_)) => Err(crate::cli::usage(format!(
            "{} expects a string value",
            f.key()
        ))),
    }
}
