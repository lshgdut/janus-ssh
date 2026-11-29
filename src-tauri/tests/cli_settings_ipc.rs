#![cfg(unix)]
//! `settings` 子命令走 IPC 的路径。
//!
//! 引擎在跑的时候，CLI 不碰 `settings.json` —— 它问引擎，引擎写文件。
//! 离线路径和 IPC 路径一旦漂移，只有这里能发现。
//!
//! 整个文件是 `#[cfg(unix)]`：`ipc::client` / `ipc::server` 只在 Unix 上存在
//! （Windows 的 TCP 传输还没实现）。

mod support;

use janus_ssh_lib::cli::run;
use janus_ssh_lib::settings::{AppSettings, Theme};
use support::{env_guard, Engine};

/// 引擎是唯一的写者 —— CLI 问它，它来写。
#[test]
fn the_cli_asks_the_engine_when_one_is_running() {
    let _guard = env_guard();
    let engine = Engine::start();

    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // --- 引擎启动时还没有 settings.json：它把默认值留在内存里 ---
    assert!(
        !engine.data_dir.path().join("settings.json").exists(),
        "the engine must not write the settings file on startup"
    );

    // --- show 走 IPC ---
    // 磁盘上放一份**不一样**的设置：引擎的内存副本才是权威，CLI 必须问引擎
    // 而不是读文件。读文件的话这里会打印 Light。
    let mut on_disk = AppSettings::default();
    on_disk.general.theme = Theme::Light;
    std::fs::write(
        engine.data_dir.path().join("settings.json"),
        serde_json::to_vec_pretty(&on_disk).unwrap(),
    )
    .unwrap();

    let show = run_argv(&["settings", "show"]);
    assert_eq!(show.exit_code, 0, "stderr: {}", show.stderr);
    assert!(
        show.stdout.contains("general.theme = System"),
        "the CLI must read the settings from the engine: stdout: {}",
        show.stdout
    );

    // --- set 走 IPC：引擎写文件，CLI 不碰 ---
    let set = run_argv(&["settings", "set", "general.theme=Dark"]);
    assert_eq!(set.exit_code, 0, "stderr: {}", set.stderr);

    let raw = std::fs::read_to_string(engine.data_dir.path().join("settings.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        written["general"]["theme"], "Dark",
        "the change must have reached the engine: {raw}"
    );

    // --- show 走 IPC：引擎的内存态已经变了 ---
    let show = run_argv(&["settings", "show"]);
    assert_eq!(show.exit_code, 0, "stderr: {}", show.stderr);
    assert!(
        show.stdout.contains("general.theme = Dark"),
        "stdout: {}",
        show.stdout
    );

    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// 引擎在跑，但它**拒绝了我们的握手** —— CLI 绝不能把这当成"没有引擎"。
#[test]
fn a_live_engine_that_rejects_our_token_keeps_its_registration() {
    let _guard = env_guard();
    let engine = Engine::start();

    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // CLI 手里的 endpoint 文件带着一个引擎不认的 token —— 引擎**在跑**，
    // 只是不认我们。
    engine.rewrite_endpoint(|e| e.token = "not-the-real-token".into());

    // --- CLI 拒绝写盘 ---
    let outcome = run_argv(&["settings", "set", "general.theme=Dark"]);
    assert_eq!(outcome.exit_code, 1, "stderr: {}", outcome.stderr);
    assert!(
        outcome.stderr.contains("refused the connection"),
        "stderr: {}",
        outcome.stderr
    );
    assert_eq!(outcome.kind.as_deref(), Some("InvalidToken"));
    assert!(
        !engine.data_dir.path().join("settings.json").exists(),
        "the CLI must not write the settings behind the engine's back"
    );

    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

fn run_argv(args: &[&str]) -> janus_ssh_lib::cli::CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}
