//! 数据目录解析测试。
//!
//! 关键约束：GUI、守护进程、CLI 三者算出的路径必须完全一致，
//! 否则 CLI 会读写到另一个文件里。

use janus_ssh_lib::app_paths::{app_data_dir, resolve_data_dir, run_dir, DATA_DIR_ENV, IDENTIFIER};

#[test]
fn identifier_matches_tauri_conf() {
    // 必须与 src-tauri/tauri.conf.json 的 identifier 一致
    assert_eq!(IDENTIFIER, "top.lshgdut.janus-ssh");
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
fn run_dir_is_under_data_dir() {
    assert_eq!(run_dir(), app_data_dir().join("run"));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_path_matches_tauri_resolution() {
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
