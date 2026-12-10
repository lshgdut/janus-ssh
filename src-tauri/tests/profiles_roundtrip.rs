//! `profiles.json` 的信封往返测试。
//!
//! 锁住四件事：
//! 1. 写出来的文件是 `{"version": 2, "updated_at": ..., "profiles": [...]}`，
//!    载荷在具名的 `profiles` 键下（不是被 flatten 到顶层）。
//! 2. `version` 是数字（不是字符串 "V1"）。
//! 3. 缺少 `updated_at` 的手写文件也能读出来。
//! 4. 比当前更旧/更新的 `version` 会被明确拒绝，而不是被误读。
//! 5. V1 的老文件通过迁移链读出来（`project_id` 补成 `None`）。

use janus_ssh_lib::domain::{Behavior, Profile};
use janus_ssh_lib::persistence::atomic_json_store::AtomicJsonStore;
use janus_ssh_lib::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use uuid::Uuid;

fn sample_profile(name: &str) -> Profile {
    Profile {
        id: Uuid::new_v4(),
        name: name.into(),
        ssh_host_alias: "example".into(),
        forwards: vec![],
        behavior: Behavior::default(),
        project_id: None,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }
}

#[tokio::test]
async fn upsert_then_load_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProfileDAO::new(store);

    let profile = sample_profile("alpha");
    dao.upsert(&profile).await.unwrap();

    let raw = tokio::fs::read(dir.path().join("profiles.json")).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&raw).unwrap();

    assert_eq!(json["version"], serde_json::json!(2));
    assert!(json["profiles"].is_array());
    assert_eq!(json["profiles"][0]["name"], "alpha");
    // 载荷必须在具名的 key 下，不能被 flatten 到顶层
    assert!(json.get("id").is_none(), "profile fields must not be flattened to top level");

    let loaded = dao.load_all().await.unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id, profile.id);
    assert_eq!(loaded[0].name, "alpha");
}

#[tokio::test]
async fn missing_file_yields_empty_list() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProfileDAO::new(store);
    assert!(dao.load_all().await.unwrap().is_empty());
}

#[tokio::test]
async fn envelope_without_updated_at_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let profile = sample_profile("beta");
    let body = serde_json::json!({
        "version": 1,
        "profiles": [{
            "id": profile.id.to_string(),
            "name": "beta",
            "ssh_host_alias": "example",
            "forwards": [],
            "behavior": { "enabled": true, "auto_reconnect": true, "auto_start": false },
            "created_at": profile.created_at.to_rfc3339(),
            "updated_at": profile.updated_at.to_rfc3339(),
        }]
    });
    tokio::fs::write(dir.path().join("profiles.json"), body.to_string()).await.unwrap();

    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProfileDAO::new(store);
    let loaded = dao.load_all().await.unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].name, "beta");
}

#[tokio::test]
async fn newer_schema_version_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let body = serde_json::json!({ "version": 99, "profiles": [] });
    tokio::fs::write(dir.path().join("profiles.json"), body.to_string()).await.unwrap();

    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProfileDAO::new(store);
    let err = dao.load_all().await.unwrap_err();
    assert!(
        matches!(err, janus_ssh_lib::error::AppError::SchemaVersionTooNew { found: 99, supported: 2 }),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn older_schema_version_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let body = serde_json::json!({ "version": 0, "profiles": [] });
    tokio::fs::write(dir.path().join("profiles.json"), body.to_string()).await.unwrap();

    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProfileDAO::new(store);
    let err = dao.load_all().await.unwrap_err();
    assert!(
        matches!(err, janus_ssh_lib::error::AppError::SchemaVersionTooOld { found: 0, supported: 2 }),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn a_v1_file_loads_and_migrates() {
    let dir = tempfile::tempdir().unwrap();
    let profile = sample_profile("legacy");
    // V1 的文件里没有 project_id 这个键。
    let body = serde_json::json!({
        "version": 1,
        "profiles": [{
            "id": profile.id.to_string(),
            "name": "legacy",
            "ssh_host_alias": "example",
            "forwards": [],
            "behavior": { "enabled": true, "auto_reconnect": true, "auto_start": false },
            "created_at": profile.created_at.to_rfc3339(),
            "updated_at": profile.updated_at.to_rfc3339(),
        }]
    });
    tokio::fs::write(dir.path().join("profiles.json"), body.to_string())
        .await
        .unwrap();

    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProfileDAO::new(store);
    let loaded = dao.load_all().await.unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].project_id, None);
}
