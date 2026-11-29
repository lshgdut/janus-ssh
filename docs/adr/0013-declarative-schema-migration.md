# ADR-0013: Declarative Schema Migration via Versioned Envelope

## Status
Accepted · 2026-10-02 · Revised 2026-11-29

## Context

JSON file persistence needs a schema version mechanism for forward-compatible upgrades. Currently every file is `VersionedEnvelope<T>` with `version: SchemaVersion`.

The legacy Swift engine used `JSONMigrator` with a declarative `(from, to, transform)` chain. For Tauri/Rust, we're starting fresh — no migration history to inherit. But the structure should support migration chains when v2 lands.

## Decision

```rust
pub const CURRENT_SCHEMA_VERSION: i32 = 1;

/// Schema version enum — the migration chain lives here.
///
/// Not serialized directly: `ProfileEnvelope::version` is a plain `i32`
/// on the wire, so that `version` reads as `1` and not `"V1"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SchemaVersion {
    V1 = 1,
}

impl SchemaVersion {
    pub const CURRENT: SchemaVersion = SchemaVersion::V1;

    pub fn from_i32(v: i32) -> Option<Self> {
        match v {
            1 => Some(SchemaVersion::V1),
            _ => None,
        }
    }

    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

pub struct ProfileEnvelope {
    #[serde(default = "default_version")]
    pub version: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    pub profiles: Vec<Profile>,
}
```

When a new version is needed, add the enum case and a `from_i32` arm. The DAO refuses any file whose `version` is not a known `SchemaVersion`:

```rust
let current = SchemaVersion::CURRENT.as_i32();
match SchemaVersion::from_i32(envelope.version) {
    Some(_) => Ok(envelope.profiles),
    None if envelope.version < current => Err(AppError::SchemaVersionTooOld {
        found: envelope.version,
        supported: current,
    }),
    None => Err(AppError::SchemaVersionTooNew {
        found: envelope.version,
        supported: current,
    }),
}
```

## Rationale

**Enum instead of raw `i32`:** The compiler enforces exhaustive matching — adding `V2` requires updating every match arm.

**No `#[serde(flatten)]`:** `flatten` can only flatten maps and structs. The
profiles payload is a `Vec<Profile>`, so flattening it fails at runtime with
"can only flatten structs and maps" — the file could not be written at all.
The payload now lives under an explicit `profiles` key.

**`version` is an integer on the wire:** `SchemaVersion` is a unit-variant
enum, which serde serializes as the string `"V1"`. The envelope carries a
plain `i32` instead, so `version` reads as `1` in the file and matches the
`SchemaVersionTooNew { found: i32 }` error shape.

**`SchemaVersionTooNew` error:** User-friendly error if a newer app version wrote the file; UI can prompt to update.

## Consequences

**Good:**
- Type-safe migration boundary
- Compilable list of all supported versions
- Easy to add a migration chain when v2 lands

**Cost:**
- Extra wrapper struct on every persisted file
- Adding a new version requires `SchemaVersion::from_i32` updates

**Reversal:** Trivial — drop the wrapper struct if pure "version = 1 forever" is acceptable.

- **The envelope is no longer generic.** `VersionedEnvelope<T>` had a single
  user (`profiles.json`); `settings.json` and `managed_pids.json` are stored
  plain. A concrete `ProfileEnvelope` is simpler than a generic that only
  one call site uses.

## Revision History

- **2026-11-29** — `#[serde(flatten)]` removed and `version` changed from the
  `SchemaVersion` enum to `i32` after finding that `profiles.json` could not
  be serialized at all (flatten over a `Vec`) and that the version was
  written as `"V1"` rather than `1`.
