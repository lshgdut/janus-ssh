//! 数据目录解析测试。
//!
//! 关键约束：GUI、守护进程、CLI 三者算出的路径必须完全一致，
//! 否则 CLI 会读写到另一个文件里。

use janus_ssh_lib::app_paths::{app_data_dir, resolve_data_dir, run_dir, DATA_DIR_ENV, IDENTIFIER};

#[test]
fn identifier_matches_tauri_conf() {
    // 这个测试必须真的去读 tauri.conf.json —— 拿常量跟源码里的字面量比
    // 没有任何意义（两份会一起漂移，测试照样绿）。
    let conf = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
    let raw = std::fs::read_to_string(&conf)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", conf.display()));
    let json: serde_json::Value =
        serde_json::from_str(&raw).expect("tauri.conf.json is not valid JSON");
    assert_eq!(
        json["identifier"].as_str(),
        Some(IDENTIFIER),
        "app_paths::IDENTIFIER must match tauri.conf.json's identifier — \
         changing it relocates every user's data"
    );
}

#[test]
fn override_dir_is_used_verbatim() {
    let base = std::path::PathBuf::from("/base");
    assert_eq!(
        resolve_data_dir(Some("/override"), &base),
        std::path::PathBuf::from("/override")
    );
}

#[test]
fn without_override_the_identifier_is_appended() {
    let base = std::path::PathBuf::from("/base");
    assert_eq!(
        resolve_data_dir(None, &base),
        std::path::PathBuf::from("/base/top.lshgdut.janus-ssh")
    );
}

#[test]
fn empty_override_is_treated_as_unset() {
    // 空 PathBuf 在 Rust 里意味着"当前目录" —— 是个陷阱，必须当成"没设置"。
    let base = std::path::PathBuf::from("/base");
    assert_eq!(
        resolve_data_dir(Some(""), &base),
        std::path::PathBuf::from("/base/top.lshgdut.janus-ssh")
    );
}

#[test]
fn run_dir_is_under_data_dir() {
    assert_eq!(run_dir(), app_data_dir().join("run"));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_path_matches_tauri_resolution() {
    // `JANUS_DATA_DIR` 会覆盖整个解析 —— 这条测试断言的是**默认**路径，
    // 所以在 override 生效时没有意义（env 是进程级的，测试并行）。
    if std::env::var_os(DATA_DIR_ENV).is_some() {
        return;
    }
    // Tauri v2 的 app_data_dir() 在 macOS 上是
    // ~/Library/Application Support/<identifier>
    let home = std::env::var("HOME").unwrap();
    let expected = std::path::PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join(IDENTIFIER);
    assert_eq!(app_data_dir(), expected);
}

#[test]
fn data_dir_env_name_is_stable() {
    assert_eq!(DATA_DIR_ENV, "JANUS_DATA_DIR");
}
