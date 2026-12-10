//! 最小冒烟测试 —— 证明 crate 能被集成测试链接并跑起来。
//!
//! CI 的 `cargo test --locked --no-default-features` 会跑这个文件；
//! 在此之前 `cargo test` 是完全空转的（零个测试）。

use janus_ssh_lib::domain::Behavior;

#[test]
fn behavior_default_is_enabled_with_reconnect() {
    let b = Behavior::default();
    assert!(b.enabled);
    assert!(b.auto_reconnect);
    assert!(!b.auto_start);
}

#[test]
fn profile_serializes_with_snake_case_keys() {
    let profile = janus_ssh_lib::domain::Profile {
        id: uuid::Uuid::new_v4(),
        name: "demo".into(),
        ssh_host_alias: "example".into(),
        forwards: vec![],
        behavior: Behavior::default(),
        project_id: None,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    };
    let json = serde_json::to_value(&profile).unwrap();
    assert!(json.get("ssh_host_alias").is_some());
    assert!(json.get("sshHostAlias").is_none());
}
