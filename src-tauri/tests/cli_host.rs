//! `host` 子命令的行为测试。
//!
//! `host` 只读 `~/.ssh/config` —— 不碰引擎、不碰 JSON 文件（spec §7.3）。
//! 所以这里没有临时数据目录：读的就是本机的 ssh 配置。

use janus_ssh_lib::cli::{run, CliOutcome};

#[test]
fn the_host_commands_read_the_ssh_config() {
    // --- list：一张表 ---
    // 即使本机没有 ~/.ssh/config，那也是一个空列表，不是一个错误。
    let list = run_argv(&["host", "list"]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    assert!(list.stdout.contains("ALIAS"), "stdout: {}", list.stdout);
    assert!(
        list.stdout.contains("HOSTNAME"),
        "stdout: {}",
        list.stdout
    );

    // --- list --json：一个数组 ---
    let list = run_argv(&["host", "list", "--json"]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    let parsed: serde_json::Value = serde_json::from_str(list.stdout.trim()).unwrap();
    assert!(parsed.is_array(), "got: {}", list.stdout);
}

fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}
