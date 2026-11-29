# ADR-0013: Declarative Schema Migration via Versioned Envelope

## Status
Accepted · 2026-10-02 · Revised 2026-11-30

## Context

JSON file persistence needs a schema version mechanism for forward-compatible upgrades. Only `profiles.json` carries a versioned envelope — `ProfileEnvelope { version, updated_at, profiles }`. `settings.json` and `managed_pids.json` are stored plain: their shapes are flat and their on-disk format is frozen by the legacy Swift app.

The legacy Swift engine used `JSONMigrator` with a declarative `(from, to, transform)` chain. For Tauri/Rust, we're starting fresh — no migration history to inherit. But the structure should support migration chains when v2 lands.

## Decision

There is exactly **one source of truth** for the version number: the `SchemaVersion` enum. `SchemaVersion::CURRENT` is both what this build writes and what the DAO checks against, so the DAO can always read back a file it just wrote.

```rust
/// Schema version enum — the migration chain lives here.
///
/// `CURRENT` is the single source of truth for the version this build
/// writes. **Bump it here** (and add a `from_i32` arm) when the envelope
/// shape changes.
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
```

When a new version is needed, add the enum case and a `from_i32` arm — there is no separate integer constant to keep in sync. The DAO refuses any file whose `version` is not a known `SchemaVersion`:

```rust
let current = SchemaVersion::CURRENT.as_i32();
match SchemaVersion::from_i32(envelope.version) {
    // A known version, and the one we expect.
    Some(v) if v == SchemaVersion::CURRENT => Ok(envelope.profiles),
    // A known but older version — the migration chain would run here.
    // No migration exists yet, so refuse rather than misread the file.
    Some(_) => Err(AppError::SchemaVersionTooOld {
        found: envelope.version,
        supported: current,
    }),
    // Unknown version above CURRENT → written by a newer app.
    None if envelope.version > current => Err(AppError::SchemaVersionTooNew {
        found: envelope.version,
        supported: current,
    }),
    // Unknown version below CURRENT → we cannot know what it means.
    None => Err(AppError::SchemaVersionTooOld {
        found: envelope.version,
        supported: current,
    }),
}
```

## Rationale

**Enum instead of raw `i32`:** The enum is the **typed vocabulary** of versions — `SchemaVersion::CURRENT` is the single source of truth, and the code reads as "v1" rather than "1". Note that the compiler does *not* enforce exhaustiveness here: `from_i32` matches on a bare `i32` with a `_ => None` catch-all, so adding `V2` compiles with no match-arm changes. The requirement to add a `from_i32` arm is a **convention**, not a compiler guarantee. Only the wire format is a plain integer (see below).

**`version` is an integer on the wire:** `SchemaVersion` is a unit-variant enum, which serde serializes as the string `"V1"`. The envelope carries a plain `i32` instead, so `version` reads as `1` in the file and matches the `SchemaVersionTooNew { found: i32 }` error shape. Typed at the source, integer on disk — the two are not in conflict.

**One source of truth:** `SchemaVersion::CURRENT` is what `ProfileEnvelope::new` writes, what `default_version` falls back to, and what the DAO compares against. An earlier draft kept a separate `CURRENT_SCHEMA_VERSION: i32` constant next to the enum; the two drifted, and the DAO ended up refusing files it had written itself. One constant removes that class of bug.

**No `#[serde(flatten)]`:** `flatten` can only flatten maps and structs. The
profiles payload is a `Vec<Profile>`, so flattening it fails at runtime with
"can only flatten structs and maps" — the file could not be written at all.
The payload now lives under an explicit `profiles` key.

**`SchemaVersionTooNew` error:** User-friendly error if a newer app version wrote the file; UI can prompt to update.

## Consequences

**Good:**
- Type-safe migration boundary
- Compilable list of all supported versions
- Easy to add a migration chain when v2 lands
- Exactly one *constant* to bump when the envelope shape changes — though
  bumping it is three edits: a new variant, a `from_i32` arm, and repointing
  `SchemaVersion::CURRENT`
- The envelope is no longer generic. `VersionedEnvelope<T>` had a single user (`profiles.json`); `settings.json` and `managed_pids.json` are stored plain. A concrete `ProfileEnvelope` is simpler than a generic that only one call site uses.

**Cost:**
- Only `profiles.json` pays for the wrapper — `settings.json` and `managed_pids.json` are plain, so the versioning mechanism is not uniform across the three files
- Adding a new version requires `SchemaVersion::from_i32` updates

**Reversal:** Trivial — drop the wrapper struct if pure "version = 1 forever" is acceptable.

## Revision History

- **2026-11-29** — `#[serde(flatten)]` removed and `version` changed from the
  `SchemaVersion` enum to `i32` after finding that `profiles.json` could not
  be serialized at all (flatten over a `Vec`) and that the version was
  written as `"V1"` rather than `1`.
- **2026-11-30** — Removed the parallel `CURRENT_SCHEMA_VERSION` constant; the
  `SchemaVersion` enum is now the single source of truth for the version
  written and checked. The DAO's version dispatch was made explicit about
  the known-but-older case so the migration chain has a documented hook.
- **2026-11-30** — Corrected this document's `Context`, `Decision` and
  `Consequences` sections, which still described a generic `VersionedEnvelope<T>`
  wrapper on every persisted file.
