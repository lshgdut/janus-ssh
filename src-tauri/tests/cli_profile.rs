//! `profile` 子命令的行为测试（退出码契约）。
//!
//! 所有断言放在同一个 `#[test]` 里：`JANUS_DATA_DIR` 是进程级环境变量，
//! 并行测试会互相污染。
//!
//! 这里没有引擎在跑（`run/` 下没有 endpoint 文件），所以走的是离线路径：
//! CLI 直接用 `ProfileService` 写 `profiles.json`。

use janus_ssh_lib::cli::{run, CliOutcome};
use std::io::IsTerminal;

fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}

#[test]
fn the_profile_commands_without_an_engine() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    // --- list：空目录 ---
    let list = run_argv(&["profile", "list"]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    assert!(list.stdout.contains("NAME"), "stdout: {}", list.stdout);

    // --- add ---
    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "demo",
        "--host",
        "localhost",
        "--forward",
        "8080:80",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    // --- list：有一个 profile 了 ---
    let list = run_argv(&["profile", "list"]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    assert!(list.stdout.contains("demo"), "stdout: {}", list.stdout);
    assert!(
        list.stdout.contains("127.0.0.1:8080:127.0.0.1:80"),
        "stdout: {}",
        list.stdout
    );

    // --- show ---
    let show = run_argv(&["profile", "show", "demo"]);
    assert_eq!(show.exit_code, 0, "stderr: {}", show.stderr);
    assert!(show.stdout.contains("name: demo"), "stdout: {}", show.stdout);
    assert!(show.stdout.contains("8080"), "stdout: {}", show.stdout);

    // --- 非法转发规格 → 用法错误（2）---
    let bad = run_argv(&[
        "profile",
        "add",
        "--name",
        "broken",
        "--host",
        "localhost",
        "--forward",
        "99999999:80",
    ]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
    assert!(
        bad.stderr.contains("invalid port"),
        "stderr: {}",
        bad.stderr
    );

    // --- 未知的 --set key → 用法错误（2）---
    let bad = run_argv(&[
        "profile",
        "add",
        "--name",
        "broken",
        "--host",
        "localhost",
        "--set",
        "nope=1",
    ]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
    assert!(bad.stderr.contains("unknown key"), "stderr: {}", bad.stderr);

    // --- edit 一个修改 flag 都没给 → 用法错误（2）---
    let bad = run_argv(&["profile", "edit", "demo"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
    assert!(
        bad.stderr.contains("nothing to change"),
        "stderr: {}",
        bad.stderr
    );

    // --- edit：改一个字段 ---
    let edited = run_argv(&[
        "profile",
        "edit",
        "demo",
        "--set",
        "behavior.auto_reconnect=false",
    ]);
    assert_eq!(edited.exit_code, 0, "stderr: {}", edited.stderr);
    let show = run_argv(&["profile", "show", "demo"]);
    assert!(
        show.stdout.contains("auto_reconnect: false"),
        "stdout: {}",
        show.stdout
    );

    // --- 移除一个不存在的转发 → 用法错误（2）---
    let bad = run_argv(&["profile", "edit", "demo", "--remove-forward", "9999"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);

    // --- duplicate ---
    let copy = run_argv(&["profile", "duplicate", "demo"]);
    assert_eq!(copy.exit_code, 0, "stderr: {}", copy.stderr);
    let list = run_argv(&["profile", "list"]);
    assert!(
        list.stdout.contains("demo Copy"),
        "stdout: {}",
        list.stdout
    );

    // --- rm 没有 --yes ---
    // 测试进程通常没有终端（stdin 不是 TTY）→ 用法错误（2）。但如果有人
    // 在交互式终端里跑 `cargo test`，stdin 就是终端，CLI 会等着读一行
    // 输入 —— 那会把敲进来的东西吃掉。所以这条断言只在没有终端时跑。
    if !std::io::stdin().is_terminal() {
        let bad = run_argv(&["profile", "rm", "demo"]);
        assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
        assert!(bad.stderr.contains("--yes"), "stderr: {}", bad.stderr);
    }

    // --- rm --yes → 成功（0）---
    let removed = run_argv(&["profile", "rm", "demo", "--yes"]);
    assert_eq!(removed.exit_code, 0, "stderr: {}", removed.stderr);
    let list = run_argv(&["profile", "list"]);
    assert!(!list.stdout.contains("demo\n"), "stdout: {}", list.stdout);

    // --- 找不到的 target → 运行时错误（1）---
    let missing = run_argv(&["profile", "show", "nope"]);
    assert_eq!(missing.exit_code, 1, "stderr: {}", missing.stderr);
    assert!(missing.stderr.contains("not found"), "stderr: {}", missing.stderr);

    // --- --json：成功时 stdout 是 JSON ---
    let added = run_argv(&[
        "profile",
        "add",
        "--name",
        "json-demo",
        "--host",
        "localhost",
        "--forward",
        "5432:5432",
        "--json",
    ]);
    assert_eq!(added.exit_code, 0, "stderr: {}", added.stderr);
    let parsed: serde_json::Value = serde_json::from_str(added.stdout.trim()).unwrap();
    assert_eq!(parsed["name"], "json-demo");
    assert_eq!(parsed["forwards"][0]["local_port"], 5432);

    // --- --json：语义错误也走 JSON（退出码 2，不是 1）---
    let bad = run_argv(&[
        "profile",
        "add",
        "--name",
        "json-broken",
        "--host",
        "localhost",
        "--forward",
        "8080:80:90:100:110",
        "--json",
    ]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
    let parsed: serde_json::Value = serde_json::from_str(bad.stderr.trim()).unwrap();
    assert_eq!(parsed["error"]["kind"], "Validation");
    assert!(
        parsed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("invalid forward spec"),
        "stderr: {}",
        bad.stderr
    );

    // --- 用法错误的 kind 必须一致 ---
    // "转发规格写错了"和"忘了 --yes"是同一类错误：脚本只看 kind 就够，
    // 不该去解析散文（spec §6.6）。
    let bad_forward = run_argv(&[
        "profile",
        "add",
        "--name",
        "broken",
        "--host",
        "localhost",
        "--forward",
        "bad",
    ]);
    assert_eq!(bad_forward.exit_code, 2, "stderr: {}", bad_forward.stderr);
    assert_eq!(bad_forward.kind.as_deref(), Some("Validation"));

    if !std::io::stdin().is_terminal() {
        let bad_rm = run_argv(&["profile", "rm", "demo"]);
        assert_eq!(bad_rm.exit_code, 2, "stderr: {}", bad_rm.stderr);
        assert_eq!(bad_rm.kind.as_deref(), Some("Validation"));
        assert_eq!(
            bad_rm.kind, bad_forward.kind,
            "one class of error, one spelling of its kind"
        );
    }

    std::env::remove_var("JANUS_DATA_DIR");
}
