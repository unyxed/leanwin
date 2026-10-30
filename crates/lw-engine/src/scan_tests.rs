use super::*;
use crate::{EngineError, EnvError};
use lw_catalog::Tokens;
use lw_testkit::TestRoot;

const RULES: &str = r#"
[[rule]]
id = "test.cache"
name = "Test cache"
group = "Tests"
tier = "safe"
default_mode = "ask"
max_mode = "auto"
kind = "paths"
roots = ['%LOCALAPPDATA%\Cache']
evidence = "test"
verified = true
[rule.explain]
what = "Test data."
effect = "None."
returns = "Never."

[[rule]]
id = "test.off"
name = "Switched off"
group = "Tests"
tier = "safe"
default_mode = "ask"
max_mode = "ask"
kind = "paths"
roots = ['%LOCALAPPDATA%\Other']
enabled = false
note = "not verified yet"
[rule.explain]
what = "Test data."
effect = "None."
returns = "Never."

[[rule]]
id = "test.system32"
name = "Aims at Windows"
group = "Tests"
tier = "safe"
default_mode = "ask"
max_mode = "ask"
kind = "paths"
roots = ['%SYSTEMROOT%\System32']
evidence = "test"
verified = true
[rule.explain]
what = "Test data."
effect = "None."
returns = "Never."
"#;

fn setup() -> (TestRoot, Catalog, Environment) {
    let root = TestRoot::new().unwrap();
    let catalog = Catalog::parse(&[("test.toml", RULES)]).unwrap();
    let mut env = Environment::detect().unwrap();
    env.tokens = Tokens::new()
        .with("LOCALAPPDATA", root.path().to_str().unwrap())
        .with("SYSTEMROOT", "C:\\Windows");
    // Never the real settings file of whoever runs the tests.
    env.settings = lw_config::Settings::defaults();
    (root, catalog, env)
}

fn report_for<'a>(report: &'a ScanReport, id: &str) -> &'a RuleReport {
    report.rules.iter().find(|r| r.id == id).unwrap()
}

#[test]
fn an_enabled_rule_is_scanned_and_summed() {
    let (root, catalog, env) = setup();
    root.write("Cache/a.tmp", b"aaaa").unwrap();
    root.write("Cache/sub/b.tmp", b"bb").unwrap();
    let report = scan_catalog(&catalog, &env, &ScanRequest::default(), now_filetime()).unwrap();
    let line = report_for(&report, "test.cache");
    let Status::Scanned {
        files,
        folders,
        bytes,
        ..
    } = &line.status
    else {
        panic!("not scanned: {line:?}");
    };
    assert_eq!((*files, *folders), (2, 1));
    assert!(*bytes > 0);
    assert_eq!(report.total_bytes, *bytes);
    assert_eq!((line.tier, line.mode, line.admin), ("safe", "ask", false));
}

#[test]
fn a_disabled_rule_is_reported_with_its_note_and_never_scanned() {
    let (root, catalog, env) = setup();
    root.write("Other/x.tmp", b"x").unwrap();
    let report = scan_catalog(&catalog, &env, &ScanRequest::default(), now_filetime()).unwrap();
    let line = report_for(&report, "test.off");
    assert_eq!(
        line.status,
        Status::Disabled {
            note: "not verified yet".into()
        }
    );
    assert_eq!(line.mode, "off");
}

#[test]
fn s2_a_rule_aimed_at_a_protected_place_is_unavailable_and_not_scanned() {
    let (_root, catalog, env) = setup();
    let report = scan_catalog(&catalog, &env, &ScanRequest::default(), now_filetime()).unwrap();
    let Status::Unavailable { reason } = &report_for(&report, "test.system32").status else {
        panic!("should be unavailable");
    };
    assert!(reason.contains("protected place"), "{reason}");
}

#[test]
fn a_request_can_pick_one_rule_and_an_unknown_one_is_an_error() {
    let (_root, catalog, env) = setup();
    let one = ScanRequest {
        rule: Some("test.cache".into()),
    };
    let report = scan_catalog(&catalog, &env, &one, now_filetime()).unwrap();
    assert_eq!(report.rules.len(), 1);
    let missing = ScanRequest {
        rule: Some("nope.nope".into()),
    };
    let err = scan_catalog(&catalog, &env, &missing, now_filetime()).unwrap_err();
    assert_eq!(err, ScanRequestError::UnknownRule("nope.nope".into()));
    assert!(err.to_string().contains("nope.nope"));
}

#[test]
fn the_json_shape_is_flat_and_tagged_by_status() {
    let (root, catalog, env) = setup();
    root.write("Cache/a.tmp", b"a").unwrap();
    let report = scan_catalog(&catalog, &env, &ScanRequest::default(), now_filetime()).unwrap();
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["rules"][0]["id"], "test.cache");
    assert_eq!(json["rules"][0]["status"], "scanned");
    assert_eq!(json["rules"][0]["files"], 1);
    assert_eq!(json["rules"][1]["status"], "disabled");
    assert_eq!(json["rules"][2]["status"], "unavailable");
    assert!(json["total_bytes"].as_u64().unwrap() > 0);
}

#[test]
fn the_built_in_catalog_scans_on_this_pc_without_changing_anything() {
    // Read-only reality check: every built-in rule gets an answer, none is skipped silently.
    let report = scan_this_pc(&ScanRequest::default()).unwrap();
    let catalog = lw_catalog::embedded().unwrap();
    assert_eq!(report.rules.len(), catalog.rules().len());
}

#[test]
fn engine_errors_read_as_plain_words() {
    let errors = [
        EngineError::Catalog(vec![]),
        EngineError::Request(ScanRequestError::UnknownRule("x.y".into())),
        EngineError::Environment(EnvError::Path(lw_safety::CanonError::Unresolvable)),
    ];
    for e in errors {
        assert_ne!(e.to_string(), "");
    }
}
