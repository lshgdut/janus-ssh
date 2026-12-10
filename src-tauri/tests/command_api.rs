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

/// A copy may not inherit a `project_id` that names no project.
///
/// The copy takes the original's `project_id` verbatim, so a dangling id
/// propagates — and the copy is then a profile that shows up as "ungrouped"
/// and can never be unbound by deleting the project. `create_profile` and
/// `update_profile` already refuse such an id; this is the third door.
#[tokio::test]
async fn duplicate_profile_rejects_an_unknown_project() {
    let (_dir, svc) = bootstrap().await;
    let mut profile = api::create_profile(
        &svc,
        "alpha".into(),
        "example".into(),
        vec![],
        Behavior::default(),
        None,
    )
    .await
    .unwrap();

    // A dangling `project_id`, written the way a hand-edited file or crash
    // residue would leave one: through the service, which does not validate
    // it (`api::update_profile` does, and would refuse to write it).
    profile.project_id = Some(Uuid::new_v4());
    svc.profile_service
        .write()
        .await
        .update(profile.clone())
        .await
        .unwrap();

    let err = api::duplicate_profile(&svc, &profile.id.to_string())
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::ProjectNotFound { .. }), "got: {err:?}");
    // The copy was not written.
    assert_eq!(api::list_profiles(&svc).await.unwrap().len(), 1);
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

#[tokio::test]
async fn projects_round_trip_through_the_command_layer() {
    let (_dir, svc) = bootstrap().await;

    let a = api::create_project(&svc, "payments".into(), "blue".into(), Some("prod".into()))
        .await
        .unwrap();
    let b = api::create_project(&svc, "data".into(), "green".into(), None)
        .await
        .unwrap();

    let all = api::list_projects(&svc).await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id, a.id);
    assert_eq!(all[0].description.as_deref(), Some("prod"));

    // 重排
    api::reorder_projects(&svc, vec![b.id.to_string(), a.id.to_string()])
        .await
        .unwrap();
    let all = api::list_projects(&svc).await.unwrap();
    assert_eq!(all[0].id, b.id);

    // 删掉一个
    api::delete_project(&svc, &a.id.to_string()).await.unwrap();
    assert_eq!(api::list_projects(&svc).await.unwrap().len(), 1);
}

#[tokio::test]
async fn assign_profiles_moves_a_profile_into_a_project() {
    let (_dir, svc) = bootstrap().await;
    let project = api::create_project(&svc, "payments".into(), "blue".into(), None)
        .await
        .unwrap();
    let profile = api::create_profile(
        &svc,
        "alpha".into(),
        "example".into(),
        vec![],
        Behavior::default(),
        Some(project.id.to_string()),
    )
    .await
    .unwrap();
    assert_eq!(profile.project_id, Some(project.id));

    // 移出项目 —— 命令层把「真的移动了几个」带回来。
    let moved = api::assign_profiles(&svc, None, vec![profile.id.to_string()])
        .await
        .unwrap();
    assert_eq!(moved, 1);
    let all = api::list_profiles(&svc).await.unwrap();
    assert_eq!(all[0].project_id, None);

    // 再移一次：它已经在组外了，一个都没动。
    let moved = api::assign_profiles(&svc, None, vec![profile.id.to_string()])
        .await
        .unwrap();
    assert_eq!(moved, 0);
}

#[tokio::test]
async fn start_project_only_touches_the_profiles_of_that_project() {
    let (_dir, svc) = bootstrap().await;
    let project = api::create_project(&svc, "payments".into(), "blue".into(), None)
        .await
        .unwrap();
    let other = api::create_project(&svc, "data".into(), "green".into(), None)
        .await
        .unwrap();

    // 两个 profile 都禁用 —— 这样不需要真的起 ssh，也能验证「只碰组内」。
    let mut disabled = Behavior::default();
    disabled.enabled = false;
    let mine = api::create_profile(
        &svc,
        "mine".into(),
        "example".into(),
        vec![],
        disabled.clone(),
        Some(project.id.to_string()),
    )
    .await
    .unwrap();
    let theirs = api::create_profile(
        &svc,
        "theirs".into(),
        "example".into(),
        vec![],
        disabled,
        Some(other.id.to_string()),
    )
    .await
    .unwrap();

    let report = api::start_project(&svc, &project.id.to_string()).await.unwrap();
    assert_eq!(report.skipped, vec!["mine".to_string()]);
    assert!(report.changed.is_empty());
    assert!(report.failed.is_empty());
    // 另一个项目的 profile 不在报告里。
    assert!(!report.skipped.contains(&"theirs".to_string()));
    assert!(svc.tunnel_service.get(&theirs.id).await.is_none());
    assert!(svc.tunnel_service.get(&mine.id).await.is_none());
}

/// A project that does not exist is an error, not an empty batch.
///
/// If the check were dropped, `start_project` on a deleted project would
/// return a *successful* empty report and the frontend would say
/// "started 0 tunnels" instead of reporting the failure.
#[tokio::test]
async fn start_and_stop_project_reject_an_unknown_project() {
    let (_dir, svc) = bootstrap().await;
    let missing = Uuid::new_v4().to_string();
    assert!(matches!(
        api::start_project(&svc, &missing).await.unwrap_err(),
        AppError::ProjectNotFound { .. }
    ));
    assert!(matches!(
        api::stop_project(&svc, &missing).await.unwrap_err(),
        AppError::ProjectNotFound { .. }
    ));
}

/// `stop_project` on a project whose members are all disabled reports them
/// as skipped — the same shape as the start path, and it still only
/// touches the profiles of *that* project.
#[tokio::test]
async fn stop_project_only_touches_the_profiles_of_that_project() {
    let (_dir, svc) = bootstrap().await;
    let project = api::create_project(&svc, "payments".into(), "blue".into(), None)
        .await
        .unwrap();
    let other = api::create_project(&svc, "data".into(), "green".into(), None)
        .await
        .unwrap();

    // 两个 profile 都禁用 —— 没有真的隧道在跑，停止就是「没什么可停」。
    let mut disabled = Behavior::default();
    disabled.enabled = false;
    let mine = api::create_profile(
        &svc,
        "mine".into(),
        "example".into(),
        vec![],
        disabled.clone(),
        Some(project.id.to_string()),
    )
    .await
    .unwrap();
    let theirs = api::create_profile(
        &svc,
        "theirs".into(),
        "example".into(),
        vec![],
        disabled,
        Some(other.id.to_string()),
    )
    .await
    .unwrap();

    let report = api::stop_project(&svc, &project.id.to_string()).await.unwrap();
    assert_eq!(report.skipped, vec!["mine".to_string()]);
    assert!(report.changed.is_empty());
    assert!(report.failed.is_empty());
    // 另一个项目的 profile 不在报告里。
    assert!(!report.skipped.contains(&"theirs".to_string()));
    assert!(svc.tunnel_service.get(&theirs.id).await.is_none());
    assert!(svc.tunnel_service.get(&mine.id).await.is_none());
}

#[tokio::test]
async fn project_commands_reject_malformed_ids() {
    let (_dir, svc) = bootstrap().await;
    assert!(matches!(
        api::delete_project(&svc, "not-a-uuid").await.unwrap_err(),
        AppError::Validation { .. }
    ));
    assert!(matches!(
        api::assign_profiles(&svc, Some("not-a-uuid".into()), vec![]).await.unwrap_err(),
        AppError::Validation { .. }
    ));
}

/// A profile may not be created against a project that does not exist.
///
/// Otherwise the profile carries a dangling `project_id`: it shows up as
/// "ungrouped" in the UI and can never be unbound by deleting the project.
#[tokio::test]
async fn create_profile_rejects_an_unknown_project() {
    let (_dir, svc) = bootstrap().await;
    let unknown = Uuid::new_v4();
    let err = api::create_profile(
        &svc,
        "alpha".into(),
        "example".into(),
        vec![],
        Behavior::default(),
        Some(unknown.to_string()),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AppError::ProjectNotFound { .. }), "got: {err:?}");
    assert!(api::list_profiles(&svc).await.unwrap().is_empty());
}

/// The same check on the update path — the client sends the whole profile.
#[tokio::test]
async fn update_profile_rejects_an_unknown_project() {
    let (_dir, svc) = bootstrap().await;
    let mut profile = api::create_profile(
        &svc,
        "alpha".into(),
        "example".into(),
        vec![],
        Behavior::default(),
        None,
    )
    .await
    .unwrap();

    profile.project_id = Some(Uuid::new_v4());
    let err = api::update_profile(&svc, profile.clone()).await.unwrap_err();
    assert!(matches!(err, AppError::ProjectNotFound { .. }), "got: {err:?}");

    // The write did not happen — the profile is still ungrouped.
    let all = api::list_profiles(&svc).await.unwrap();
    assert_eq!(all[0].project_id, None);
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
