//! `commands::api` 的行为测试。
//!
//! 这些函数是 Tauri IPC 与本地引擎 IPC 的唯一实现，所以必须独立于
//! Tauri 也能测。

use janus_ssh_lib::commands::api;
use janus_ssh_lib::domain::Behavior;
use janus_ssh_lib::engine;
use janus_ssh_lib::error::AppError;
use janus_ssh_lib::persistence::atomic_json_store::AtomicJsonStore;
use janus_ssh_lib::persistence::managed_pid_dao::{JsonManagedPIDDAO, ManagedPIDDAO};
use janus_ssh_lib::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use janus_ssh_lib::persistence::project_dao::{JsonProjectDAO, ProjectDAO};
use janus_ssh_lib::persistence::settings_dao::SettingsDAO;
use janus_ssh_lib::services::services_container::ServicesContainer;
use janus_ssh_lib::settings::AppSettings;
use janus_ssh_lib::ssh::ssh_process_manager::SshProcessManager;
use std::sync::Arc;
use uuid::Uuid;

async fn bootstrap() -> (
    tempfile::TempDir,
    janus_ssh_lib::services::services_container::ServicesContainer,
) {
    let dir = tempfile::tempdir().unwrap();
    let svc = engine::bootstrap(dir.path()).await.unwrap();
    (dir, svc)
}

#[tokio::test]
async fn create_then_list_profiles() {
    let (_dir, svc) = bootstrap().await;

    let created = api::create_profile(
        &svc,
        "alpha".into(),
        "example".into(),
        vec![],
        Behavior::default(),
        None,
    )
    .await
    .unwrap();

    assert_eq!(created.name, "alpha");
    let all = api::list_profiles(&svc).await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, created.id);
}

#[tokio::test]
async fn duplicate_profile_name_is_made_unique() {
    let (_dir, svc) = bootstrap().await;
    let created = api::create_profile(&svc, "alpha".into(), "example".into(), vec![], Behavior::default(), None)
        .await
        .unwrap();

    let copy = api::duplicate_profile(&svc, &created.id.to_string()).await.unwrap();
    assert_eq!(copy.name, "alpha Copy");
    assert_ne!(copy.id, created.id);
}

#[tokio::test]
async fn delete_profile_rejects_unknown_uuid() {
    let (_dir, svc) = bootstrap().await;
    let err = api::delete_profile(&svc, &Uuid::new_v4().to_string()).await.unwrap_err();
    assert!(matches!(err, janus_ssh_lib::error::AppError::ProfileNotFound { .. }));
}

#[tokio::test]
async fn duplicate_profile_rejects_malformed_id() {
    let (_dir, svc) = bootstrap().await;
    let err = api::duplicate_profile(&svc, "not-a-uuid").await.unwrap_err();
    assert!(matches!(err, janus_ssh_lib::error::AppError::Validation { .. }));
}

#[tokio::test]
async fn start_tunnel_on_disabled_profile_returns_none() {
    let (_dir, svc) = bootstrap().await;
    let mut behavior = Behavior::default();
    behavior.enabled = false;
    let created = api::create_profile(&svc, "off".into(), "example".into(), vec![], behavior, None)
        .await
        .unwrap();

    // TunnelService::start 对 disabled 的 profile 是静默跳过，
    // 所以这里返回 None 而不是报错。
    let tunnel = api::start_tunnel(&svc, &created.id.to_string()).await.unwrap();
    assert!(tunnel.is_none());
}

/// A settings store whose writes always fail.
struct FailingSettingsDAO;

#[async_trait::async_trait]
impl SettingsDAO for FailingSettingsDAO {
    async fn load(&self) -> Result<AppSettings, AppError> {
        Ok(AppSettings::default())
    }
    async fn save(&self, _settings: &AppSettings) -> Result<(), AppError> {
        Err(AppError::Io {
            path: "<settings>".into(),
            reason: "the disk is full".into(),
        })
    }
}

/// A settings update that could not be persisted must not be published.
///
/// The shared cache is what the reconnect service reads its backoff
/// policy from. A policy that was never written to disk must not be
/// published: the next engine start would silently roll it back, and
/// the user would be left with a policy that only exists until the app
/// is restarted.
#[tokio::test]
async fn a_settings_update_that_fails_to_persist_never_reaches_the_shared_cache() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let profile_dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store.clone()));
    let managed_pid_dao: Arc<dyn ManagedPIDDAO> = Arc::new(JsonManagedPIDDAO::new(store));
    let settings_dao: Arc<dyn SettingsDAO> = Arc::new(FailingSettingsDAO);
    let svc = ServicesContainer::bootstrap(
        profile_dao,
        settings_dao,
        managed_pid_dao,
        project_dao,
        Arc::new(SshProcessManager::new()),
    )
    .await
    .unwrap();

    // A policy the user configured.
    let mut settings = AppSettings::default();
    settings.tunnel.backoff_policy.initial_delay_ms = 1234;

    let err = api::update_settings(&svc, settings.clone())
        .await
        .expect_err("the write fails");
    assert!(matches!(err, AppError::Io { .. }), "got: {err:?}");

    // The shared cache still holds the old policy.
    let cached = svc.settings.read().await.clone();
    assert_eq!(
        cached.tunnel.backoff_policy.initial_delay_ms,
        AppSettings::default().tunnel.backoff_policy.initial_delay_ms,
        "the cache was not published"
    );
    // And so does the service itself.
    let held = svc.settings_service.read().await.get().await;
    assert_eq!(
        held.tunnel.backoff_policy.initial_delay_ms,
        AppSettings::default().tunnel.backoff_policy.initial_delay_ms,
        "the service kept the old settings"
    );
}
