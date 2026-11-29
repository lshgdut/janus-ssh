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

/// 一个 SSH config 不可能定义的 alias —— 用来测"alias 不存在"。
///
/// 名字里带着一串随机字符：它不会撞上任何真实机器的 config。
const NO_SUCH_ALIAS: &str = "janus-ssh-no-such-alias-4f2a9c";

/// 这台机器的 SSH config —— 没有就是 `None`。
///
/// `host` 读的是本机的配置，所以"这个 alias 不在配置里"和"这台机器
/// 压根没有配置"是两回事，测试要分开说。
fn ssh_config() -> Option<std::path::PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let path = std::path::PathBuf::from(home).join(".ssh/config");
    path.is_file().then_some(path)
}

#[test]
fn an_alias_that_the_config_does_not_define_is_its_own_error() {
    // "这个 alias 不存在"和"这个 host 不可达"是两回事：拼错的 alias
    // 以前会走到 ssh 那里变成 "Could not resolve hostname"，然后被当成
    // "不可达"报出来 —— 脚本分不出自己拼错了还是机器真的挂了。
    let outcome = run_argv(&["host", "test", NO_SUCH_ALIAS]);
    assert_eq!(outcome.exit_code, 1, "stderr: {}", outcome.stderr);

    match ssh_config() {
        // 有配置：这个名字就是不在里面。
        Some(_) => {
            assert!(
                outcome.stderr.contains("unknown host alias"),
                "stderr: {}",
                outcome.stderr
            );
            assert!(
                !outcome.stderr.contains("unreachable"),
                "stderr: {}",
                outcome.stderr
            );
            assert_eq!(outcome.kind.as_deref(), Some("SshHostUnknown"));
        }
        // 没有配置：没有东西可比对，答案不能是"你拼错了"。
        None => {
            assert!(
                outcome.stderr.contains("no SSH config"),
                "stderr: {}",
                outcome.stderr
            );
            assert_eq!(outcome.kind.as_deref(), Some("SshConfigMissing"));
        }
    }
}

#[test]
fn an_unknown_alias_is_reported_as_json_too() {
    let outcome = run_argv(&["host", "test", NO_SUCH_ALIAS, "--json"]);
    assert_eq!(outcome.exit_code, 1, "stderr: {}", outcome.stderr);
    let parsed: serde_json::Value = serde_json::from_str(outcome.stderr.trim()).unwrap();
    let kind = parsed["error"]["kind"].as_str().unwrap();
    assert!(
        kind == "SshHostUnknown" || kind == "SshConfigMissing",
        "kind: {kind}"
    );
    assert!(
        parsed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown host alias")
            || parsed["error"]["message"]
                .as_str()
                .unwrap()
                .contains("no SSH config"),
        "stderr: {}",
        outcome.stderr
    );
}

fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}
