//! Dependency-graph rule: only `lw-engine` and `lw-cli` may depend on `lw-exec`.
//!
//! Why it exists: with the forbidden-API scan, this is the second half of invariant S3. A
//! read-only crate that cannot even link against the Executor cannot call it by accident.
//! Normal, dev and build dependencies all count.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

/// The crate that owns every mutation.
const EXECUTOR: &str = "lw-exec";
/// The only crates allowed to depend on it.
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
    violations(&metadata)
}

/// Pure part of the rule, split out so it can be tested without running cargo.
pub fn violations(metadata: &Value) -> Result<Vec<String>> {
    let packages = metadata["packages"]
        .as_array()
        .context("metadata has no `packages` list")?;
    let mut found = Vec::new();
    for package in packages {
        let name = package["name"].as_str().context("package without a name")?;
        if name == EXECUTOR || ALLOWED_DEPENDENTS.contains(&name) {
            continue;
        }
        let dependencies = package["dependencies"].as_array().into_iter().flatten();
        for dependency in dependencies {
            if dependency["name"].as_str() == Some(EXECUTOR) {
                let kind = dependency["kind"].as_str().unwrap_or("normal");
                found.push(format!(
                    "{name} has a {kind} dependency on {EXECUTOR}; only {} may",
                    ALLOWED_DEPENDENTS.join(" and ")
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
    fn malformed_metadata_is_an_error_not_a_pass() {
        assert!(violations(&json!({})).is_err());
    }

    #[test]
    fn the_real_workspace_obeys_the_rule() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert_eq!(check_workspace(root).unwrap(), Vec::<String>::new());
    }
}
