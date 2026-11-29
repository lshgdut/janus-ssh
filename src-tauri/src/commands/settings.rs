use crate::commands::api;
use crate::services::services_container::ServicesContainer;
use crate::settings::AppSettings;
use tauri::State;

#[tauri::command]
pub async fn get_settings(state: State<'_, ServicesContainer>) -> Result<AppSettings, String> {
    api::get_settings(state.inner())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_settings(state: State<'_, ServicesContainer>, settings: AppSettings) -> Result<(), String> {
    api::update_settings(state.inner(), settings)
        .await
        .map_err(|e| e.to_string())
}
