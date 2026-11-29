use crate::commands::api;
use crate::domain::Tunnel;
use crate::services::services_container::ServicesContainer;
use tauri::State;

#[tauri::command]
pub async fn list_tunnels(state: State<'_, ServicesContainer>) -> Result<Vec<Tunnel>, String> {
    api::list_tunnels(state.inner())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn start_tunnel(state: State<'_, ServicesContainer>, profile_id: String) -> Result<(), String> {
    api::start_tunnel(state.inner(), &profile_id)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn stop_tunnel(state: State<'_, ServicesContainer>, profile_id: String) -> Result<(), String> {
    api::stop_tunnel(state.inner(), &profile_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn stop_all_tunnels(state: State<'_, ServicesContainer>) -> Result<(), String> {
    api::stop_all_tunnels(state.inner())
        .await
        // The count is for the CLI (it answers "how many tunnels were
        // stopped"); the GUI does not need it.
        .map(|_| ())
        .map_err(|e| e.to_string())
}
