//! endpoint 文件、帧协议与引擎所有权锁的测试。
//!
//! 帧的 JSON 形状是**线格式** —— CLI 与守护进程之间的兼容性靠它 —— 所以这里
//! 断言的是精确的 JSON 文本，而不只是"能往返"。

use chrono::{DateTime, Utc};
use janus_ssh_lib::error::AppError;
use janus_ssh_lib::ipc::endpoint::Endpoint;
use janus_ssh_lib::ipc::lock::EngineLock;
use janus_ssh_lib::ipc::{ClientFrame, EngineInfo, ServerFrame, WireError};

fn sample_endpoint() -> Endpoint {
    Endpoint {
        version: 1,
        pid: 4242,
        role: "daemon".into(),
        transport: "unix".into(),
        addr: "/tmp/engine.sock".into(),
        token: "deadbeef".into(),
        started_at: Utc::now(),
    }
}

fn sample_engine_info() -> EngineInfo {
    EngineInfo {
        pid: 48213,
        role: "daemon".into(),
        version: "0.4.0".into(),
        protocol: 1,
        started_at: DateTime::parse_from_rfc3339("2026-11-29T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc),
    }
}

#[test]
fn endpoint_round_trips_through_disk() {
    let dir = tempfile::tempdir().unwrap();
    let ep = sample_endpoint();
    ep.write(dir.path()).unwrap();

    let read_back = Endpoint::read(dir.path()).unwrap();
    assert_eq!(read_back.pid, ep.pid);
    assert_eq!(read_back.role, "daemon");
    assert_eq!(read_back.token, "deadbeef");
    assert_eq!(read_back.addr, "/tmp/engine.sock");
}

#[test]
fn endpoint_file_is_private_on_unix() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        sample_endpoint().write(dir.path()).unwrap();
        let path = Endpoint::path(dir.path());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "endpoint file must be 0600");

        // 端点文件里有鉴权 token，所以它所在的目录也必须只有本人可读。
        let dir_mode = std::fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(dir_mode & 0o777, 0o700, "run dir must be 0700");
    }
}

#[test]
fn removing_a_missing_endpoint_is_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    Endpoint::remove(dir.path()); // must not panic
}

#[test]
fn reading_a_missing_endpoint_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let err = Endpoint::read(dir.path()).unwrap_err();
    assert!(matches!(err, AppError::Io { .. }), "got {err:?}");
}

#[test]
fn reading_a_corrupt_endpoint_reports_a_decode_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(Endpoint::path(dir.path()), b"{not json").unwrap();
    let err = Endpoint::read(dir.path()).unwrap_err();
    assert!(matches!(err, AppError::Decode { .. }), "got {err:?}");
}

#[test]
fn client_frames_round_trip() {
    let frame = ClientFrame::Call {
        id: 7,
        method: "start_tunnel".into(),
        params: serde_json::json!({ "profile_id": "abc" }),
    };
    let text = serde_json::to_string(&frame).unwrap();
    assert!(text.contains("\"type\":\"call\""));
    let back: ClientFrame = serde_json::from_str(&text).unwrap();
    match back {
        ClientFrame::Call { id, method, params } => {
            assert_eq!(id, 7);
            assert_eq!(method, "start_tunnel");
            assert_eq!(params["profile_id"], "abc");
        }
        other => panic!("unexpected frame: {other:?}"),
    }
}

#[test]
fn server_result_frames_round_trip() {
    let frame = ServerFrame::Result {
        id: 3,
        ok: true,
        value: Some(serde_json::json!({ "pid": 1 })),
        error: None,
    };
    let text = serde_json::to_string(&frame).unwrap();
    let back: ServerFrame = serde_json::from_str(&text).unwrap();
    match back {
        ServerFrame::Result {
            id,
            ok,
            value,
            error,
        } => {
            assert_eq!(id, 3);
            assert!(ok);
            assert_eq!(value.unwrap()["pid"], 1);
            assert!(error.is_none());
        }
        other => panic!("unexpected frame: {other:?}"),
    }
}

#[test]
fn wire_error_carries_a_flat_message_and_structured_detail() {
    let err = AppError::ProfileNotFound { id: "abc".into() };
    let wire = WireError::from_app_error(&err);
    assert_eq!(wire.kind, "ProfileNotFound");
    assert_eq!(wire.message, "profile not found: abc");
    assert!(wire.detail.is_some());
}

#[test]
fn client_call_frame_has_the_exact_wire_shape() {
    let frame = ClientFrame::Call {
        id: 7,
        method: "start_tunnel".into(),
        params: serde_json::json!({ "profile_id": "abc" }),
    };
    assert_eq!(
        serde_json::to_string(&frame).unwrap(),
        r#"{"type":"call","id":7,"method":"start_tunnel","params":{"profile_id":"abc"}}"#
    );
}

#[test]
fn client_hello_frame_has_the_exact_wire_shape() {
    let frame = ClientFrame::Hello {
        token: "6f1c9d".into(),
    };
    assert_eq!(
        serde_json::to_string(&frame).unwrap(),
        r#"{"type":"hello","token":"6f1c9d"}"#
    );
}

#[test]
fn server_hello_frames_have_the_exact_wire_shape() {
    let ok = ServerFrame::HelloOk {
        engine: sample_engine_info(),
    };
    assert_eq!(
        serde_json::to_string(&ok).unwrap(),
        r#"{"type":"hello_ok","engine":{"pid":48213,"role":"daemon","version":"0.4.0","protocol":1,"started_at":"2026-11-29T10:00:00Z"}}"#
    );

    let rejected = ServerFrame::HelloRejected {
        reason: "invalid token".into(),
    };
    assert_eq!(
        serde_json::to_string(&rejected).unwrap(),
        r#"{"type":"hello_rejected","reason":"invalid token"}"#
    );
}

#[test]
fn server_result_frames_have_the_exact_wire_shape() {
    let ok = ServerFrame::Result {
        id: 7,
        ok: true,
        value: Some(serde_json::json!({ "pid": 48213 })),
        error: None,
    };
    assert_eq!(
        serde_json::to_string(&ok).unwrap(),
        r#"{"type":"result","id":7,"ok":true,"value":{"pid":48213}}"#
    );

    let failed = ServerFrame::Result {
        id: 8,
        ok: false,
        value: None,
        error: Some(WireError::from_app_error(&AppError::ProfileNotFound {
            id: "abc".into(),
        })),
    };
    assert_eq!(
        serde_json::to_string(&failed).unwrap(),
        r#"{"type":"result","id":8,"ok":false,"error":{"kind":"ProfileNotFound","message":"profile not found: abc","detail":{"type":"ProfileNotFound","data":{"id":"abc"}}}}"#
    );
}

#[test]
fn engine_lock_is_exclusive_until_it_is_dropped() {
    let dir = tempfile::tempdir().unwrap();

    let owner = EngineLock::try_acquire(dir.path()).unwrap();

    // 第二个进程（这里用同一个进程里的另一个 fd 模拟）拿不到锁。
    let err = EngineLock::try_acquire(dir.path()).unwrap_err();
    assert!(
        matches!(err, AppError::LockUnavailable { .. }),
        "got {err:?}"
    );

    // 锁随持有者一起释放。
    drop(owner);
    EngineLock::try_acquire(dir.path()).unwrap();
}

#[test]
fn a_contended_lock_reports_lock_unavailable_not_io() {
    let dir = tempfile::tempdir().unwrap();
    let owner = EngineLock::try_acquire(dir.path()).unwrap();

    // Windows 上 `flock`/`LockFileEx` 的“锁被占用”是 os error 33
    // (ERROR_LOCK_VIOLATION)，Rust 的 `decode_error_kind` 没有这个分支 →
    // `ErrorKind::Uncategorized`。按 `ErrorKind::WouldBlock` 判定在 Windows 上
    // 永远不会命中，锁被占用会退化成 `AppError::Io`，
    // “拿不到锁的进程不能当 engine owner” 这条不变式就破了。
    let err = EngineLock::try_acquire(dir.path()).unwrap_err();
    match err {
        AppError::LockUnavailable { resource } => {
            assert!(
                resource.ends_with("engine.lock"),
                "the error must name the lock file, got {resource}"
            );
        }
        other => panic!("expected LockUnavailable, got {other:?}"),
    }

    drop(owner);
}

#[test]
fn the_run_dir_is_private_on_unix() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let run_dir = dir.path().join("run");
        EngineLock::try_acquire(&run_dir).unwrap();
        let mode = std::fs::metadata(&run_dir).unwrap().permissions().mode();
        assert_eq!(
            mode & 0o777,
            0o700,
            "run dir must be 0700 — it holds the socket and the token"
        );
    }
}

