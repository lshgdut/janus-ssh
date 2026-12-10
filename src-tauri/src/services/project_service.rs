use crate::domain::{Project, PROJECT_COLORS};
use crate::error::AppError;
use crate::persistence::project_dao::ProjectDAO;
use crate::services::profile_service::ProfileService;
use chrono::Utc;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

/// ProjectService — the projects, and which profiles belong to them.
///
/// The membership lives on the profile (`Profile::project_id`); this service
/// owns every operation that **moves** a profile between projects, so
/// "delete a project" and "move a profile" cannot disagree about what a
/// project owns.
///
/// It does not own the membership itself: `ProfileService::create` and
/// `ProfileService::update` write `project_id` straight from the caller, so
/// editing a profile can also attach it to a project.
pub struct ProjectService {
    dao: Arc<dyn ProjectDAO>,
    projects: Vec<Project>,
    profile_service: Arc<RwLock<ProfileService>>,
}

impl ProjectService {
    pub fn new(
        dao: Arc<dyn ProjectDAO>,
        initial: Vec<Project>,
        profile_service: Arc<RwLock<ProfileService>>,
    ) -> Self {
        Self {
            dao,
            projects: initial,
            profile_service,
        }
    }

    /// Every project, in the order the user put them in.
    pub async fn list(&self) -> Vec<Project> {
        let mut all = self.projects.clone();
        all.sort_by_key(|p| p.order);
        all
    }

    pub async fn get(&self, id: &Uuid) -> Option<Project> {
        self.projects.iter().find(|p| p.id == *id).cloned()
    }

    pub async fn create(
        &mut self,
        name: String,
        color: String,
        description: Option<String>,
    ) -> Result<Project, AppError> {
        validate(&name, &color)?;
        if self.dao.exists_name(&name, None).await? {
            return Err(AppError::DuplicateProjectName { name });
        }
        // The new project goes to the end of the list.
        let order = self.projects.iter().map(|p| p.order).max().map(|m| m + 1).unwrap_or(0);
        let project = Project {
            id: Uuid::new_v4(),
            name,
            color,
            description,
            order,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        self.dao.upsert(&project).await?;
        self.projects.push(project.clone());
        Ok(project)
    }

    /// Change a project's name, colour or description.
    ///
    /// `order` and `created_at` from the caller are **ignored**: the place in
    /// the list belongs to [`ProjectService::reorder`], and an edit that
    /// reshuffled the list would be a surprise.
    pub async fn update(&mut self, project: Project) -> Result<(), AppError> {
        validate(&project.name, &project.color)?;
        let existing = self
            .projects
            .iter()
            .find(|p| p.id == project.id)
            .cloned()
            .ok_or_else(|| AppError::ProjectNotFound { id: project.id.to_string() })?;
        if self.dao.exists_name(&project.name, Some(&project.id)).await? {
            return Err(AppError::DuplicateProjectName { name: project.name });
        }
        let next = Project {
            id: existing.id,
            name: project.name,
            color: project.color,
            description: project.description,
            order: existing.order,
            created_at: existing.created_at,
            updated_at: Utc::now(),
        };
        self.dao.upsert(&next).await?;
        if let Some(idx) = self.projects.iter().position(|p| p.id == next.id) {
            self.projects[idx] = next;
        }
        Ok(())
    }

    /// Put the projects in the given order — `order` becomes `0..n-1`.
    ///
    /// The list must name **every** project exactly once: a partial list
    /// would silently drop the projects it left out. A list of the right
    /// length that names something else is the same mistake seen from the
    /// other side — an id that is not a project at all — so it is a
    /// `Validation` error too, and the message names the offending id
    /// (spec §2.1: 多一个、少一个都报 `Validation`).
    pub async fn reorder(&mut self, ordered_ids: Vec<Uuid>) -> Result<(), AppError> {
        let mut seen: HashSet<Uuid> = HashSet::new();
        for id in &ordered_ids {
            if !seen.insert(*id) {
                return Err(AppError::Validation {
                    issues: vec![format!("project listed twice: {id}")],
                });
            }
        }
        if ordered_ids.len() != self.projects.len() {
            return Err(AppError::Validation {
                issues: vec![format!(
                    "reorder needs every project exactly once: got {} ids for {} projects",
                    ordered_ids.len(),
                    self.projects.len()
                )],
            });
        }
        let mut next: Vec<Project> = Vec::with_capacity(ordered_ids.len());
        for (index, id) in ordered_ids.iter().enumerate() {
            let mut project = self
                .projects
                .iter()
                .find(|p| p.id == *id)
                .cloned()
                .ok_or_else(|| AppError::Validation {
                    issues: vec![format!("unknown project: {id}")],
                })?;
            project.order = index as i32;
            next.push(project);
        }
        self.dao.save_all(&next).await?;
        self.projects = next;
        Ok(())
    }

    /// Move profiles into a project — `None` takes them out of theirs.
    ///
    /// The move is **overwriting**: a profile belongs to one project, and
    /// moving it to another leaves the old one. A profile that is already
    /// where it is asked to be is skipped, so a no-op move never rewrites
    /// `updated_at`.
    ///
    /// Answers **how many profiles were actually moved** — not how many were
    /// asked for. A caller that reports the count it was given would say
    /// "assigned 1 profile(s)" for a move that moved nothing.
    pub async fn assign_profiles(
        &mut self,
        project_id: Option<Uuid>,
        profile_ids: Vec<Uuid>,
    ) -> Result<usize, AppError> {
        if let Some(id) = project_id {
            if self.get(&id).await.is_none() {
                return Err(AppError::ProjectNotFound { id: id.to_string() });
            }
        }
        let mut moved = 0usize;
        for profile_id in profile_ids {
            let mut profile = {
                let profiles = self.profile_service.read().await;
                profiles
                    .get(&profile_id)
                    .await
                    .ok_or_else(|| AppError::ProfileNotFound { id: profile_id.to_string() })?
            };
            if profile.project_id == project_id {
                continue;
            }
            profile.project_id = project_id;
            profile.updated_at = Utc::now();
            self.profile_service.write().await.update(profile).await?;
            moved += 1;
        }
        Ok(moved)
    }

    /// Delete a project. **The profiles stay** — they go back to "ungrouped".
    ///
    /// The unbind runs member by member — each member is its own profile
    /// write. A failure part-way through leaves the members written so far
    /// detached and **keeps the project**, so the state "the project is gone
    /// but a profile still points at it" is never produced; running the
    /// delete again finishes the job.
    pub async fn delete(&mut self, id: &Uuid) -> Result<(), AppError> {
        if self.get(id).await.is_none() {
            return Err(AppError::ProjectNotFound { id: id.to_string() });
        }
        let members: Vec<Uuid> = {
            let profiles = self.profile_service.read().await;
            profiles
                .list()
                .await
                .into_iter()
                .filter(|p| p.project_id == Some(*id))
                .map(|p| p.id)
                .collect()
        };
        self.assign_profiles(None, members).await?;
        self.dao.delete(id).await?;
        self.projects.retain(|p| p.id != *id);
        Ok(())
    }
}

/// What a project must satisfy before it is written.
fn validate(name: &str, color: &str) -> Result<(), AppError> {
    let mut issues: Vec<String> = Vec::new();
    if name.trim().is_empty() {
        issues.push("name is empty".to_string());
    }
    if !PROJECT_COLORS.contains(&color) {
        issues.push(format!(
            "unknown color: {color} (known: {})",
            PROJECT_COLORS.join(", ")
        ));
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(AppError::Validation { issues })
    }
}
