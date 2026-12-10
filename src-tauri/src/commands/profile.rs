use crate::commands::api;
use crate::domain::{Behavior, PortForward, Profile};
use crate::services::services_container::ServicesContainer;
use tauri::State;

/// Tauri command: list all profiles.
#[tauri::command]
pub async fn list_profiles(state: State<'_, ServicesContainer>) -> Result<Vec<Profile>, String> {
    api::list_profiles(state.inner())
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: create a new profile.
#[tauri::command]
pub async fn create_profile(
    state: State<'_, ServicesContainer>,
    name: String,
    ssh_host_alias: String,
    forwards: Vec<PortForward>,
    behavior: Behavior,
    project_id: Option<String>,
) -> Result<Profile, String> {
    api::create_profile(
        state.inner(),
        name,
        ssh_host_alias,
        forwards,
        behavior,
        project_id,
    )
    .await
    .map_err(|e| e.to_string())
}

/// Tauri command: update an existing profile.
#[tauri::command]
pub async fn update_profile(state: State<'_, ServicesContainer>, profile: Profile) -> Result<(), String> {
    api::update_profile(state.inner(), profile)
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: delete a profile.
#[tauri::command]
pub async fn delete_profile(state: State<'_, ServicesContainer>, id: String) -> Result<(), String> {
    api::delete_profile(state.inner(), &id)
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: duplicate a profile.
#[tauri::command]
pub async fn duplicate_profile(state: State<'_, ServicesContainer>, id: String) -> Result<Profile, String> {
    api::duplicate_profile(state.inner(), &id)
        .await
        .map_err(|e| e.to_string())
}
