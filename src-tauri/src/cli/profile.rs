//! The `profile` subcommand.
//!
//! Configuration commands: they never start a tunnel. When an engine is
//! running they go through IPC; otherwise they operate on the JSON files
//! through the same `ProfileService` the engine uses (spec §7.1).

use crate::cli::command::ProfileCommand;
use crate::cli::engine_link::EngineLink;
use crate::cli::forwards::{parse_assignment, parse_forward_spec, Assignment};
use crate::cli::output::{json_line, render_table};
use crate::cli::owner::Owner;
use crate::cli::resolve::{find_profile, resolve_project};
use crate::cli::{block_on, decode, CliOutcome};
use crate::domain::{Behavior, PortForward, Profile};
use crate::error::AppError;
use crate::ipc::lock::EngineLock;
use crate::ipc::method as methods;
use crate::persistence::atomic_json_store::AtomicJsonStore;
use crate::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use crate::services::profile_service::ProfileService;
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;

/// Run the `profile` subcommand.
///
/// Builds a tokio runtime of its own — see [`crate::cli::run`]: this must
/// not be called from inside another runtime.
pub fn run(cmd: ProfileCommand) -> CliOutcome {
    block_on(async move {
        match cmd {
            ProfileCommand::List { json, project } => list(json, project).await,
            ProfileCommand::Show { target, json } => show(&target, json).await,
            ProfileCommand::Add {
                name,
                host,
                forward,
                set,
                project,
                json,
            } => add(name, host, forward, set, project, json).await,
            ProfileCommand::Edit {
                target,
                set,
                add_forward,
                remove_forward,
                json,
            } => edit(target, set, add_forward, remove_forward, json).await,
            ProfileCommand::Rm { target, yes } => rm(target, yes).await,
            ProfileCommand::Duplicate { target, json } => duplicate(target, json).await,
        }
    })
}

/// Where a command reads and writes the profiles.
enum Writer {
    /// A running engine owns the data — every change goes through IPC.
    Engine(EngineLink),
    /// No engine — this process writes the files.
    ///
    /// The lock is held for as long as the writer lives.
    ///
    /// The lock is what keeps the daemon out: it holds `engine.lock` for
    /// its whole lifetime, so a daemon that owns the engine cannot be
    /// written behind (spec §4.2, risk R4).
    Offline {
        /// Keeps the engine lock for as long as the writer lives.
        _lock: EngineLock,
        service: ProfileService,
    },
}

impl Writer {
    /// Prepare a writer for a mutating command.
    ///
    /// The chain of spec §4.2 — probe the engine, take the engine lock,
    /// probe again, report "engine busy" — lives in [`Owner::acquire`], so
    /// every configuration command decides who owns the data the same way.
    async fn acquire() -> Result<Writer, AppError> {
        match Owner::acquire().await? {
            Owner::Engine(link) => Ok(Writer::Engine(link)),
            Owner::Offline(lock) => Ok(Writer::Offline {
                _lock: lock,
                service: offline_service().await?,
            }),
        }
    }

    /// The profiles as the engine sees them.
    async fn list(&mut self) -> Result<Vec<Profile>, AppError> {
        match self {
            Writer::Engine(link) => {
                let value = link.call(methods::LIST_PROFILES, serde_json::json!({})).await?;
                decode(value)
            }
            Writer::Offline { service, .. } => Ok(service.list().await),
        }
    }

    /// Create a profile.
    async fn create(
        &mut self,
        name: String,
        ssh_host_alias: String,
        forwards: Vec<PortForward>,
        behavior: Behavior,
        project_id: Option<Uuid>,
    ) -> Result<Profile, AppError> {
        match self {
            Writer::Engine(link) => {
                let value = link
                    .call(
                        methods::CREATE_PROFILE,
                        serde_json::json!({
                            "name": name,
                            "ssh_host_alias": ssh_host_alias,
                            "forwards": forwards,
                            "behavior": behavior,
                            "project_id": project_id,
                        }),
                    )
                    .await?;
                decode(value)
            }
            Writer::Offline { service, .. } => {
                service
                    .create(name, ssh_host_alias, forwards, behavior, project_id)
                    .await
            }
        }
    }

    /// Replace a profile.
    async fn update(&mut self, profile: Profile) -> Result<(), AppError> {
        match self {
            Writer::Engine(link) => {
                link.call(
                    methods::UPDATE_PROFILE,
                    serde_json::json!({ "profile": profile }),
                )
                .await
                .map(|_| ())
            }
            Writer::Offline { service, .. } => service.update(profile).await,
        }
    }

    /// Delete a profile.
    async fn delete(&mut self, id: Uuid) -> Result<(), AppError> {
        match self {
            Writer::Engine(link) => link
                .call(methods::DELETE_PROFILE, serde_json::json!({ "id": id.to_string() }))
                .await
                .map(|_| ()),
            Writer::Offline { service, .. } => {
                // `ProfileService::delete` is a blind delete — it reports
                // success even when nothing matched. Say so instead.
                if service.get(&id).await.is_none() {
                    return Err(AppError::ProfileNotFound { id: id.to_string() });
                }
                service.delete(&id).await
            }
        }
    }

    /// Duplicate a profile.
    async fn duplicate(&mut self, id: Uuid) -> Result<Profile, AppError> {
        match self {
            Writer::Engine(link) => {
                let value = link
                    .call(
                        methods::DUPLICATE_PROFILE,
                        serde_json::json!({ "id": id.to_string() }),
                    )
                    .await?;
                decode(value)
            }
            Writer::Offline { service, .. } => service.duplicate(&id).await,
        }
    }
}

/// The fields a `--set` assignment can write to.
struct Editable {
    name: String,
    ssh_host_alias: String,
    behavior: Behavior,
    /// The `--set project=` value, unresolved: an empty string means "no
    /// project".
    ///
    /// **`None` until an assignment sets it.** It is deliberately *not*
    /// seeded from the profile: a profile whose `project_id` names no
    /// project (a hand-edited file, crash residue) must still be editable
    /// with an unrelated `--set`, and re-resolving its id would turn every
    /// such edit into `project not found`.
    project: Option<String>,
}

impl Editable {
    /// The editable fields of a profile.
    fn of(profile: &Profile) -> Self {
        Self {
            name: profile.name.clone(),
            ssh_host_alias: profile.ssh_host_alias.clone(),
            behavior: profile.behavior.clone(),
            project: None,
        }
    }

    /// Write one assignment.
    fn apply(&mut self, assignment: Assignment) {
        match assignment {
            Assignment::Name(v) => self.name = v,
            Assignment::SshHostAlias(v) => self.ssh_host_alias = v,
            Assignment::BehaviorEnabled(v) => self.behavior.enabled = v,
            Assignment::BehaviorAutoReconnect(v) => self.behavior.auto_reconnect = v,
            Assignment::BehaviorAutoStart(v) => self.behavior.auto_start = v,
            Assignment::Project(v) => self.project = Some(v),
        }
    }

    /// Copy the fields back into a profile — the project is resolved by the
    /// caller, which knows the project list.
    fn write_back(self, profile: &mut Profile) {
        profile.name = self.name;
        profile.ssh_host_alias = self.ssh_host_alias;
        profile.behavior = self.behavior;
    }
}

/// `profile list` — every profile, as a table.
async fn list(json: bool, project: Option<String>) -> CliOutcome {
    let profiles = match crate::cli::load_profiles().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let profiles = match project {
        None => profiles,
        Some(target) => {
            let projects = match crate::cli::load_projects().await {
                Ok(p) => p,
                Err(e) => return CliOutcome::error(&e),
            };
            let id = match resolve_project(&projects, &target) {
                Ok(id) => id,
                Err(e) => return CliOutcome::error(&e),
            };
            profiles
                .into_iter()
                .filter(|p| p.project_id == Some(id))
                .collect()
        }
    };
    CliOutcome::ok(if json {
        crate::cli::profiles_json(&profiles)
    } else {
        crate::cli::profiles_table(&profiles)
    })
}

/// `profile show <target>` — one profile in detail.
async fn show(target: &str, json: bool) -> CliOutcome {
    let profiles = match crate::cli::load_profiles().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let profile = match find_profile(&profiles, target) {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };

    if json {
        return CliOutcome::ok(json_line(
            &serde_json::to_value(profile).unwrap_or(Value::Null),
        ));
    }
    CliOutcome::ok(render_profile(profile))
}

/// `profile add` — create a profile.
async fn add(
    name: String,
    host: String,
    forward_specs: Vec<String>,
    set: Vec<String>,
    project: Option<String>,
    json: bool,
) -> CliOutcome {
    let mut forwards: Vec<PortForward> = Vec::new();
    for spec in &forward_specs {
        match parse_forward_spec(spec) {
            Ok(f) => forwards.push(f),
            Err(e) => return CliOutcome::usage_error(&e),
        }
    }

    let mut editable = Editable {
        name,
        ssh_host_alias: host,
        behavior: Behavior::default(),
        project: None,
    };
    // Every assignment is validated before anything is written — a typo in
    // `--set` must not reach the engine.
    for assignment in &set {
        match parse_assignment(assignment) {
            Ok(a) => editable.apply(a),
            Err(e) => return CliOutcome::usage_error(&e),
        }
    }

    let mut writer = match Writer::acquire().await {
        Ok(w) => w,
        Err(e) => return CliOutcome::error(&e),
    };
    // `--project` names the project; `--set project=` says the same thing in
    // the assignment vocabulary. The flag wins when both are given.
    let project_raw = project.or(editable.project.clone());
    let project_id = match resolve_project_option(project_raw).await {
        Ok(id) => id,
        Err(e) => return CliOutcome::error(&e),
    };
    match writer
        .create(
            editable.name,
            editable.ssh_host_alias,
            forwards,
            editable.behavior,
            project_id,
        )
        .await
    {
        Ok(profile) => profile_outcome(&profile, json, "created"),
        Err(e) => CliOutcome::error(&e),
    }
}

/// `profile edit <target>` — change a profile.
async fn edit(
    target: String,
    set: Vec<String>,
    add_forward: Vec<String>,
    remove_forward: Vec<u16>,
    json: bool,
) -> CliOutcome {
    if set.is_empty() && add_forward.is_empty() && remove_forward.is_empty() {
        return CliOutcome::usage("nothing to change");
    }

    let mut new_forwards: Vec<PortForward> = Vec::new();
    for spec in &add_forward {
        match parse_forward_spec(spec) {
            Ok(f) => new_forwards.push(f),
            Err(e) => return CliOutcome::usage_error(&e),
        }
    }

    // Every assignment is validated before anything is touched — a typo in
    // `--set` must not make the CLI reach for the engine.
    let mut assignments: Vec<Assignment> = Vec::new();
    for assignment in &set {
        match parse_assignment(assignment) {
            Ok(a) => assignments.push(a),
            Err(e) => return CliOutcome::usage_error(&e),
        }
    }

    let mut writer = match Writer::acquire().await {
        Ok(w) => w,
        Err(e) => return CliOutcome::error(&e),
    };

    let profiles = match writer.list().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let mut profile = match find_profile(&profiles, &target) {
        Ok(p) => p.clone(),
        Err(e) => return CliOutcome::error(&e),
    };

    let mut editable = Editable::of(&profile);
    for assignment in assignments {
        editable.apply(assignment);
    }
    // The project is resolved by the caller — it needs the project list, and
    // `write_back` consumes the editable fields.
    //
    // **Only an assignment that was actually applied is resolved.** Without
    // `--set project=` the profile keeps the `project_id` it already has,
    // whatever it names: the read side treats a dangling id as "ungrouped"
    // without erroring, and an unrelated edit must not die with
    // `project not found`.
    let project_assignment = editable.project.clone();
    editable.write_back(&mut profile);

    if let Some(raw) = project_assignment {
        profile.project_id = match resolve_project_option(Some(raw)).await {
            Ok(id) => id,
            Err(e) => return CliOutcome::error(&e),
        };
    }

    for port in &remove_forward {
        let before = profile.forwards.len();
        profile.forwards.retain(|f| f.local_port != *port);
        if profile.forwards.len() == before {
            return CliOutcome::usage(format!("no forward with local port {port}"));
        }
    }
    profile.forwards.extend(new_forwards);

    match writer.update(profile.clone()).await {
        Ok(()) => profile_outcome(&profile, json, "updated"),
        Err(e) => CliOutcome::error(&e),
    }
}

/// Resolve a `--project` value against the projects on disk.
///
/// An empty string means "no project" — that is how `profile edit --set
/// project=` takes a profile out of its project.
///
/// The value is resolved against the project list rather than parsed as a
/// UUID: a name that matches nothing is an error here, so the CLI can never
/// write a dangling `project_id`.
async fn resolve_project_option(raw: Option<String>) -> Result<Option<Uuid>, AppError> {
    let Some(target) = raw else { return Ok(None) };
    if target.trim().is_empty() {
        return Ok(None);
    }
    let projects = crate::cli::load_projects().await?;
    resolve_project(&projects, &target).map(Some)
}

/// `profile rm <target>` — delete a profile.
async fn rm(target: String, yes: bool) -> CliOutcome {
    // Confirmation policy (spec §6.4):
    // - `--yes` → delete straight away
    // - no `--yes` and stdin is a TTY → ask, defaulting to No
    // - no `--yes` and stdin is not a TTY → usage error
    if !yes {
        match confirm_deletion(&target) {
            Ok(true) => {}
            Ok(false) => return CliOutcome::usage("aborted"),
            Err(e) => return CliOutcome::usage_error(&e),
        }
    }

    let mut writer = match Writer::acquire().await {
        Ok(w) => w,
        Err(e) => return CliOutcome::error(&e),
    };

    let profiles = match writer.list().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let profile = match find_profile(&profiles, &target) {
        Ok(p) => p.clone(),
        Err(e) => return CliOutcome::error(&e),
    };

    match writer.delete(profile.id).await {
        Ok(()) => CliOutcome::ok(format!("deleted {}\n", profile.name)),
        Err(e) => CliOutcome::error(&e),
    }
}

/// `profile duplicate <target>` — copy a profile.
async fn duplicate(target: String, json: bool) -> CliOutcome {
    let mut writer = match Writer::acquire().await {
        Ok(w) => w,
        Err(e) => return CliOutcome::error(&e),
    };

    let profiles = match writer.list().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let profile = match find_profile(&profiles, &target) {
        Ok(p) => p.clone(),
        Err(e) => return CliOutcome::error(&e),
    };

    match writer.duplicate(profile.id).await {
        Ok(copy) => profile_outcome(&copy, json, "created"),
        Err(e) => CliOutcome::error(&e),
    }
}

/// Print a profile — as JSON, or as a summary line.
fn profile_outcome(profile: &Profile, json: bool, verb: &str) -> CliOutcome {
    if json {
        CliOutcome::ok(json_line(
            &serde_json::to_value(profile).unwrap_or(Value::Null),
        ))
    } else {
        CliOutcome::ok(format!("{verb} {}\n", profile.name))
    }
}

/// Render one profile for a human reader.
fn render_profile(profile: &Profile) -> String {
    let mut out = String::new();
    out.push_str(&format!("name: {}\n", profile.name));
    out.push_str(&format!("host: {}\n", profile.ssh_host_alias));
    out.push_str(&format!("id: {}\n", profile.id));
    out.push_str(&format!("enabled: {}\n", profile.behavior.enabled));
    out.push_str(&format!(
        "auto_reconnect: {}\n",
        profile.behavior.auto_reconnect
    ));
    out.push_str(&format!("auto_start: {}\n", profile.behavior.auto_start));
    out.push_str(&format!("created_at: {}\n", profile.created_at.to_rfc3339()));
    out.push_str(&format!("updated_at: {}\n", profile.updated_at.to_rfc3339()));
    out.push('\n');

    let rows: Vec<Vec<String>> = profile
        .forwards
        .iter()
        .map(|f| {
            vec![
                f.local_host.clone(),
                f.local_port.to_string(),
                f.remote_host.clone(),
                f.remote_port.to_string(),
                f.label.clone().unwrap_or_default(),
            ]
        })
        .collect();
    out.push_str(&render_table(
        &["LOCAL", "LPORT", "REMOTE", "RPORT", "LABEL"],
        &rows,
    ));
    out
}

/// A `ProfileService` over the on-disk DAO.
///
/// The offline path reuses the engine's own service — same validation, same
/// name check, same DAO with its atomic writes and backups (spec §4.4).
async fn offline_service() -> Result<ProfileService, AppError> {
    let dir = crate::app_paths::app_data_dir();
    let store = AtomicJsonStore::new(&dir).await?;
    let dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store));
    let profiles = dao.load_all().await?;
    Ok(ProfileService::new(dao, profiles))
}

/// Ask the user to confirm the deletion.
///
/// `Ok(true)` — confirmed. `Ok(false)` — declined. `Err` — there was nobody
/// to ask, so the caller reports the missing `--yes` as a usage error.
fn confirm_deletion(target: &str) -> Result<bool, AppError> {
    use std::io::{IsTerminal, Write};

    if !std::io::stdin().is_terminal() {
        return decide(None, false);
    }

    eprint!("delete profile \"{target}\"? [y/N] ");
    let _ = std::io::stderr().flush();

    let mut answer = String::new();
    if std::io::stdin().read_line(&mut answer).is_err() {
        return Ok(false);
    }
    decide(Some(&answer), true)
}

/// The confirmation policy of `profile rm` (spec §6.4).
///
/// `Ok(true)` — delete it. `Ok(false)` — the user declined. `Err` — there is
/// nobody to ask (stdin is not a terminal), so the caller reports the
/// missing `--yes` as a usage error.
///
/// Split out from the prompt so the policy can be tested without a terminal.
fn decide(answer: Option<&str>, is_terminal: bool) -> Result<bool, AppError> {
    if !is_terminal {
        return Err(crate::cli::usage("refusing to delete without --yes"));
    }
    // The prompt defaults to No: only an explicit "y"/"yes" confirms.
    Ok(matches!(
        answer.map(|a| a.trim().to_ascii_lowercase()),
        Some(a) if a == "y" || a == "yes"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::exit_code_for;

    #[test]
    fn without_a_terminal_there_is_nobody_to_ask() {
        // stdin is not a terminal — the caller has to report the missing
        // `--yes` as a usage error.
        let err = decide(None, false).unwrap_err();
        assert_eq!(exit_code_for(&err), 2);
        assert!(err.to_string().contains("--yes"), "got: {err}");
    }

    #[test]
    fn the_prompt_defaults_to_no() {
        for answer in ["", "\n", "n", "no", "yep", "sure"] {
            assert!(
                !decide(Some(answer), true).unwrap(),
                "{answer:?} must not confirm the deletion"
            );
        }
    }

    #[test]
    fn only_an_explicit_yes_confirms() {
        for answer in ["y", "Y", "yes", "YES", " yes \n"] {
            assert!(
                decide(Some(answer), true).unwrap(),
                "{answer:?} must confirm the deletion"
            );
        }
    }
}
