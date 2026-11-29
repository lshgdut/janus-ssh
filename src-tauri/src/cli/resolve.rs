//! Resolve a CLI target (profile name or UUID) to a profile id.

use crate::domain::Profile;
use uuid::Uuid;

/// Resolve `target` against `profiles`.
///
/// Accepts a UUID or an exact profile name. Returns a human-readable error
/// message when the target does not exist.
pub fn resolve_target(profiles: &[Profile], target: &str) -> Result<Uuid, String> {
    if let Ok(id) = Uuid::parse_str(target) {
        if profiles.iter().any(|p| p.id == id) {
            return Ok(id);
        }
        return Err(format!("profile not found: {target}"));
    }

    let matches: Vec<&Profile> = profiles.iter().filter(|p| p.name == target).collect();
    match matches.len() {
        0 => Err(format!("profile not found: {target}")),
        1 => Ok(matches[0].id),
        _ => {
            let names: Vec<&str> = matches.iter().map(|p| p.name.as_str()).collect();
            Err(format!(
                "profile name is ambiguous: {target} (matches: {})",
                names.join(", ")
            ))
        }
    }
}
