//! `projects.json` 的信封往返测试。

use janus_ssh_lib::domain::Project;
use janus_ssh_lib::persistence::atomic_json_store::AtomicJsonStore;
use janus_ssh_lib::persistence::project_dao::{JsonProjectDAO, ProjectDAO};
use uuid::Uuid;

fn sample_project(name: &str, order: i32) -> Project {
    Project {
        id: Uuid::new_v4(),
        name: name.into(),
        color: "blue".into(),
        description: None,
        order,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }
}

#[tokio::test]
async fn upsert_then_load_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProjectDAO::new(store);

    let project = sample_project("payments", 0);
    dao.upsert(&project).await.unwrap();

    let raw = tokio::fs::read(dir.path().join("projects.json")).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(json["version"], serde_json::json!(1));
    assert!(json["projects"].is_array());
    assert_eq!(json["projects"][0]["name"], "payments");
    assert!(
        json.get("id").is_none(),
        "project fields must not be flattened to top level"
    );

    let loaded = dao.load_all().await.unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id, project.id);
    assert_eq!(loaded[0].order, 0);
}

#[tokio::test]
async fn missing_file_yields_empty_list() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProjectDAO::new(store);
    assert!(dao.load_all().await.unwrap().is_empty());
}

#[tokio::test]
async fn save_all_replaces_the_whole_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProjectDAO::new(store);

    let a = sample_project("a", 0);
    let b = sample_project("b", 1);
    dao.upsert(&a).await.unwrap();
    dao.upsert(&b).await.unwrap();

    // 重排：b 在前，a 在后。
    dao.save_all(&[b.clone(), a.clone()]).await.unwrap();

    let loaded = dao.load_all().await.unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].id, b.id);
    assert_eq!(loaded[1].id, a.id);
}

#[tokio::test]
async fn exists_name_excludes_the_project_itself() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProjectDAO::new(store);

    let a = sample_project("a", 0);
    dao.upsert(&a).await.unwrap();

    assert!(dao.exists_name("a", None).await.unwrap());
    assert!(!dao.exists_name("a", Some(&a.id)).await.unwrap());
    assert!(!dao.exists_name("nope", None).await.unwrap());
}

#[tokio::test]
async fn delete_removes_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProjectDAO::new(store);

    let a = sample_project("a", 0);
    dao.upsert(&a).await.unwrap();
    dao.delete(&a.id).await.unwrap();
    assert!(dao.load_all().await.unwrap().is_empty());
}

#[tokio::test]
async fn newer_schema_version_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let body = serde_json::json!({ "version": 99, "projects": [] });
    tokio::fs::write(dir.path().join("projects.json"), body.to_string())
        .await
        .unwrap();

    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let dao = JsonProjectDAO::new(store);
    let err = dao.load_all().await.unwrap_err();
    assert!(
        matches!(
            err,
            janus_ssh_lib::error::AppError::SchemaVersionTooNew { found: 99, supported: 1 }
        ),
        "unexpected error: {err:?}"
    );
}
