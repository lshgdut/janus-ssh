//! 整组启停：`start_many` / `stop_many` 的汇总结果。
//!
//! `JANUS_SSH_BIN` 是进程级环境变量，所以这个文件里的测试不能并行 —— 每个
//! 测试先拿锁。

#![cfg(unix)]

use janus_ssh_lib::commands::api;
use janus_ssh_lib::domain::{Behavior, PortForward, TunnelState};
use janus_ssh_lib::engine;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use uuid::Uuid;

static ENV: Mutex<()> = Mutex::new(());

fn env_guard() -> std::sync::MutexGuard<'static, ()> {
    ENV.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 一个假 ssh：睡到天荒地老。
fn fake_ssh(dir: &Path) -> PathBuf {
    let script = dir.join("fake-ssh");
    std::fs::write(&script, "#!/bin/sh\nexec sleep 300\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

fn forward(local_port: u16) -> PortForward {
    PortForward {
        id: Uuid::new_v4(),
        local_host: "127.0.0.1".into(),
        local_port,
        remote_host: "127.0.0.1".into(),
        remote_port: 80,
        label: None,
    }
}

#[tokio::test]
async fn start_many_reports_changed_skipped_and_failed() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_SSH_BIN", fake_ssh(dir.path()));
    let svc = engine::bootstrap(dir.path()).await.unwrap();

    let up = api::create_profile(
        &svc,
        "up".into(),
        "localhost".into(),
        vec![forward(18081)],
        Behavior::default(),
        None,
    )
    .await
    .unwrap();

    let mut off_behavior = Behavior::default();
    off_behavior.enabled = false;
    let off = api::create_profile(
        &svc,
        "off".into(),
        "localhost".into(),
        vec![forward(18082)],
        off_behavior,
        None,
    )
    .await
    .unwrap();

    let unknown = Uuid::new_v4();
    let report = svc
        .tunnel_service
        .start_many(&[up.id, off.id, unknown])
        .await
        .unwrap();

    assert_eq!(report.changed, vec!["up".to_string()]);
    // 禁用的 profile 引擎会静默跳过 —— 报成「已启动」是撒谎。
    assert_eq!(report.skipped, vec!["off".to_string()]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].name, unknown.to_string());
    assert_eq!(report.failed[0].error, format!("profile not found: {unknown}"));

    // 已经在跑的不重复拉起。
    let again = svc.tunnel_service.start_many(&[up.id]).await.unwrap();
    assert!(again.changed.is_empty());
    assert_eq!(again.skipped, vec!["up".to_string()]);

    // 没起来的 profile，停止时是 skipped。
    let stopped = svc.tunnel_service.stop_many(&[off.id]).await.unwrap();
    assert!(stopped.changed.is_empty());
    assert_eq!(stopped.skipped, vec!["off".to_string()]);

    // 收尾：把真的起来的那个停掉。
    let stopped = svc.tunnel_service.stop_many(&[up.id]).await.unwrap();
    assert_eq!(stopped.changed, vec!["up".to_string()]);

    // 不存在的 profile 在 start_many 和 stop_many 里是同一回事：都算失败。
    let stopped = svc.tunnel_service.stop_many(&[unknown]).await.unwrap();
    assert!(stopped.changed.is_empty());
    assert!(stopped.skipped.is_empty());
    assert_eq!(stopped.failed.len(), 1);
    assert_eq!(stopped.failed[0].name, unknown.to_string());
    assert_eq!(
        stopped.failed[0].error,
        format!("profile not found: {unknown}")
    );

    std::env::remove_var("JANUS_SSH_BIN");
}

/// 一条处于 `Error` 的隧道，整组停止必须真的停它 —— 报告里是 `changed`，
/// 不是 `skipped`。
///
/// `Error` 的 ssh 进程已经没了，但隧道仍然「看起来是活的」：项目分组看到组里
/// 有 ACTIVE 成员就会亮出「全部停止」，而 `stop_many` 把它算成 `skipped` ——
/// 按钮按下去什么都不会发生，`changed` 和 `failed` 都是空的，用户得不到任何
/// 反馈。
#[tokio::test]
async fn stop_many_stops_a_tunnel_that_is_in_error() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();

    // 一个立刻死掉的假 ssh —— 进程一退出，隧道就写 `Error`。自动重连关掉，
    // 所以没有重试把它带回 `Reconnecting`。
    let dying = PathBuf::from("/usr/bin/false");
    assert!(dying.exists(), "the fake ssh must be there");
    std::env::set_var("JANUS_SSH_BIN", &dying);

    let svc = engine::bootstrap(dir.path()).await.unwrap();

    let mut behavior = Behavior::default();
    behavior.auto_reconnect = false;
    let doomed = api::create_profile(
        &svc,
        "doomed".into(),
        "localhost".into(),
        vec![forward(18091)],
        behavior,
        None,
    )
    .await
    .unwrap();

    svc.tunnel_service.start(doomed.id).await.unwrap();

    // 等引擎把「进程死了」写进状态 —— 盯着状态看，不靠 sleep 猜。
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let state = svc.tunnel_service.get(&doomed.id).await.map(|t| t.state);
        if state == Some(TunnelState::Error) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the tunnel never reached Error: {state:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let report = svc.tunnel_service.stop_many(&[doomed.id]).await.unwrap();
    assert_eq!(
        report.changed,
        vec!["doomed".to_string()],
        "an Error tunnel must be stopped, not skipped: {report:?}"
    );
    assert!(report.skipped.is_empty(), "{report:?}");
    assert!(report.failed.is_empty(), "{report:?}");

    // 停止把陈旧的状态清掉了。
    let state = svc.tunnel_service.get(&doomed.id).await.map(|t| t.state);
    assert_eq!(state, Some(TunnelState::Stopped));

    std::env::remove_var("JANUS_SSH_BIN");
}
