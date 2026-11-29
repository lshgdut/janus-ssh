use crate::domain::Profile;
use crate::error::AppError;
use crate::persistence::atomic_json_store::AtomicJsonStore;
use crate::schema_version::{ProfileEnvelope, SchemaVersion};
use async_trait::async_trait;

const PROFILES_FILE: &str = "profiles.json";

/// DAO for Profile persistence — actor-isolated equivalent in Swift engine.
#[async_trait]
pub trait ProfileDAO: Send + Sync {
    async fn load_all(&self) -> Result<Vec<Profile>, AppError>;
    async fn upsert(&self, profile: &Profile) -> Result<(), AppError>;
    async fn delete(&self, id: &uuid::Uuid) -> Result<(), AppError>;
    async fn exists_name(&self, name: &str, excluding: Option<&uuid::Uuid>) -> Result<bool, AppError>;
}

pub struct JsonProfileDAO {
    store: AtomicJsonStore,
}

impl JsonProfileDAO {
    pub fn new(store: AtomicJsonStore) -> Self {
        Self { store }
    }
}

#[async_trait]
impl ProfileDAO for JsonProfileDAO {
    async fn load_all(&self) -> Result<Vec<Profile>, AppError> {
        let envelope = match self.store.read::<ProfileEnvelope>(PROFILES_FILE).await {
            Ok(e) => e,
            Err(AppError::Io { reason, .. }) if reason.contains("not found") => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };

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
    }

    async fn upsert(&self, profile: &Profile) -> Result<(), AppError> {
        let mut all = self.load_all().await?;
        if let Some(idx) = all.iter().position(|p| p.id == profile.id) {
            all[idx] = profile.clone();
        } else {
            all.push(profile.clone());
        }
        self.store
            .write(PROFILES_FILE, &ProfileEnvelope::new(all))
            .await
    }

    async fn delete(&self, id: &uuid::Uuid) -> Result<(), AppError> {
        let mut all = self.load_all().await?;
        all.retain(|p| p.id != *id);
        self.store
            .write(PROFILES_FILE, &ProfileEnvelope::new(all))
            .await
    }

    async fn exists_name(&self, name: &str, excluding: Option<&uuid::Uuid>) -> Result<bool, AppError> {
        let all = self.load_all().await?;
        Ok(all.iter().any(|p| p.name == name && Some(&p.id) != excluding))
    }
}
