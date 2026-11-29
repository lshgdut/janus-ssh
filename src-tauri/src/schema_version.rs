use crate::domain::Profile;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Schema version enum — the migration chain lives here.
///
/// `CURRENT` is the single source of truth for the version this build
/// writes. **Bump it here** (and add a `from_i32` arm) when the envelope
/// shape changes.
///
/// Not serialized directly: `ProfileEnvelope::version` is a plain `i32`
/// on the wire, so that `version` reads as `1` and not `"V1"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SchemaVersion {
    V1 = 1,
}

impl SchemaVersion {
    pub const CURRENT: SchemaVersion = SchemaVersion::V1;

    pub const fn as_i32(self) -> i32 {
        self as i32
    }

    /// Known versions — the migration chain walks these.
    pub fn from_i32(v: i32) -> Option<Self> {
        match v {
            1 => Some(SchemaVersion::V1),
            _ => None,
        }
    }
}

/// Envelope for `profiles.json`.
///
/// JSON shape:
/// ```json
/// { "version": 1, "updated_at": "2026-11-29T10:00:00Z", "profiles": [ … ] }
/// ```
///
/// The payload lives under the named `profiles` key. It is **not** flattened
/// into the top level: `#[serde(flatten)]` can only flatten maps and structs,
/// so flattening a `Vec<Profile>` fails at runtime with
/// "can only flatten structs and maps".
///
/// `version` defaults to `SchemaVersion::CURRENT` so a hand-written file
/// without it still loads. `updated_at` is optional for the same reason.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileEnvelope {
    #[serde(default = "default_version")]
    pub version: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    pub profiles: Vec<Profile>,
}

impl ProfileEnvelope {
    pub fn new(profiles: Vec<Profile>) -> Self {
        Self {
            version: SchemaVersion::CURRENT.as_i32(),
            updated_at: Some(Utc::now()),
            profiles,
        }
    }
}

fn default_version() -> i32 {
    SchemaVersion::CURRENT.as_i32()
}
