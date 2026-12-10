use crate::domain::{Profile, Project};
use crate::error::AppError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Schema version enum — the migration chain lives here.
///
/// `CURRENT` is the single source of truth for the version this build
/// writes. **Bump it here** (and add a `from_i32` arm plus a
/// [`migrate_profiles`] arm) when the envelope shape changes.
///
/// Not serialized directly: `ProfileEnvelope::version` is a plain `i32`
/// on the wire, so that `version` reads as `1` and not `"V1"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SchemaVersion {
    V1 = 1,
    /// `Profile` gained `project_id`.
    V2 = 2,
}

impl SchemaVersion {
    pub const CURRENT: SchemaVersion = SchemaVersion::V2;

    pub const fn as_i32(self) -> i32 {
        self as i32
    }

    /// Known versions — the migration chain walks these.
    pub fn from_i32(v: i32) -> Option<Self> {
        match v {
            1 => Some(SchemaVersion::V1),
            2 => Some(SchemaVersion::V2),
            _ => None,
        }
    }
}

/// The version a file declares, checked against what this build supports.
///
/// `Ok(v)` — a version this build knows and can read (`v` may be **older**
/// than `supported`; the caller runs it through [`migrate_profiles`]).
/// `Err` — a version this build cannot read: unknown, or newer than
/// `supported` (written by a newer app).
pub fn resolve(found: i32, supported: i32) -> Result<SchemaVersion, AppError> {
    match SchemaVersion::from_i32(found) {
        Some(v) if v.as_i32() <= supported => Ok(v),
        Some(_) => Err(AppError::SchemaVersionTooNew { found, supported }),
        None if found > supported => Err(AppError::SchemaVersionTooNew { found, supported }),
        None => Err(AppError::SchemaVersionTooOld { found, supported }),
    }
}

/// The migration chain — bring `profiles` from `from` up to
/// [`SchemaVersion::CURRENT`].
///
/// Every version between `from` and `CURRENT` gets an arm, so adding a
/// version means adding one here too.
pub fn migrate_profiles(from: SchemaVersion, profiles: Vec<Profile>) -> Vec<Profile> {
    match from {
        // V1 → V2: `project_id` did not exist. `#[serde(default)]` already
        // filled it with `None`; setting it again makes the step explicit.
        SchemaVersion::V1 => profiles
            .into_iter()
            .map(|mut p| {
                p.project_id = None;
                p
            })
            .collect(),
        SchemaVersion::V2 => profiles,
    }
}

/// Envelope for `profiles.json`.
///
/// JSON shape:
/// ```json
/// { "version": 2, "updated_at": "2026-11-29T10:00:00Z", "profiles": [ … ] }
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

/// The version `projects.json` carries.
///
/// Its own constant, not [`SchemaVersion::CURRENT`]: `projects.json` is a
/// new file with no history, and tying it to the profiles version would
/// make every profiles bump look like a projects change.
pub const PROJECT_SCHEMA_VERSION: i32 = 1;

/// Envelope for `projects.json` — the same shape as [`ProfileEnvelope`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectEnvelope {
    #[serde(default = "default_project_version")]
    pub version: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    pub projects: Vec<Project>,
}

impl ProjectEnvelope {
    pub fn new(projects: Vec<Project>) -> Self {
        Self {
            version: PROJECT_SCHEMA_VERSION,
            updated_at: Some(Utc::now()),
            projects,
        }
    }
}

fn default_project_version() -> i32 {
    PROJECT_SCHEMA_VERSION
}
