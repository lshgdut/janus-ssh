use crate::commands::api;
use crate::domain::{Project, RunReport};
use crate::services::services_container::ServicesContainer;
use tauri::State;

/// Tauri command: list all projects.
#[tauri::command]
pub async fn list_projects(state: State<'_, ServicesContainer>) -> Result<Vec<Project>, String> {
    api::list_projects(state.inner())
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: create a new project.
#[tauri::command]
pub async fn create_project(
    state: State<'_, ServicesContainer>,
    name: String,
    color: String,
    description: Option<String>,
) -> Result<Project, String> {
    api::create_project(state.inner(), name, color, description)
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: update an existing project.
#[tauri::command]
pub async fn update_project(state: State<'_, ServicesContainer>, project: Project) -> Result<(), String> {
    api::update_project(state.inner(), project)
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: delete a project — its profiles go back to "ungrouped".
#[tauri::command]
pub async fn delete_project(state: State<'_, ServicesContainer>, id: String) -> Result<(), String> {
    api::delete_project(state.inner(), &id)
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: put the projects in a new order.
#[tauri::command]
pub async fn reorder_projects(
    state: State<'_, ServicesContainer>,
    ordered_ids: Vec<String>,
) -> Result<(), String> {
    api::reorder_projects(state.inner(), ordered_ids)
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: move profiles into a project (`None` takes them out).
///
/// Answers how many profiles were **actually** moved — a profile that is
/// already in the target project is skipped. The frontend ignores the payload.
#[tauri::command]
pub async fn assign_profiles(
    state: State<'_, ServicesContainer>,
    project_id: Option<String>,
    profile_ids: Vec<String>,
) -> Result<usize, String> {
    api::assign_profiles(state.inner(), project_id, profile_ids)
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: start every tunnel of a project.
#[tauri::command]
pub async fn start_project(
    state: State<'_, ServicesContainer>,
    project_id: String,
) -> Result<RunReport, String> {
    api::start_project(state.inner(), &project_id)
        .await
        .map_err(|e| e.to_string())
}

/// Tauri command: stop every tunnel of a project.
#[tauri::command]
pub async fn stop_project(
    state: State<'_, ServicesContainer>,
    project_id: String,
) -> Result<RunReport, String> {
    api::stop_project(state.inner(), &project_id)
        .await
        .map_err(|e| e.to_string())
}
