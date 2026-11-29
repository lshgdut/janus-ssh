//! Resolve a CLI target (profile name or UUID) to a profile id.

use crate::domain::Profile;
use crate::error::AppError;
use uuid::Uuid;

/// Resolve `target` against `profiles`.
///
/// Accepts a UUID or an exact profile name.
///
/// The error type is [`AppError`] — the backend's single error type — so the
/// caller can branch on the *variant* and pick an exit code: "not found" is a
/// runtime error (exit 1), "ambiguous" is a usage error (exit 2). Nothing
/// downstream has to sniff the message text.
pub fn resolve_target(profiles: &[Profile], target: &str) -> Result<Uuid, AppError> {
    if let Ok(id) = Uuid::parse_str(target) {
        if profiles.iter().any(|p| p.id == id) {
            return Ok(id);
        }
        return Err(AppError::ProfileNotFound {
            id: target.to_string(),
        });
    }

    let matches: Vec<&Profile> = profiles.iter().filter(|p| p.name == target).collect();
    match matches.len() {
        0 => Err(AppError::ProfileNotFound {
            id: target.to_string(),
        }),
        1 => Ok(matches[0].id),
        _ => {
            let names: Vec<&str> = matches.iter().map(|p| p.name.as_str()).collect();
            Err(AppError::AmbiguousProfileName {
                name: target.to_string(),
                candidates: names.join(", "),
            })
        }
    }
}
