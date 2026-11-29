//! `host` 子命令在"有 SSH 配置"和"没有 SSH 配置"两种情况下的行为测试。
//!
//! 这个文件**故意单独一个测试二进制** —— 它要改进程级的 `HOME`。放在
//! `tests/cli_host.rs` 里的话，并行运行的其它用例会看到这个 `HOME`
//! （env 是进程级的），产生假失败。这跟 `tests/env_override.rs` 是同一个理由。
//!
//! `SshConfigService::new()` 在**调用时**读 `HOME`，所以把 `HOME` 指到一个
//! 临时目录就能确定地测出两条分支 —— 不用管开发机自己的 ~/.ssh/config 长什么样。
//! 之前 `tests/cli_host.rs` 按"本机有没有配置"分支断言：在有配置的机器上测
//! `SshHostUnknown`，在 CI 的 runner（没有 ~/.ssh/config）上测
//! `SshConfigMissing` —— 两条分支各自只有一半的机器跑过，"测试通过"在这里
//! 不是关于某个固定行为的可复现陈述。

use janus_ssh_lib::cli::{run, CliOutcome};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// 一个 SSH config 不可能定义的 alias —— 用来测"alias 不存在"。
///
/// 名字里带着一串随机字符：它不会撞上任何真实机器的 config。
const NO_SUCH_ALIAS: &str = "janus-ssh-no-such-alias-4f2a9c";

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

/// 一个临时 home —— 里面有一份 `.ssh/config`，配置里有一个 host。
fn home_with_a_config() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    std::fs::write(
        ssh.join("config"),
        "Host prod\n  HostName p.example.com\n  User gopher\n",
    )
    .unwrap();
    dir
}

/// 一个临时 home —— 里面没有 `.ssh`，这台机器压根没有 ssh 配置。
fn home_without_a_config() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn an_alias_the_config_does_not_define_is_its_own_error() {
    // 配置在，但这个名字不在里面 —— 答案不能是"不可达"：拼错的 alias
    // 以前会走到 ssh 那里变成 "Could not resolve hostname"，然后被当成
    // "不可达"报出来 —— 脚本分不出自己拼错了还是机器真的挂了。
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
fn a_machine_without_a_ssh_config_says_so() {
    // 没有配置：没有东西可比对，答案不能是"你拼错了"。
    let home = home_without_a_config();

    let outcome = with_home(home.path(), || run_argv(&["host", "test", NO_SUCH_ALIAS]));

    assert_eq!(outcome.exit_code, 1, "stderr: {}", outcome.stderr);
    assert_eq!(outcome.kind.as_deref(), Some("SshConfigMissing"));
    assert!(
        outcome.stderr.contains("no SSH config"),
        "stderr: {}",
        outcome.stderr
    );
    assert!(
        !outcome.stderr.contains("unknown host alias"),
        "stderr: {}",
        outcome.stderr
    );
}

#[test]
fn the_json_payload_names_the_error_too() {
    // 脚本读的是 --json：错误的种类得在 payload 里，不能只在人读的文本里。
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

#[test]
fn the_config_of_the_temporary_home_is_the_one_that_is_read() {
    // 上面的断言要成立，`host` 读的就得是临时 home 里的那份配置 ——
    // 这条把"CLI 读的是 HOME 指到的那份配置"钉住。
    let home = home_with_a_config();

    let outcome = with_home(home.path(), || run_argv(&["host", "list", "--json"]));

    assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
    let parsed: serde_json::Value = serde_json::from_str(outcome.stdout.trim()).unwrap();
    let hosts = parsed.as_array().expect("an array of hosts");
    assert_eq!(hosts.len(), 1, "stdout: {}", outcome.stdout);
    assert_eq!(hosts[0]["alias"].as_str(), Some("prod"));
    assert_eq!(hosts[0]["hostname"].as_str(), Some("p.example.com"));
}

#[test]
fn a_machine_without_a_config_lists_no_hosts() {
    // "没有配置"不是错误：`host list` 给出空列表，退出码 0。
    //
    // 这跟 `host test` 的答案**故意**不一样：`test` 问的是"这个名字在不在
    // 配置里"，没有配置可比对，所以它是它自己的错误（`SshConfigMissing`，
    // 退出码 1）；`list` 问的是"配置里有哪些 host"，没有配置就是没有 host。
    // 这个区别是 implementer 的刻意决定，两边都被测试钉住了。
    let home = home_without_a_config();

    let outcome = with_home(home.path(), || run_argv(&["host", "list", "--json"]));

    assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
    let parsed: serde_json::Value = serde_json::from_str(outcome.stdout.trim()).unwrap();
    assert_eq!(parsed.as_array().map(|h| h.len()), Some(0));
}

fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}
