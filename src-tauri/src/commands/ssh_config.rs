use crate::commands::api;
use crate::domain::{ConnectionTestResult, ResolvedHostConfig, SshHost};
use crate::services::services_container::ServicesContainer;
use tauri::State;

#[tauri::command]
pub async fn list_ssh_hosts(state: State<'_, ServicesContainer>) -> Result<Vec<SshHost>, String> {
    api::list_ssh_hosts(state.inner())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn resolve_ssh_host(state: State<'_, ServicesContainer>, alias: String) -> Result<ResolvedHostConfig, String> {
    api::resolve_ssh_host(state.inner(), &alias)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn test_ssh_connection(state: State<'_, ServicesContainer>, alias: String) -> Result<ConnectionTestResult, String> {
    api::test_ssh_connection(state.inner(), &alias)
        .await
        .map_err(|e| e.to_string())
}
