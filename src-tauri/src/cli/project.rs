//! The `project` subcommand.
//!
//! Configuration commands: they never start a tunnel. When an engine is
//! running they go through IPC; otherwise they operate on the JSON files
//! through the same services the engine uses.

use crate::cli::command::ProjectCommand;
use crate::cli::engine_link::EngineLink;
use crate::cli::output::{json_line, render_table};
use crate::cli::owner::Owner;
use crate::cli::resolve::{find_profile, find_project};
use crate::cli::{block_on, decode, CliOutcome};
use crate::domain::{Profile, Project};
use crate::error::AppError;
use crate::ipc::lock::EngineLock;
use crate::ipc::method as methods;
use crate::persistence::atomic_json_store::AtomicJsonStore;
use crate::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use crate::persistence::project_dao::{JsonProjectDAO, ProjectDAO};
use crate::services::profile_service::ProfileService;
use crate::services::project_service::ProjectService;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

/// Run the `project` subcommand.
///
/// Builds a tokio runtime of its own — see [`crate::cli::run`]: this must
/// not be called from inside another runtime.
pub fn run(cmd: ProjectCommand) -> CliOutcome {
    block_on(async move {
        match cmd {
            ProjectCommand::List { json } => list(json).await,
            ProjectCommand::Show { target, json } => show(&target, json).await,
            ProjectCommand::Add {
                name,
                color,
                description,
                json,
            } => add(name, color, description, json).await,
            ProjectCommand::Edit { target, set, json } => edit(target, set, json).await,
            ProjectCommand::Rm { target, yes } => rm(target, yes).await,
            ProjectCommand::Assign {
                target,
                profiles,
                json,
            } => assign(target, profiles, json).await,
            ProjectCommand::Unassign { profiles, json } => unassign(profiles, json).await,
        }
    })
}

/// Where a command reads and writes the projects.
enum Writer {
    /// A running engine owns the data — every change goes through IPC.
    Engine(EngineLink),
    /// No engine — this process writes the files. The lock is held for as
    /// long as the writer lives.
    Offline {
        _lock: EngineLock,
        projects: ProjectService,
        profiles: Arc<RwLock<ProfileService>>,
    },
}

impl Writer {
    async fn acquire() -> Result<Writer, AppError> {
        match Owner::acquire().await? {
            Owner::Engine(link) => Ok(Writer::Engine(link)),
            Owner::Offline(lock) => {
                let (projects, profiles) = offline_services().await?;
                Ok(Writer::Offline {
                    _lock: lock,
                    projects,
                    profiles,
                })
            }
        }
    }

    async fn list(&mut self) -> Result<Vec<Project>, AppError> {
        match self {
            Writer::Engine(link) => {
                let value = link.call(methods::LIST_PROJECTS, serde_json::json!({})).await?;
                decode(value)
            }
            Writer::Offline { projects, .. } => Ok(projects.list().await),
        }
    }

    async fn profiles(&mut self) -> Result<Vec<Profile>, AppError> {
        match self {
            Writer::Engine(link) => {
                let value = link.call(methods::LIST_PROFILES, serde_json::json!({})).await?;
                decode(value)
            }
            Writer::Offline { profiles, .. } => Ok(profiles.read().await.list().await),
        }
    }

    async fn create(
        &mut self,
        name: String,
        color: String,
        description: Option<String>,
    ) -> Result<Project, AppError> {
        match self {
            Writer::Engine(link) => {
                let value = link
                    .call(
                        methods::CREATE_PROJECT,
                        serde_json::json!({
                            "name": name,
                            "color": color,
                            "description": description,
                        }),
                    )
                    .await?;
                decode(value)
            }
            Writer::Offline { projects, .. } => projects.create(name, color, description).await,
        }
    }

    async fn update(&mut self, project: Project) -> Result<(), AppError> {
        match self {
            Writer::Engine(link) => link
                .call(methods::UPDATE_PROJECT, serde_json::json!({ "project": project }))
                .await
                .map(|_| ()),
            Writer::Offline { projects, .. } => projects.update(project).await,
        }
    }

    async fn delete(&mut self, id: Uuid) -> Result<(), AppError> {
        match self {
            Writer::Engine(link) => link
                .call(methods::DELETE_PROJECT, serde_json::json!({ "id": id.to_string() }))
                .await
                .map(|_| ()),
            Writer::Offline { projects, .. } => projects.delete(&id).await,
        }
    }

    /// Move profiles into a project — answering how many were **moved**.
    ///
    /// The count comes from the engine (or the service): a profile that is
    /// already in the target project is skipped, so the number of ids the
    /// user typed is not the number of profiles that moved.
    async fn assign(
        &mut self,
        project_id: Option<Uuid>,
        ids: Vec<Uuid>,
    ) -> Result<usize, AppError> {
        match self {
            Writer::Engine(link) => {
                let value = link
                    .call(
                        methods::ASSIGN_PROFILES,
                        serde_json::json!({
                            "project_id": project_id.map(|id| id.to_string()),
                            "profile_ids": ids.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
                        }),
                    )
                    .await?;
                Ok(value.as_u64().unwrap_or(0) as usize)
            }
            Writer::Offline { projects, .. } => projects.assign_profiles(project_id, ids).await,
        }
    }
}

/// `project list` — every project, as a table.
async fn list(json: bool) -> CliOutcome {
    match crate::cli::load_projects().await {
        Ok(projects) => CliOutcome::ok(if json {
            json_line(&serde_json::to_value(&projects).unwrap_or(Value::Null))
        } else {
            projects_table(&projects)
        }),
        Err(e) => CliOutcome::error(&e),
    }
}

/// `project show <target>` — one project in detail.
async fn show(target: &str, json: bool) -> CliOutcome {
    let projects = match crate::cli::load_projects().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let project = match find_project(&projects, target) {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    if json {
        return CliOutcome::ok(json_line(
            &serde_json::to_value(project).unwrap_or(Value::Null),
        ));
    }
    CliOutcome::ok(format!(
        "name: {}\ncolor: {}\ndescription: {}\norder: {}\nid: {}\n",
        project.name,
        project.color,
        project.description.as_deref().unwrap_or("-"),
        project.order,
        project.id
    ))
}

/// `project add` — create a project.
async fn add(
    name: String,
    color: String,
    description: Option<String>,
    json: bool,
) -> CliOutcome {
    // The name is trimmed here, exactly as `project edit --set name=` trims
    // it: a project literally named `" payments"` cannot be found again —
    // `project show payments` resolves by exact name — and the service only
    // rejects a name that is empty *after* trimming.
    let name = name.trim().to_string();
    let mut writer = match Writer::acquire().await {
        Ok(w) => w,
        Err(e) => return CliOutcome::error(&e),
    };
    match writer.create(name, color, description).await {
        Ok(project) => project_outcome(&project, json, "created"),
        Err(e) => CliOutcome::error(&e),
    }
}

/// `project edit <target>` — change a project.
async fn edit(target: String, set: Vec<String>, json: bool) -> CliOutcome {
    if set.is_empty() {
        return CliOutcome::usage("nothing to change");
    }
    // Every assignment is validated before anything is touched.
    let mut assignments: Vec<(String, String)> = Vec::new();
    for raw in &set {
        match raw.split_once('=') {
            Some((key, value)) if !key.trim().is_empty() => {
                assignments.push((key.trim().to_string(), value.trim().to_string()))
            }
            _ => return CliOutcome::usage(format!("invalid assignment: {raw} (expected KEY=VALUE)")),
        }
    }

    let mut writer = match Writer::acquire().await {
        Ok(w) => w,
        Err(e) => return CliOutcome::error(&e),
    };
    let projects = match writer.list().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let mut project = match find_project(&projects, &target) {
        Ok(p) => p.clone(),
        Err(e) => return CliOutcome::error(&e),
    };

    for (key, value) in assignments {
        match key.as_str() {
            "name" => project.name = value,
            "color" => project.color = value,
            "description" => project.description = if value.is_empty() { None } else { Some(value) },
            other => {
                return CliOutcome::usage(format!(
                    "unknown key: {other} (known keys: name, color, description)"
                ))
            }
        }
    }

    match writer.update(project.clone()).await {
        Ok(()) => project_outcome(&project, json, "updated"),
        Err(e) => CliOutcome::error(&e),
    }
}

/// `project rm <target>` — delete a project; its profiles are kept.
async fn rm(target: String, yes: bool) -> CliOutcome {
    if !yes {
        return CliOutcome::usage("refusing to delete without --yes");
    }
    let mut writer = match Writer::acquire().await {
        Ok(w) => w,
        Err(e) => return CliOutcome::error(&e),
    };
    let projects = match writer.list().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let project = match find_project(&projects, &target) {
        Ok(p) => p.clone(),
        Err(e) => return CliOutcome::error(&e),
    };
    match writer.delete(project.id).await {
        Ok(()) => CliOutcome::ok(format!("deleted {}\n", project.name)),
        Err(e) => CliOutcome::error(&e),
    }
}

/// `project assign <target> <profile…>` — move profiles into a project.
async fn assign(target: String, profile_targets: Vec<String>, json: bool) -> CliOutcome {
    let mut writer = match Writer::acquire().await {
        Ok(w) => w,
        Err(e) => return CliOutcome::error(&e),
    };
    let projects = match writer.list().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let project = match find_project(&projects, &target) {
        Ok(p) => p.clone(),
        Err(e) => return CliOutcome::error(&e),
    };
    let profiles = match writer.profiles().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let ids = match resolve_profiles(&profiles, &profile_targets) {
        Ok(ids) => ids,
        Err(e) => return CliOutcome::error(&e),
    };
    match writer.assign(Some(project.id), ids).await {
        Ok(moved) => assign_outcome(&project.name, moved, json, "assigned"),
        Err(e) => CliOutcome::error(&e),
    }
}

/// `project unassign <profile…>` — take profiles out of their project.
async fn unassign(profile_targets: Vec<String>, json: bool) -> CliOutcome {
    let mut writer = match Writer::acquire().await {
        Ok(w) => w,
        Err(e) => return CliOutcome::error(&e),
    };
    let profiles = match writer.profiles().await {
        Ok(p) => p,
        Err(e) => return CliOutcome::error(&e),
    };
    let ids = match resolve_profiles(&profiles, &profile_targets) {
        Ok(ids) => ids,
        Err(e) => return CliOutcome::error(&e),
    };
    match writer.assign(None, ids).await {
        Ok(moved) => assign_outcome("ungrouped", moved, json, "unassigned"),
        Err(e) => CliOutcome::error(&e),
    }
}

fn resolve_profiles(profiles: &[Profile], targets: &[String]) -> Result<Vec<Uuid>, AppError> {
    targets
        .iter()
        .map(|target| find_profile(profiles, target).map(|p| p.id))
        .collect()
}

fn project_outcome(project: &Project, json: bool, verb: &str) -> CliOutcome {
    if json {
        CliOutcome::ok(json_line(
            &serde_json::to_value(project).unwrap_or(Value::Null),
        ))
    } else {
        CliOutcome::ok(format!("{verb} {}\n", project.name))
    }
}

/// The answer to `project assign` / `project unassign`.
///
/// `count` is the number of profiles that were **moved**, not the number the
/// user named: a profile that is already where it is asked to be is skipped,
/// and reporting it as moved would claim a change that did not happen.
fn assign_outcome(name: &str, count: usize, json: bool, verb: &str) -> CliOutcome {
    if json {
        CliOutcome::ok(json_line(&serde_json::json!({
            "verb": verb,
            "project": name,
            "count": count,
        })))
    } else {
        CliOutcome::ok(format!("{verb} {count} profile(s) → {name}\n"))
    }
}

fn projects_table(projects: &[Project]) -> String {
    let headers = ["NAME", "COLOR", "DESCRIPTION", "ORDER", "ID"];
    let rows: Vec<Vec<String>> = projects
        .iter()
        .map(|p| {
            vec![
                p.name.clone(),
                p.color.clone(),
                p.description.clone().unwrap_or_default(),
                p.order.to_string(),
                p.id.to_string(),
            ]
        })
        .collect();
    render_table(&headers, &rows)
}

/// `ProjectService` + `ProfileService` over the on-disk DAOs.
///
/// The offline path reuses the engine's own services — same validation, same
/// name check, same DAO with its atomic writes and backups.
async fn offline_services() -> Result<(ProjectService, Arc<RwLock<ProfileService>>), AppError> {
    let dir = crate::app_paths::app_data_dir();
    let store = AtomicJsonStore::new(&dir).await?;
    let profile_dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store));
    let profiles = profile_dao.load_all().await?;
    let projects = project_dao.load_all().await?;
    let profile_service = Arc::new(RwLock::new(ProfileService::new(profile_dao, profiles)));
    let project_service = ProjectService::new(project_dao, projects, profile_service.clone());
    Ok((project_service, profile_service))
}
