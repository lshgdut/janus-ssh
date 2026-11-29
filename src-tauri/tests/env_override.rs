//! `JANUS_DATA_DIR` override 的端到端测试。
//!
//! 这个文件**故意只有一个测试**，而且单独一个测试二进制 —— 它要改进程级的
//! 环境变量。放在 `tests/app_paths.rs` 里的话，并行运行的其它用例会看到
//! 这个变量（env 是进程级的），产生假失败。
//!
//! `src/app_paths.rs` 里的单元测试只覆盖解析逻辑（用接缝注入 lookup，不碰
//! 进程环境）；这里覆盖的是"环境变量真的被读到了"这一段接线。

use janus_ssh_lib::app_paths::{app_data_dir, DATA_DIR_ENV};

#[test]
fn env_override_replaces_the_default_data_dir() {
    let dir = tempfile::tempdir().unwrap();
    let expected = dir.path().to_path_buf();

    let previous = std::env::var_os(DATA_DIR_ENV);
    // `set_var` 在 edition 2021 上仍是安全函数；edition 2024 把它改成 unsafe，
    // 届时编译器会在这里报出来（这是有意的 —— 提醒我们届时改写这个测试）。
    std::env::set_var(DATA_DIR_ENV, &expected);

    let resolved = app_data_dir();

    match previous {
        Some(old) => std::env::set_var(DATA_DIR_ENV, old),
        None => std::env::remove_var(DATA_DIR_ENV),
    }

    assert_eq!(
        resolved, expected,
        "JANUS_DATA_DIR must override the default data directory"
    );
}
