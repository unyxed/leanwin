//! Dependency-graph rules.
//!
//! 1. Only `lw-engine` and `lw-cli` may depend on `lw-exec`. With the forbidden-API scan, this is
//!    the second half of invariant S3: a read-only crate that cannot even link against the
//!    Executor cannot call it by accident. Normal, dev and build dependencies all count.
//! 2. `lw-testkit` may only ever be a dev-dependency (decision T13). It is exempt from the
//!    forbidden-API scan because it creates and removes files; this rule keeps it out of any
//!    shipped binary.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

/// The crate that owns every mutation.
const EXECUTOR: &str = "lw-exec";
/// The test-only harness crate.
const TESTKIT: &str = "lw-testkit";
/// The crate that holds the Guard.
const SAFETY: &str = "lw-safety";
/// A Guard feature that makes approvals without a real machine. Tests only (SAFETY S16).
const TEST_SUPPORT: &str = "test-support";
/// The only crates allowed to depend on the executor.
const ALLOWED_DEPENDENTS: &[&str] = &["lw-engine", "lw-cli"];

/// Reads `cargo metadata` for the workspace and returns one message per violation.
pub fn check_workspace(root: &Path) -> Result<Vec<String>> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(root)
        .output()
        .context("could not run `cargo metadata`")?;
    if !output.status.success() {
        bail!(
            "`cargo metadata` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let metadata: Value =
        serde_json::from_slice(&output.stdout).context("`cargo metadata` gave invalid JSON")?;
    let mut found = violations(&metadata)?;
    found.extend(forged_approvals(root)?);
    Ok(found)
}

/// Files outside the test files that make a tool approval without the Guard. That function exists
/// only so other crates' tests can reach the code after the door; shipped code must never call it.
pub fn forged_approvals(root: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut pending = vec![root.join("crates")];
    while let Some(dir) = pending.pop() {
        for entry in
            std::fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))?
        {
            let path = entry?.path();
            if path.is_dir() {
                // Integration tests live in `tests/` and are test code by definition.
                if path
                    .file_name()
                    .is_some_and(|n| n == "tests" || n == "target")
                {
                    continue;
                }
                pending.push(path);
                continue;
            }
            let is_rust = path.extension().is_some_and(|e| e == "rs");
            let is_test_file = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with("_tests.rs"));
            if !is_rust || is_test_file {
                continue;
            }
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            if text.contains("AuthorizedTool::for_test")
                || text.contains("AuthorizedRestorePoint::for_test")
            {
                found.push(format!(
                    "{} makes a tool approval without the Guard; only *_tests.rs files may",
                    path.strip_prefix(root).unwrap_or(&path).display()
                ));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Pure part of the rule, split out so it can be tested without running cargo.
pub fn violations(metadata: &Value) -> Result<Vec<String>> {
    let packages = metadata["packages"]
        .as_array()
        .context("metadata has no `packages` list")?;
    let mut found = Vec::new();
    for package in packages {
        let name = package["name"].as_str().context("package without a name")?;
        // A crate could also switch the feature on through a feature of its own
        // (`foo = ["lw-safety/test-support"]`), which would reach every build that enables `foo`.
        for (feature, members) in package["features"].as_object().into_iter().flatten() {
            let turns_it_on = members.as_array().into_iter().flatten().any(|m| {
                m.as_str().is_some_and(|m| {
                    m.strip_prefix(SAFETY).is_some_and(|rest| {
                        rest.trim_start_matches('?') == format!("/{TEST_SUPPORT}")
                    })
                })
            });
            if turns_it_on && name != SAFETY {
                found.push(format!(
                    "{name} has a feature `{feature}` that turns on `{TEST_SUPPORT}` of {SAFETY}; only a dev-dependency may"
                ));
            }
        }
        let dependencies = package["dependencies"].as_array().into_iter().flatten();
        for dependency in dependencies {
            let kind = dependency["kind"].as_str().unwrap_or("normal");
            let target = dependency["name"].as_str();
            if target == Some(EXECUTOR) && name != EXECUTOR && !ALLOWED_DEPENDENTS.contains(&name) {
                found.push(format!(
                    "{name} has a {kind} dependency on {EXECUTOR}; only {} may",
                    ALLOWED_DEPENDENTS.join(" and ")
                ));
            }
            let features = dependency["features"].as_array().into_iter().flatten();
            let enables_test_support = features.into_iter().any(|f| f == TEST_SUPPORT);
            if target == Some(SAFETY) && enables_test_support && kind != "dev" {
                found.push(format!(
                    "{name} turns on `{TEST_SUPPORT}` of {SAFETY} in a {kind} dependency; it may only be a dev-dependency"
                ));
            }
            if target == Some(TESTKIT) && kind != "dev" {
                found.push(format!(
                    "{name} has a {kind} dependency on {TESTKIT}; it may only be a dev-dependency"
                ));
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn metadata(deps: &[(&str, &str, Option<&str>)]) -> Value {
        let mut packages = vec![json!({"name": "lw-exec", "dependencies": []})];
        for (name, dep, kind) in deps {
            packages.push(json!({
                "name": name,
                "dependencies": [{"name": dep, "kind": kind}]
            }));
        }
        json!({ "packages": packages })
    }

    #[test]
    fn engine_and_cli_may_depend_on_the_executor() {
        let m = metadata(&[("lw-engine", "lw-exec", None), ("lw-cli", "lw-exec", None)]);
        assert_eq!(violations(&m).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn any_other_crate_is_rejected_whatever_the_kind() {
        for kind in [None, Some("dev"), Some("build")] {
            let m = metadata(&[("lw-scan", "lw-exec", kind)]);
            let found = violations(&m).unwrap();
            assert_eq!(found.len(), 1, "kind {kind:?}");
            assert!(found[0].starts_with("lw-scan has a"));
        }
    }

    #[test]
    fn unrelated_dependencies_are_fine() {
        let m = metadata(&[("lw-scan", "lw-core", None)]);
        assert_eq!(violations(&m).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn the_testkit_may_only_be_a_dev_dependency() {
        let ok = metadata(&[("lw-safety", "lw-testkit", Some("dev"))]);
        assert_eq!(violations(&ok).unwrap(), Vec::<String>::new());
        for kind in [None, Some("build")] {
            let bad = metadata(&[("lw-cli", "lw-testkit", kind)]);
            let found = violations(&bad).unwrap();
            assert_eq!(found.len(), 1, "kind {kind:?}");
            assert!(found[0].contains("only be a dev-dependency"));
        }
    }

    #[test]
    fn the_guard_test_support_feature_may_only_be_turned_on_by_dev_dependencies() {
        let with = |kind: Option<&str>| {
            json!({ "packages": [{
                "name": "lw-exec",
                "dependencies": [{"name": "lw-safety", "kind": kind, "features": ["test-support"]}]
            }]})
        };
        assert_eq!(
            violations(&with(Some("dev"))).unwrap(),
            Vec::<String>::new()
        );
        for kind in [None, Some("build")] {
            let found = violations(&with(kind)).unwrap();
            assert_eq!(found.len(), 1, "kind {kind:?}");
            assert!(found[0].contains("test-support"));
        }
        // A normal dependency that does not turn the feature on is fine.
        let plain = json!({ "packages": [{
            "name": "lw-exec",
            "dependencies": [{"name": "lw-safety", "kind": null, "features": []}]
        }]});
        assert_eq!(violations(&plain).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_feature_of_another_crate_may_not_turn_the_guard_test_support_on() {
        for member in ["lw-safety/test-support", "lw-safety?/test-support"] {
            let m = json!({ "packages": [{
                "name": "lw-engine",
                "dependencies": [],
                "features": { "handy": [member] }
            }]});
            let found = violations(&m).unwrap();
            assert_eq!(found.len(), 1, "{member}");
            assert!(found[0].contains("handy"));
        }
        let unrelated = json!({ "packages": [{
            "name": "lw-engine",
            "dependencies": [],
            "features": { "fast": ["lw-scan/parallel"] }
        }]});
        assert_eq!(violations(&unrelated).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn forged_tool_approvals_are_found_outside_test_files() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("lw-engine").join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("clean.rs"),
            "let a = AuthorizedTool::for_test(op);",
        )
        .unwrap();
        std::fs::write(
            src.join("clean_tests.rs"),
            "let a = AuthorizedTool::for_test(op);",
        )
        .unwrap();
        std::fs::write(src.join("other.rs"), "let a = Limits::for_test(1, 2);").unwrap();
        let found = forged_approvals(dir.path()).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("clean.rs"));
    }

    #[test]
    fn the_real_workspace_has_no_forged_tool_approvals() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert_eq!(forged_approvals(root).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn malformed_metadata_is_an_error_not_a_pass() {
        assert!(violations(&json!({})).is_err());
    }

    #[test]
    fn the_real_workspace_obeys_the_rule() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert_eq!(check_workspace(root).unwrap(), Vec::<String>::new());
    }
}
