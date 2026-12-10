use crate::domain::Project;
use crate::error::AppError;
use crate::persistence::atomic_json_store::AtomicJsonStore;
use crate::schema_version::{resolve, ProjectEnvelope, PROJECT_SCHEMA_VERSION};
use async_trait::async_trait;

const PROJECTS_FILE: &str = "projects.json";

/// DAO for Project persistence.
#[async_trait]
pub trait ProjectDAO: Send + Sync {
    async fn load_all(&self) -> Result<Vec<Project>, AppError>;
    async fn upsert(&self, project: &Project) -> Result<(), AppError>;
    async fn delete(&self, id: &uuid::Uuid) -> Result<(), AppError>;
    async fn exists_name(&self, name: &str, excluding: Option<&uuid::Uuid>) -> Result<bool, AppError>;
    /// Overwrite the whole file — `reorder` uses it so a reshuffle is one
    /// write instead of N.
    async fn save_all(&self, projects: &[Project]) -> Result<(), AppError>;
}

pub struct JsonProjectDAO {
    store: AtomicJsonStore,
}

impl JsonProjectDAO {
    pub fn new(store: AtomicJsonStore) -> Self {
        Self { store }
    }
}

#[async_trait]
impl ProjectDAO for JsonProjectDAO {
    async fn load_all(&self) -> Result<Vec<Project>, AppError> {
        let envelope = match self.store.read::<ProjectEnvelope>(PROJECTS_FILE).await {
            Ok(e) => e,
            Err(AppError::Io { reason, .. }) if reason.contains("not found") => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        // No migration chain: `projects.json` has only ever had one version.
        // A newer file is refused rather than misread.
        resolve(envelope.version, PROJECT_SCHEMA_VERSION)?;
        Ok(envelope.projects)
    }

    async fn upsert(&self, project: &Project) -> Result<(), AppError> {
        let mut all = self.load_all().await?;
        if let Some(idx) = all.iter().position(|p| p.id == project.id) {
            all[idx] = project.clone();
        } else {
            all.push(project.clone());
        }
        self.store.write(PROJECTS_FILE, &ProjectEnvelope::new(all)).await
    }

    async fn delete(&self, id: &uuid::Uuid) -> Result<(), AppError> {
        let mut all = self.load_all().await?;
        all.retain(|p| p.id != *id);
        self.store.write(PROJECTS_FILE, &ProjectEnvelope::new(all)).await
    }

    async fn exists_name(&self, name: &str, excluding: Option<&uuid::Uuid>) -> Result<bool, AppError> {
        let all = self.load_all().await?;
        Ok(all.iter().any(|p| p.name == name && Some(&p.id) != excluding))
    }

    async fn save_all(&self, projects: &[Project]) -> Result<(), AppError> {
        self.store
            .write(PROJECTS_FILE, &ProjectEnvelope::new(projects.to_vec()))
            .await
    }
}
