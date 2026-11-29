//! `commands::api` 的行为测试。
//!
//! 这些函数是 Tauri IPC 与本地引擎 IPC 的唯一实现，所以必须独立于
//! Tauri 也能测。

use janus_ssh_lib::commands::api;
use janus_ssh_lib::domain::Behavior;
use janus_ssh_lib::engine;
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
    let created = api::create_profile(&svc, "alpha".into(), "example".into(), vec![], Behavior::default())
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
    let created = api::create_profile(&svc, "off".into(), "example".into(), vec![], behavior)
        .await
        .unwrap();

    // TunnelService::start 对 disabled 的 profile 是静默跳过，
    // 所以这里返回 None 而不是报错。
    let tunnel = api::start_tunnel(&svc, &created.id.to_string()).await.unwrap();
    assert!(tunnel.is_none());
}
