//! CLI 骨架：入口分流、表格渲染、目标定位。

use janus_ssh_lib::cli::output::{json_line, render_table};
use janus_ssh_lib::cli::resolve::resolve_target;
use janus_ssh_lib::domain::{Behavior, Profile};
use janus_ssh_lib::error::AppError;

fn profile(name: &str) -> Profile {
    Profile {
        id: uuid::Uuid::new_v4(),
        name: name.into(),
        ssh_host_alias: "example".into(),
        forwards: vec![],
        behavior: Behavior::default(),
        project_id: None,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }
}

#[test]
fn no_args_is_not_a_cli_invocation() {
    assert!(!janus_ssh_lib::cli::is_cli_invocation(&["janus-ssh".to_string()]));
}

#[test]
fn known_subcommands_are_cli_invocations() {
    for cmd in ["profile", "project", "tunnel", "settings", "host", "daemon", "serve"] {
        let argv = vec!["janus-ssh".to_string(), cmd.to_string()];
        assert!(
            janus_ssh_lib::cli::is_cli_invocation(&argv),
            "{cmd} should be a CLI command"
        );
    }
}

#[test]
fn flags_are_cli_invocations() {
    let argv = vec!["janus-ssh".to_string(), "--help".to_string()];
    assert!(janus_ssh_lib::cli::is_cli_invocation(&argv));
    let argv = vec!["janus-ssh".to_string(), "--version".to_string()];
    assert!(janus_ssh_lib::cli::is_cli_invocation(&argv));
}

#[test]
fn table_renders_columns() {
    let out = render_table(
        &["NAME", "ALIAS"],
        &[vec!["alpha".to_string(), "example".to_string()]],
    );
    assert!(out.contains("NAME"));
    assert!(out.contains("ALIAS"));
    assert!(out.contains("alpha"));
    assert!(out.contains("example"));
}

#[test]
fn a_row_wider_than_its_header_widens_the_column() {
    // The header is shorter than the cell below it — the column must grow to
    // fit the *widest* cell, otherwise the columns stop lining up.
    let out = render_table(
        &["NAME", "ID"],
        &[vec!["a-much-longer-name".to_string(), "x".to_string()]],
    );
    let mut lines = out.lines();
    let header = lines.next().expect("a header line");
    let row = lines.next().expect("a row line");
    assert!(header.starts_with("NAME"));
    assert_eq!(row, "a-much-longer-name  x");
    assert_eq!(
        header.find("ID"),
        row.find('x'),
        "the columns must still line up: {header:?} / {row:?}"
    );
}

#[test]
fn a_row_with_more_cells_than_the_header_keeps_every_cell() {
    // More cells than headers: the extra cell must still be printed.
    let out = render_table(&["NAME"], &[vec!["alpha".to_string(), "extra".to_string()]]);
    let mut lines = out.lines();
    let header = lines.next().expect("a header line");
    let row = lines.next().expect("a row line");
    assert_eq!(header, "NAME");
    assert_eq!(row, "alpha  extra");
}

#[test]
fn an_empty_table_still_renders_the_header() {
    let out = render_table(&["NAME", "ID"], &[]);
    assert_eq!(out, "NAME  ID\n");
}

#[test]
fn json_line_is_one_line() {
    let text = json_line(&serde_json::json!({ "a": 1 }));
    assert!(!text.contains('\n'));
    assert_eq!(text, "{\"a\":1}");
}

#[test]
fn resolve_by_name_and_by_id() {
    let p = profile("alpha");
    let by_name = resolve_target(std::slice::from_ref(&p), "alpha").unwrap();
    assert_eq!(by_name, p.id);
    let by_id = resolve_target(std::slice::from_ref(&p), &p.id.to_string()).unwrap();
    assert_eq!(by_id, p.id);
}

#[test]
fn resolve_rejects_unknown_target() {
    let p = profile("alpha");
    let err = resolve_target(std::slice::from_ref(&p), "nope").unwrap_err();
    assert!(
        matches!(&err, AppError::ProfileNotFound { .. }),
        "got: {err:?}"
    );
    assert!(err.to_string().contains("not found"), "got: {err}");
}

#[test]
fn resolve_rejects_a_uuid_that_parses_but_has_no_profile() {
    // The UUID is syntactically valid but no profile carries that id — the
    // caller must be able to tell this apart from "not a uuid at all".
    let p = profile("alpha");
    let missing = uuid::Uuid::new_v4();
    let err = resolve_target(std::slice::from_ref(&p), &missing.to_string()).unwrap_err();
    assert!(
        matches!(&err, AppError::ProfileNotFound { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.to_string(), format!("profile not found: {missing}"));
}

#[test]
fn resolve_rejects_an_ambiguous_name() {
    // Two profiles share a name — the target cannot be resolved, and the
    // error must be its own variant so the CLI can exit 2 (usage) instead of
    // 1 (runtime).
    let a = profile("twin");
    let b = profile("twin");
    let profiles = vec![a, b];
    let err = resolve_target(&profiles, "twin").unwrap_err();
    match &err {
        AppError::AmbiguousProfileName { name, candidates } => {
            assert_eq!(name.as_str(), "twin");
            assert_eq!(candidates.as_str(), "twin, twin");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert!(err.to_string().contains("ambiguous"), "got: {err}");
}

#[test]
fn help_and_version_succeed_on_stdout() {
    for flag in ["--help", "--version"] {
        let outcome = janus_ssh_lib::cli::run(vec!["janus-ssh".to_string(), flag.to_string()]);
        assert_eq!(outcome.exit_code, 0, "{flag} should succeed");
        assert!(outcome.stderr.is_empty(), "{flag} should not write to stderr");
        assert!(!outcome.stdout.is_empty(), "{flag} should print to stdout");
    }
    let help = janus_ssh_lib::cli::run(vec!["janus-ssh".to_string(), "--help".to_string()]);
    assert!(help.stdout.contains("Usage: janus-ssh"));
}

#[test]
fn a_wrong_invocation_is_a_usage_error() {
    let outcome = janus_ssh_lib::cli::run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "bogus".to_string(),
    ]);
    assert_eq!(outcome.exit_code, 2);
    assert!(outcome.stdout.is_empty());
    assert!(
        outcome.stderr.contains("unrecognized subcommand"),
        "got: {}",
        outcome.stderr
    );
}

#[test]
fn profiles_table_lists_every_profile() {
    let mut p = profile("alpha");
    p.forwards = vec![janus_ssh_lib::domain::PortForward {
        id: uuid::Uuid::new_v4(),
        local_host: "127.0.0.1".into(),
        local_port: 8080,
        remote_host: "127.0.0.1".into(),
        remote_port: 80,
        label: None,
    }];
    let table = janus_ssh_lib::cli::profiles_table(std::slice::from_ref(&p));
    assert!(table.contains("NAME"));
    assert!(table.contains("alpha"));
    assert!(table.contains("127.0.0.1:8080:127.0.0.1:80"));
    assert!(table.contains(&p.id.to_string()));
}

#[test]
fn profiles_json_is_parseable() {
    let p = profile("alpha");
    let text = janus_ssh_lib::cli::profiles_json(std::slice::from_ref(&p));
    let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 1);
    assert_eq!(parsed[0]["name"], "alpha");
    assert_eq!(parsed[0]["ssh_host_alias"], "example");
}
