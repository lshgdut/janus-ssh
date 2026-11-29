use crate::error::AppError;
use crate::persistence::atomic_json_store::AtomicJsonStore;
use crate::persistence::managed_pid_dao::{JsonManagedPIDDAO, ManagedPIDDAO};
use crate::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use crate::persistence::settings_dao::{JsonSettingsDAO, SettingsDAO};
use crate::services::services_container::ServicesContainer;
use crate::ssh::ssh_process_manager::{SshProcessManager, SshProcessManaging};
use std::path::Path;
use std::sync::Arc;

/// Build the engine — DAOs, services and the shared SSH process manager.
///
/// This is the single place where the engine is assembled. The GUI role and
/// the headless daemon role both call it, which is what lets the engine run
/// without a Tauri event loop.
pub async fn bootstrap(app_data_dir: &Path) -> Result<ServicesContainer, AppError> {
    let store = AtomicJsonStore::new(app_data_dir).await?;

    let profile_dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let settings_dao: Arc<dyn SettingsDAO> = Arc::new(JsonSettingsDAO::new(store.clone()));
    let managed_pid_dao: Arc<dyn ManagedPIDDAO> = Arc::new(JsonManagedPIDDAO::new(store));

    let ssh_manager: Arc<dyn SshProcessManaging> = Arc::new(SshProcessManager::new());

    ServicesContainer::bootstrap(profile_dao, settings_dao, managed_pid_dao, ssh_manager).await
}
