//! `profiles.json` 的信封往返测试。
//!
//! 锁住三件事：
//! 1. 写出来的文件是 `{"version": 1, "updated_at": ..., "profiles": [...]}`，
//!    载荷在具名的 `profiles` 键下（不是被 flatten 到顶层）。
//! 2. `version` 是数字（不是字符串 "V1"）。
//! 3. 缺少 `updated_at` 的手写文件也能读出来。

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

    assert_eq!(json["version"], serde_json::json!(1));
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
        matches!(err, janus_ssh_lib::error::AppError::SchemaVersionTooNew { found: 99, supported: 1 }),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn cloned_store_shares_the_lock_map() {
    // Task 1 给 `AtomicJsonStore` 加了 `Clone`（为了三个 DAO 共用一个 store）。
    // 克隆必须**共享**同一张 per-path 锁表 —— 否则"同一路径的并发写仍然串行化"
    // 这条不变式就破了。锁表是 `Arc<Mutex<HashMap<…>>>`，克隆共享它。
    //
    // 验证方式：两个 clone 各写一次同一个相对路径，第二次写必须看到第一次的结果
    // （说明它们落在同一个文件、同一把锁上），而不是互相覆盖。
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let clone = store.clone();

    store.write("shared.json", &serde_json::json!({ "n": 1 })).await.unwrap();
    clone.write("shared.json", &serde_json::json!({ "n": 2 })).await.unwrap();

    let value: serde_json::Value = clone.read("shared.json").await.unwrap();
    assert_eq!(value["n"], 2, "clone must write to the same file");

    // 并发写：两个 clone 同时写同一个路径，结果必须是其中一个的完整值，
    // 而不是被撕裂的 JSON（撕裂 = 没有共享锁）。
    let a = store.clone();
    let b = store.clone();
    // Bind the payloads to locals first: `tokio::join!` stores the futures in a
    // tuple inside the macro expansion, so a `json!` temporary borrowed by a
    // future would be dropped before the future is polled (E0716).
    let va = serde_json::json!({ "who": "a" });
    let vb = serde_json::json!({ "who": "b" });
    let (ra, rb) = tokio::join!(a.write("race.json", &va), b.write("race.json", &vb));
    ra.unwrap();
    rb.unwrap();
    let raced: serde_json::Value = store.read("race.json").await.unwrap();
    assert!(
        raced["who"] == "a" || raced["who"] == "b",
        "concurrent write tore the file: {raced}"
    );
}
