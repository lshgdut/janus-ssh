//! `settings set` 的键路径解析测试。
//!
//! 键名与取值类型见 spec §6.5 —— 键是白名单：未知的键和类型不对的值
//! 都是用法错误（退出码 2），不能静默忽略。

use janus_ssh_lib::cli::settings::apply_setting;
use janus_ssh_lib::settings::{AppSettings, Theme};

#[test]
fn set_theme_accepts_pascal_case() {
    let mut s = AppSettings::default();
    apply_setting(&mut s, "general.theme", "Dark").unwrap();
    assert_eq!(s.general.theme, Theme::Dark);
}

#[test]
fn set_theme_rejects_lowercase() {
    let mut s = AppSettings::default();
    // Rust serializes Theme as "System"/"Light"/"Dark" — lowercase is not
    // the on-disk spelling.
    assert!(apply_setting(&mut s, "general.theme", "dark").is_err());
}

#[test]
fn set_nested_bool() {
    let mut s = AppSettings::default();
    apply_setting(&mut s, "general.launch_at_login", "true").unwrap();
    assert!(s.general.launch_at_login);
}

#[test]
fn set_backoff_numbers() {
    let mut s = AppSettings::default();
    apply_setting(&mut s, "tunnel.backoff_policy.initial_delay_ms", "250").unwrap();
    assert_eq!(s.tunnel.backoff_policy.initial_delay_ms, 250);
    apply_setting(&mut s, "tunnel.backoff_policy.multiplier", "1.5").unwrap();
    assert_eq!(s.tunnel.backoff_policy.multiplier, 1.5);
}

#[test]
fn unknown_key_is_rejected() {
    let mut s = AppSettings::default();
    assert!(apply_setting(&mut s, "general.nope", "1").is_err());
}

#[test]
fn wrong_value_type_is_rejected() {
    let mut s = AppSettings::default();
    assert!(apply_setting(&mut s, "general.launch_at_login", "maybe").is_err());
    assert!(apply_setting(&mut s, "general.theme", "Purple").is_err());
}

#[test]
fn every_boolean_spelling_is_accepted() {
    for (raw, expected) in [
        ("true", true),
        ("1", true),
        ("yes", true),
        ("false", false),
        ("0", false),
        ("no", false),
    ] {
        let mut s = AppSettings::default();
        apply_setting(&mut s, "general.launch_at_login", raw).unwrap();
        assert_eq!(s.general.launch_at_login, expected, "for {raw:?}");
    }
}

#[test]
fn max_attempts_accepts_null() {
    let mut s = AppSettings::default();
    s.tunnel.backoff_policy.max_attempts = Some(3);
    apply_setting(&mut s, "tunnel.backoff_policy.max_attempts", "null").unwrap();
    assert_eq!(s.tunnel.backoff_policy.max_attempts, None);

    apply_setting(&mut s, "tunnel.backoff_policy.max_attempts", "7").unwrap();
    assert_eq!(s.tunnel.backoff_policy.max_attempts, Some(7));
}

#[test]
fn a_number_field_rejects_a_non_number() {
    let mut s = AppSettings::default();
    assert!(apply_setting(&mut s, "tunnel.backoff_policy.initial_delay_ms", "soon").is_err());
    assert!(apply_setting(&mut s, "tunnel.backoff_policy.multiplier", "fast").is_err());
}

/// The CLI-level contract: exit codes and the on-disk effect.
///
/// `JANUS_DATA_DIR` 是进程级的环境变量，所以所有断言都放在同一个
/// `#[test]` 里 —— 并行测试会互相污染。
///
/// 这里没有引擎在跑（`run/` 下没有 endpoint 文件），所以走的是离线路径：
/// CLI 直接写 `settings.json`。
#[test]
fn the_settings_commands_without_an_engine() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    // --- show：默认值 ---
    let show = run_argv(&["settings", "show"]);
    assert_eq!(show.exit_code, 0, "stderr: {}", show.stderr);
    assert!(
        show.stdout.contains("general.theme = System"),
        "stdout: {}",
        show.stdout
    );

    // --- set 一个布尔 ---
    let set = run_argv(&["settings", "set", "general.launch_at_login=true"]);
    assert_eq!(set.exit_code, 0, "stderr: {}", set.stderr);
    let show = run_argv(&["settings", "show"]);
    assert!(
        show.stdout.contains("general.launch_at_login = true"),
        "stdout: {}",
        show.stdout
    );

    // --- set 主题（Rust serde 的拼写）---
    let set = run_argv(&["settings", "set", "general.theme=Dark"]);
    assert_eq!(set.exit_code, 0, "stderr: {}", set.stderr);
    let show = run_argv(&["settings", "show"]);
    assert!(
        show.stdout.contains("general.theme = Dark"),
        "stdout: {}",
        show.stdout
    );

    // --- 再设一次同样的值：没有变 ---
    // 离线路径的 diff-then-write guard 不会碰磁盘，命令必须说清楚
    // "没变" —— 否则脚本分不清"写了"和"没变"。
    let set = run_argv(&["settings", "set", "general.theme=Dark"]);
    assert_eq!(set.exit_code, 0, "stderr: {}", set.stderr);
    assert!(
        set.stdout.contains("settings unchanged"),
        "stdout: {}",
        set.stdout
    );
    assert!(
        !set.stdout.contains("settings updated"),
        "stdout: {}",
        set.stdout
    );

    // --- ssh.config_path：存了，但没人读它 ---
    let set = run_argv(&["settings", "set", "ssh.config_path=/tmp/janus-x"]);
    assert_eq!(set.exit_code, 0, "stderr: {}", set.stderr);
    assert!(
        set.stdout.contains("ssh.config_path"),
        "stdout: {}",
        set.stdout
    );
    assert!(
        set.stdout.contains("nothing reads it yet"),
        "stdout: {}",
        set.stdout
    );

    // --- ssh.resolve_includes：存了，但也没人读它 ---
    // Include 指令永远会被跟随，所以存下来的 false 是个会撒谎的设置 ——
    // 命令必须说出来。
    let set = run_argv(&["settings", "set", "ssh.resolve_includes=false"]);
    assert_eq!(set.exit_code, 0, "stderr: {}", set.stderr);
    assert!(
        set.stdout.contains("ssh.resolve_includes"),
        "stdout: {}",
        set.stdout
    );
    assert!(
        set.stdout.contains("nothing reads it yet"),
        "stdout: {}",
        set.stdout
    );

    // --- set 数值与 null ---
    let set = run_argv(&[
        "settings",
        "set",
        "tunnel.backoff_policy.initial_delay_ms=250",
        "tunnel.backoff_policy.multiplier=1.5",
        "tunnel.backoff_policy.max_attempts=null",
    ]);
    assert_eq!(set.exit_code, 0, "stderr: {}", set.stderr);
    let show = run_argv(&["settings", "show"]);
    assert!(
        show.stdout.contains("tunnel.backoff_policy.initial_delay_ms = 250"),
        "stdout: {}",
        show.stdout
    );
    assert!(
        show.stdout.contains("tunnel.backoff_policy.multiplier = 1.5"),
        "stdout: {}",
        show.stdout
    );
    assert!(
        show.stdout.contains("tunnel.backoff_policy.max_attempts = null"),
        "stdout: {}",
        show.stdout
    );

    // --- 未知 key → 用法错误（2）---
    let bad = run_argv(&["settings", "set", "general.nope=1"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
    assert!(
        bad.stderr.contains("unknown settings key"),
        "stderr: {}",
        bad.stderr
    );
    assert_eq!(bad.kind.as_deref(), Some("Validation"));

    // --- 非法的主题值 → 用法错误（2）---
    let bad = run_argv(&["settings", "set", "general.theme=purple"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
    assert_eq!(bad.kind.as_deref(), Some("Validation"));

    // --- 类型不对的值 → 用法错误（2）---
    let bad = run_argv(&["settings", "set", "general.launch_at_login=maybe"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);

    // --- 不是 KEY=VALUE → 用法错误（2）---
    let bad = run_argv(&["settings", "set", "general.theme"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
    assert!(
        bad.stderr.contains("invalid assignment"),
        "stderr: {}",
        bad.stderr
    );

    // --- 一个赋值都没给 → 用法错误（2）---
    let bad = run_argv(&["settings", "set"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
    assert!(
        bad.stderr.contains("no settings given"),
        "stderr: {}",
        bad.stderr
    );

    // --- 一个坏赋值不会让前面的赋值生效 ---
    let bad = run_argv(&[
        "settings",
        "set",
        "general.show_menu_bar_icon=false",
        "general.nope=1",
    ]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
    let show = run_argv(&["settings", "show"]);
    assert!(
        show.stdout.contains("general.show_menu_bar_icon = true"),
        "a rejected assignment must not be applied: stdout: {}",
        show.stdout
    );

    // --- --json：stdout 是一行 JSON ---
    let show = run_argv(&["settings", "show", "--json"]);
    assert_eq!(show.exit_code, 0, "stderr: {}", show.stderr);
    let parsed: serde_json::Value = serde_json::from_str(show.stdout.trim()).unwrap();
    assert_eq!(parsed["general"]["theme"], "Dark");
    assert_eq!(parsed["tunnel"]["backoff_policy"]["max_attempts"], serde_json::Value::Null);

    // --- --json：语义错误也走 JSON（退出码 2）---
    let bad = run_argv(&["settings", "set", "general.nope=1"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);

    std::env::remove_var("JANUS_DATA_DIR");
}

fn run_argv(args: &[&str]) -> janus_ssh_lib::cli::CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    janus_ssh_lib::cli::run(argv)
}
