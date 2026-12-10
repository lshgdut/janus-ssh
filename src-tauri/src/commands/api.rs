//! Transport-agnostic command bodies.
//!
//! The Tauri IPC handlers (`commands/*.rs`) and the local engine IPC server
//! (`ipc/server.rs`) both call these functions, so there is exactly one
//! implementation of every operation and no chance of the two drifting apart.
//!
//! Still inside the `commands` layer — the layering stays
//! `commands → services → DAOs` per ADR-0011.

use crate::domain::{
    Behavior, ConnectionTestResult, PortForward, Profile, ResolvedHostConfig, SshHost, Tunnel,
};
use crate::error::AppError;
use crate::services::services_container::ServicesContainer;
use crate::settings::AppSettings;
use uuid::Uuid;

fn parse_uuid(raw: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(raw).map_err(|e| AppError::Validation {
        issues: vec![format!("invalid uuid: {e}")],
    })
}

pub async fn list_profiles(svc: &ServicesContainer) -> Result<Vec<Profile>, AppError> {
    Ok(svc.profile_service.read().await.list().await)
}

pub async fn create_profile(
    svc: &ServicesContainer,
    name: String,
    ssh_host_alias: String,
    forwards: Vec<PortForward>,
    behavior: Behavior,
    project_id: Option<String>,
) -> Result<Profile, AppError> {
    let project_id: Option<Uuid> = project_id.as_deref().map(parse_uuid).transpose()?;
    svc.profile_service
        .write()
        .await
        .create(name, ssh_host_alias, forwards, behavior, project_id)
        .await
}

pub async fn update_profile(svc: &ServicesContainer, profile: Profile) -> Result<(), AppError> {
    svc.profile_service.write().await.update(profile).await
}

pub async fn delete_profile(svc: &ServicesContainer, id: &str) -> Result<(), AppError> {
    let uuid = parse_uuid(id)?;
    // `ProfileService::delete` is a blind delete: it drops whatever matches and
    // reports success even when nothing matched. A delete of a profile that
    // does not exist has to say so — otherwise the CLI would report "deleted"
    // for a mistyped id, and the GUI would too.
    {
        let profiles = svc.profile_service.read().await;
        if profiles.get(&uuid).await.is_none() {
            return Err(AppError::ProfileNotFound {
                id: uuid.to_string(),
            });
        }
    }
    svc.profile_service.write().await.delete(&uuid).await
}

pub async fn duplicate_profile(svc: &ServicesContainer, id: &str) -> Result<Profile, AppError> {
    let uuid = parse_uuid(id)?;
    svc.profile_service.write().await.duplicate(&uuid).await
}

pub async fn list_tunnels(svc: &ServicesContainer) -> Result<Vec<Tunnel>, AppError> {
    Ok(svc.tunnel_service.list().await)
}

/// Starts the tunnel and returns the resulting tunnel state.
///
/// Returns `Ok(None)` when the profile is disabled — `TunnelService::start`
/// silently skips disabled profiles, and the GUI relies on that behaviour.
pub async fn start_tunnel(
    svc: &ServicesContainer,
    profile_id: &str,
) -> Result<Option<Tunnel>, AppError> {
    let uuid = parse_uuid(profile_id)?;
    svc.tunnel_service.start(uuid).await?;
    Ok(svc.tunnel_service.get(&uuid).await)
}

pub async fn stop_tunnel(svc: &ServicesContainer, profile_id: &str) -> Result<(), AppError> {
    let uuid = parse_uuid(profile_id)?;
    svc.tunnel_service.stop(uuid).await
}

pub async fn stop_all_tunnels(svc: &ServicesContainer) -> Result<usize, AppError> {
    svc.tunnel_service.stop_all().await
}

pub async fn list_ssh_hosts(svc: &ServicesContainer) -> Result<Vec<SshHost>, AppError> {
    svc.ssh_config_service.load_hosts().await
}

pub async fn resolve_ssh_host(
    svc: &ServicesContainer,
    alias: &str,
) -> Result<ResolvedHostConfig, AppError> {
    svc.ssh_config_service.resolve_host(alias).await
}

pub async fn test_ssh_connection(
    svc: &ServicesContainer,
    alias: &str,
) -> Result<ConnectionTestResult, AppError> {
    svc.ssh_config_service.test_connection(alias).await
}

pub async fn get_settings(svc: &ServicesContainer) -> Result<AppSettings, AppError> {
    Ok(svc.settings_service.read().await.get().await)
}

pub async fn update_settings(svc: &ServicesContainer, settings: AppSettings) -> Result<(), AppError> {
    // The diff-then-write guard lives in the service; the explicit compare
    // here is the belt-and-braces check the Tauri command used to do.
    let current = svc.settings_service.read().await.get().await;
    if settings == current {
        return Ok(());
    }
    // The write comes **first**. The shared cache is what the reconnect
    // service reads its backoff policy from — and a policy that was never
    // persisted must not be published: the next engine start would
    // silently roll it back, and the user would be left with a policy
    // that only exists until the app is restarted.
    let persisted = settings.clone();
    svc.settings_service
        .write()
        .await
        .update(|s| {
            *s = persisted;
        })
        .await?;
    // The write succeeded — now the cache may be published.
    *svc.settings.write().await = settings;
    Ok(())
}
