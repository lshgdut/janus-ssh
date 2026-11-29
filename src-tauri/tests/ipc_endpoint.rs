//! endpoint 文件、帧协议与引擎所有权锁的测试。
//!
//! 帧的 JSON 形状是**线格式** —— CLI 与守护进程之间的兼容性靠它 —— 所以这里
//! 断言的是精确的 JSON 文本，而不只是"能往返"。

use chrono::{DateTime, Utc};
use janus_ssh_lib::error::AppError;
use janus_ssh_lib::ipc::endpoint::Endpoint;
use janus_ssh_lib::ipc::lock::EngineLock;
use janus_ssh_lib::ipc::method;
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
    Endpoint::remove(dir.path()).unwrap(); // missing file → Ok, not an error
}

#[test]
fn removing_an_existing_endpoint_deletes_it() {
    let dir = tempfile::tempdir().unwrap();
    sample_endpoint().write(dir.path()).unwrap();
    assert!(Endpoint::path(dir.path()).exists());
    Endpoint::remove(dir.path()).unwrap();
    assert!(!Endpoint::path(dir.path()).exists());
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
        protocol: 1,
    };
    assert_eq!(
        serde_json::to_string(&frame).unwrap(),
        r#"{"type":"hello","token":"6f1c9d","protocol":1}"#
    );
}

#[test]
fn the_method_constants_match_the_wire_vocabulary() {
    // 16 个方法名（spec §5.3）。常量**名**打错字是编译错误，但常量**值**里
    // 打错字照常编译通过 —— 只在运行时变成"未知方法"。所以这里把常量数组
    // 和一份字面量数组钉在一起。
    let expected = [
        "list_profiles",
        "create_profile",
        "update_profile",
        "delete_profile",
        "duplicate_profile",
        "list_tunnels",
        "start_tunnel",
        "stop_tunnel",
        "stop_all_tunnels",
        "list_ssh_hosts",
        "resolve_ssh_host",
        "test_ssh_connection",
        "get_settings",
        "update_settings",
        "engine_info",
        "engine_shutdown",
    ];
    let actual = [
        method::LIST_PROFILES,
        method::CREATE_PROFILE,
        method::UPDATE_PROFILE,
        method::DELETE_PROFILE,
        method::DUPLICATE_PROFILE,
        method::LIST_TUNNELS,
        method::START_TUNNEL,
        method::STOP_TUNNEL,
        method::STOP_ALL_TUNNELS,
        method::LIST_SSH_HOSTS,
        method::RESOLVE_SSH_HOST,
        method::TEST_SSH_CONNECTION,
        method::GET_SETTINGS,
        method::UPDATE_SETTINGS,
        method::ENGINE_INFO,
        method::ENGINE_SHUTDOWN,
    ];
    assert_eq!(actual, expected);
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

#[test]
fn endpoint_json_shape_is_exact() {
    let dir = tempfile::tempdir().unwrap();
    let ep = sample_endpoint();
    ep.write(dir.path()).unwrap();
    let raw = std::fs::read_to_string(Endpoint::path(dir.path())).unwrap();
    let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
    for key in [
        "version",
        "pid",
        "role",
        "transport",
        "addr",
        "token",
        "started_at",
    ] {
        assert!(
            json.get(key).is_some(),
            "endpoint JSON must contain `{key}`: {raw}"
        );
    }
    assert_eq!(
        json.as_object().unwrap().len(),
        7,
        "endpoint JSON must have exactly these 7 keys: {raw}"
    );
}

#[test]
fn reading_an_endpoint_with_a_future_version_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut ep = sample_endpoint();
    ep.version = 99;
    // 直接写盘（绕开 `write` 的版本检查——它只在 `read` 侧校验）。
    std::fs::write(
        Endpoint::path(dir.path()),
        serde_json::to_vec_pretty(&ep).unwrap(),
    )
    .unwrap();
    let err = Endpoint::read(dir.path()).unwrap_err();
    // 版本太新要和 IO 错误分开 —— CLI 得靠它区分"引擎版本太新"和"没有引擎"。
    assert!(
        matches!(
            err,
            AppError::SchemaVersionTooNew {
                found: 99,
                supported: 1
            }
        ),
        "got {err:?}"
    );
}

#[test]
fn reading_an_endpoint_with_an_older_version_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut ep = sample_endpoint();
    ep.version = 0;
    std::fs::write(
        Endpoint::path(dir.path()),
        serde_json::to_vec_pretty(&ep).unwrap(),
    )
    .unwrap();
    let err = Endpoint::read(dir.path()).unwrap_err();
    // "太旧"和"太新"是两回事 —— 旧引擎留下的文件不能报成"引擎版本太新"。
    assert!(
        matches!(
            err,
            AppError::SchemaVersionTooOld {
                found: 0,
                supported: 1
            }
        ),
        "got {err:?}"
    );
}

#[test]
fn writing_an_endpoint_leaves_no_temp_file_behind() {
    let dir = tempfile::tempdir().unwrap();
    sample_endpoint().write(dir.path()).unwrap();
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temp files left behind: {leftovers:?}");
}

#[test]
fn a_failed_result_frame_decodes_with_its_structured_detail() {
    // `AppError` 是相邻标记的 `#[serde(tag = "type", content = "data")]` ——
    // Task 6 的 client 正是解这条路径，这里第一次真正跑它。
    let frame = ServerFrame::Result {
        id: 42,
        ok: false,
        value: None,
        error: Some(WireError {
            kind: "ProfileNotFound".into(),
            message: "profile not found: abc".into(),
            detail: Some(AppError::ProfileNotFound { id: "abc".into() }),
        }),
    };
    let text = serde_json::to_string(&frame).unwrap();
    assert!(text.contains("\"type\":\"result\""), "{text}");

    let back: ServerFrame = serde_json::from_str(&text).unwrap();
    match back {
        ServerFrame::Result {
            id,
            ok,
            value,
            error,
        } => {
            assert_eq!(id, 42);
            assert!(!ok);
            assert!(value.is_none());
            let error = error.expect("the error must survive the round trip");
            assert_eq!(error.kind, "ProfileNotFound");
            assert_eq!(error.message, "profile not found: abc");
            match error.detail {
                Some(AppError::ProfileNotFound { id }) => assert_eq!(id, "abc"),
                other => panic!("unexpected detail: {other:?}"),
            }
        }
        other => panic!("unexpected frame: {other:?}"),
    }
}

#[test]
fn a_wire_error_without_a_detail_decodes() {
    // `detail` 是可选的：类型宣称可选就得真的可选 —— 缺字段不能报
    // “missing field”。
    let json = r#"{"type":"result","id":1,"ok":false,"error":{"kind":"Unknown","message":"boom"}}"#;
    let frame: ServerFrame = serde_json::from_str(json).unwrap();
    match frame {
        ServerFrame::Result { error, .. } => {
            let error = error.expect("error must be present");
            assert_eq!(error.kind, "Unknown");
            assert_eq!(error.message, "boom");
            assert!(error.detail.is_none());
        }
        other => panic!("unexpected frame: {other:?}"),
    }
}
