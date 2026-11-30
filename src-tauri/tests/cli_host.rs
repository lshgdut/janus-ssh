//! `host` 子命令的行为测试。
//!
//! `host` 只读 `~/.ssh/config` —— 不碰引擎、不碰 JSON 文件（spec §7.3）。
//!
//! 这个文件**故意单独一个测试二进制** —— 它要改进程级的 `HOME`。跟别的
//! 测试文件放在一起的话，并行运行的其它用例会看到这个 `HOME`（env 是
//! 进程级的），产生假失败。跟 `tests/cli_host_config.rs`、
//! `tests/env_override.rs` 是同一个理由。
//!
//! `SshConfigService::new()` 在**调用时**读 `HOME`，所以把 `HOME` 指到一个
//! 临时目录，命令读到的就是那份**测试自己写的**配置 —— 跟开发机自己的
//! ~/.ssh/config 无关。这样每条断言在任何机器上跑的都是同一条路径：
//! 有配置的机器和没有配置的机器（CI 的 runner）跑出来的结果一样。
//!
//! 两条错误分支（"不在配置里"和"压根没有配置"）确定地测在
//! `tests/cli_host_config.rs` 里；这里钉住的是命令的**形状**：表格长什么样、
//! `--json` 的载荷长什么样、拼错的 alias 报的是哪一种错。

use janus_ssh_lib::cli::{run, CliOutcome};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// 一个 SSH config 不可能定义的 alias —— 用来测"alias 不存在"。
///
/// 名字里带着一串随机字符：它不会撞上任何真实机器的 config。
const NO_SUCH_ALIAS: &str = "janus-ssh-no-such-alias-4f2a9c";

/// 临时 home 里的那份配置 —— 两台主机，一台带 user 和 port，一台不带。
///
/// 自己写的，所以期望值可以写死：表格里就是这两行，JSON 里就是这两个对象。
const THE_CONFIG: &str = "Host prod\n  HostName p.example.com\n  User gopher\n  Port 2222\n\
                         Host staging\n  HostName s.example.com\n";

/// 串行化 `HOME` 的修改 —— env 是进程级的。
///
/// 拿到锁的用例之间不会互相看见对方的 `HOME`。
fn home_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 把 `HOME` 指到 `home`，跑 `body`，然后把 `HOME` 放回去。
///
/// 锁在整个 `body` 期间都拿着 —— 别的用例不能在这中间看到改过的 `HOME`。
fn with_home<T>(home: &Path, body: impl FnOnce() -> T) -> T {
    let _guard = home_lock();
    let previous = std::env::var_os("HOME");
    // `set_var` 在 edition 2021 上仍是安全函数；edition 2024 把它改成 unsafe，
    // 届时编译器会在这里报出来（这是有意的 —— 提醒我们届时改写这个测试）。
    std::env::set_var("HOME", home);
    let outcome = body();
    match previous {
        Some(old) => std::env::set_var("HOME", old),
        None => std::env::remove_var("HOME"),
    }
    outcome
}

/// 一个临时 home —— 里面有一份 `.ssh/config`，配置里有两台主机。
fn home_with_a_config() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    std::fs::write(ssh.join("config"), THE_CONFIG).unwrap();
    dir
}

/// 一个临时 home —— 里面没有 `.ssh`，这台机器压根没有 ssh 配置。
fn home_without_a_config() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn the_host_commands_read_the_ssh_config() {
    // --- list：一张表 ---
    // 读的是临时 home 里那份自己写的配置，所以表格里就是那两台主机 ——
    // 不管跑测试的机器自己的 ~/.ssh/config 里有什么。
    let home = home_with_a_config();

    let list = with_home(home.path(), || run_argv(&["host", "list"]));

    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    let rows: Vec<Vec<&str>> = list
        .stdout
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(
        rows,
        vec![
            vec!["ALIAS", "HOSTNAME", "USER", "PORT"],
            vec!["prod", "p.example.com", "gopher", "2222"],
            vec!["staging", "s.example.com"],
        ],
        "stdout: {}",
        list.stdout
    );

    // --- list --json：一个数组 ---
    let list = with_home(home.path(), || run_argv(&["host", "list", "--json"]));

    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    let parsed: serde_json::Value = serde_json::from_str(list.stdout.trim()).unwrap();
    assert!(parsed.is_array(), "got: {}", list.stdout);
    let hosts = parsed.as_array().expect("an array of hosts");
    assert_eq!(hosts.len(), 2, "stdout: {}", list.stdout);
    assert_eq!(hosts[0]["alias"].as_str(), Some("prod"));
    assert_eq!(hosts[0]["hostname"].as_str(), Some("p.example.com"));
    assert_eq!(hosts[0]["user"].as_str(), Some("gopher"));
    assert_eq!(hosts[0]["port"].as_u64(), Some(2222));
    assert_eq!(hosts[1]["alias"].as_str(), Some("staging"));
    assert_eq!(hosts[1]["hostname"].as_str(), Some("s.example.com"));
}

#[test]
fn a_machine_without_a_ssh_config_lists_an_empty_table() {
    // 没有配置不是错误：`host list` 给出**只有表头**的空表，退出码 0。
    //
    // 这跟 `host test` 的答案**故意**不一样：`test` 问的是"这个名字在不在
    // 配置里"，没有配置可比对，所以它是它自己的错误（`SshConfigMissing`，
    // 退出码 1）；`list` 问的是"配置里有哪些 host"，没有配置就是没有 host。
    // 这个区别是 implementer 的刻意决定，两边都被测试钉住了。
    let home = home_without_a_config();

    let list = with_home(home.path(), || run_argv(&["host", "list"]));

    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    let rows: Vec<Vec<&str>> = list
        .stdout
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(
        rows,
        vec![vec!["ALIAS", "HOSTNAME", "USER", "PORT"]],
        "stdout: {}",
        list.stdout
    );
}

#[test]
fn an_alias_that_the_config_does_not_define_is_its_own_error() {
    // "这个 alias 不存在"和"这个 host 不可达"是两回事：拼错的 alias
    // 以前会走到 ssh 那里变成 "Could not resolve hostname"，然后被当成
    // "不可达"报出来 —— 脚本分不出自己拼错了还是机器真的挂了。
    //
    // 临时 home 里有一份配置，而它没有定义这个名字，所以答案确定是
    // "不在配置里"（`SshHostUnknown`）：这条路径不碰 ssh，也不碰网络。
    // 另一条分支 —— 压根没有配置可比对（`SshConfigMissing`）—— 在
    // `tests/cli_host_config.rs` 里确定地测。
    let home = home_with_a_config();

    let outcome = with_home(home.path(), || run_argv(&["host", "test", NO_SUCH_ALIAS]));

    assert_eq!(outcome.exit_code, 1, "stderr: {}", outcome.stderr);
    assert_eq!(outcome.kind.as_deref(), Some("SshHostUnknown"));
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
}

#[test]
fn an_unknown_alias_is_reported_as_json_too() {
    let home = home_with_a_config();

    let outcome = with_home(home.path(), || {
        run_argv(&["host", "test", NO_SUCH_ALIAS, "--json"])
    });

    assert_eq!(outcome.exit_code, 1, "stderr: {}", outcome.stderr);
    let parsed: serde_json::Value = serde_json::from_str(outcome.stderr.trim()).unwrap();
    assert_eq!(parsed["error"]["kind"].as_str(), Some("SshHostUnknown"));
    assert!(
        parsed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown host alias"),
        "stderr: {}",
        outcome.stderr
    );
}

fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}
