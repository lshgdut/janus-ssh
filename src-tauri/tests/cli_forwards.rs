//! 转发规格与 `--set` 赋值的解析测试。

use janus_ssh_lib::cli::forwards::{
    parse_assignment, parse_forward_spec, parse_set_assignment, Assignment, SetValue,
};

#[test]
fn two_segment_spec_defaults_hosts_to_loopback() {
    let f = parse_forward_spec("8080:80").unwrap();
    assert_eq!(f.local_host, "127.0.0.1");
    assert_eq!(f.local_port, 8080);
    assert_eq!(f.remote_host, "127.0.0.1");
    assert_eq!(f.remote_port, 80);
    assert!(f.label.is_none());
}

#[test]
fn three_segment_spec() {
    let f = parse_forward_spec("8080:db.internal:5432").unwrap();
    assert_eq!(f.local_host, "127.0.0.1");
    assert_eq!(f.local_port, 8080);
    assert_eq!(f.remote_host, "db.internal");
    assert_eq!(f.remote_port, 5432);
}

#[test]
fn four_segment_spec() {
    let f = parse_forward_spec("127.0.0.1:8080:db.internal:5432").unwrap();
    assert_eq!(f.local_host, "127.0.0.1");
    assert_eq!(f.local_port, 8080);
    assert_eq!(f.remote_host, "db.internal");
    assert_eq!(f.remote_port, 5432);
}

#[test]
fn invalid_specs_are_rejected() {
    assert!(parse_forward_spec("8080").is_err());
    assert!(parse_forward_spec("a:b").is_err());
    assert!(parse_forward_spec("8080:80:90:100:110").is_err());
    assert!(parse_forward_spec("0:80").is_err());
    assert!(parse_forward_spec("8080:70000").is_err());
}

#[test]
fn an_empty_host_is_rejected() {
    // `8080::80` — the remote host is empty. A forward to nowhere is not a
    // forward: reject it instead of connecting to "".
    assert!(parse_forward_spec("8080::80").is_err());
    assert!(parse_forward_spec(":8080:80").is_err());
    assert!(parse_forward_spec("::80").is_err());
    assert!(parse_forward_spec("127.0.0.1:8080::80").is_err());
}

#[test]
fn set_assignment_splits_key_and_value() {
    let (key, value) = parse_set_assignment("behavior.auto_reconnect=false").unwrap();
    assert_eq!(key, "behavior.auto_reconnect");
    assert!(matches!(value, SetValue::Bool(false)));

    let (key, value) = parse_set_assignment("name=prod").unwrap();
    assert_eq!(key, "name");
    assert!(matches!(value, SetValue::Str(s) if s == "prod"));
}

#[test]
fn set_assignment_rejects_malformed_input() {
    assert!(parse_set_assignment("no-equals-sign").is_err());
    assert!(parse_set_assignment("behavior.enabled=maybe").is_err());
}

#[test]
fn bool_spellings() {
    for (raw, expected) in [
        ("true", true),
        ("1", true),
        ("yes", true),
        ("false", false),
        ("0", false),
        ("no", false),
    ] {
        let (_, value) = parse_set_assignment(&format!("behavior.enabled={raw}")).unwrap();
        assert!(matches!(value, SetValue::Bool(b) if b == expected), "{raw}");
    }
}

#[test]
fn an_assignment_is_checked_against_the_field_it_names() {
    // A known key with the right type.
    assert_eq!(
        parse_assignment("behavior.enabled=no").unwrap(),
        Assignment::BehaviorEnabled(false)
    );
    assert_eq!(
        parse_assignment("name=prod").unwrap(),
        Assignment::Name("prod".into())
    );

    // An unknown key is a usage error — never a silently ignored assignment.
    let err = parse_assignment("nope=1").unwrap_err();
    assert!(err.to_string().contains("unknown key"), "got: {err}");
}

/// `project=` is a **string** field: the raw name (or UUID) is handed to the
/// caller, which is the only place that knows the project list. It is never
/// read as a boolean, whatever the value looks like.
#[test]
fn the_project_field_takes_the_raw_value() {
    assert_eq!(
        parse_assignment("project=foo").unwrap(),
        Assignment::Project("foo".into())
    );
    // A UUID is passed through as it was typed.
    assert_eq!(
        parse_assignment("project=3f2504e0-4f89-41d3-9a0c-0305e82c3301").unwrap(),
        Assignment::Project("3f2504e0-4f89-41d3-9a0c-0305e82c3301".into())
    );
    // An empty value is how a profile leaves its project — it parses.
    assert_eq!(
        parse_assignment("project=").unwrap(),
        Assignment::Project(String::new())
    );
    // The lower-level parser agrees: a string, never a boolean.
    let (key, value) = parse_set_assignment("project=foo").unwrap();
    assert_eq!(key, "project");
    assert!(matches!(value, SetValue::Str(s) if s == "foo"));
}

#[test]
fn a_string_field_takes_the_raw_string_even_when_it_looks_like_a_boolean() {
    // The *field* decides the type, not the spelling of the value: a name
    // may legitimately be "yes" or "1". The boolean spellings belong to the
    // `behavior.*` fields (spec §6.3).
    assert_eq!(
        parse_assignment("name=yes").unwrap(),
        Assignment::Name("yes".into())
    );
    assert_eq!(
        parse_assignment("name=true").unwrap(),
        Assignment::Name("true".into())
    );
    assert_eq!(
        parse_assignment("name=1").unwrap(),
        Assignment::Name("1".into())
    );
    assert_eq!(
        parse_assignment("ssh_host_alias=no").unwrap(),
        Assignment::SshHostAlias("no".into())
    );

    // The same holds for the lower-level parser.
    let (_, value) = parse_set_assignment("name=yes").unwrap();
    assert!(matches!(value, SetValue::Str(s) if s == "yes"));
}

#[test]
fn a_boolean_field_rejects_a_value_that_is_not_a_boolean() {
    let err = parse_assignment("behavior.enabled=maybe").unwrap_err();
    assert!(err.to_string().contains("boolean value"), "got: {err}");
}
