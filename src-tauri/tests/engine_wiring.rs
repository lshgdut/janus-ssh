//! `engine::bootstrap` 的接线测试。
//!
//! 这是整个应用唯一的引擎装配点 —— GUI、无头守护进程、CLI 都调它。
//! 如果它把 DAO 装到了别的目录，CLI 就会读写另一个文件。

use janus_ssh_lib::domain::{Behavior, Profile};
use janus_ssh_lib::engine;
// `services.profile_dao` 是 `Arc<dyn ProfileDAO>` —— trait object 的方法
// 直接在类型上解析，不需要把 `ProfileDAO` trait 引进作用域。

fn sample_profile(name: &str) -> Profile {
    Profile {
        id: uuid::Uuid::new_v4(),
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
async fn bootstrap_writes_into_the_given_directory() {
    let dir = tempfile::tempdir().unwrap();

    let services = engine::bootstrap(dir.path()).await.unwrap();

    // 通过 DAO 写一个 profile，落盘位置必须是给定目录。
    services
        .profile_dao
        .upsert(&sample_profile("alpha"))
        .await
        .unwrap();

    assert!(
        dir.path().join("profiles.json").exists(),
        "profile must land in the bootstrapped directory"
    );
}

#[tokio::test]
async fn bootstrap_reads_back_what_it_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let profile = sample_profile("beta");

    let services = engine::bootstrap(dir.path()).await.unwrap();
    services.profile_dao.upsert(&profile).await.unwrap();

    // 同一个目录重新 bootstrap —— 必须能读回刚才写的 profile。
    let reopened = engine::bootstrap(dir.path()).await.unwrap();
    let loaded = reopened.profile_dao.load_all().await.unwrap();

    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id, profile.id);
    assert_eq!(loaded[0].name, "beta");
}
