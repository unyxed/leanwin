//! `cargo xtask sandbox`: run the release build inside Windows Sandbox and collect the result.
//!
//! Why it exists: destructive behavior may only be tested in a disposable Windows
//! (docs/TESTING.md §4, decision T5). This is the M0 skeleton: it proves the round trip
//! (build, hand the exe to the sandbox read-only, get a result file back) with a hello-world
//! script. Later milestones grow `tools/sandbox/e2e.ps1`.
//!
//! Launch method: open the `.wsb` via the file association (`cmd /C start`). The `wsb` CLI is
//! not used (decision T9). The generated config MUST end in `.wsb`: Windows Sandbox silently
//! ignores a config file with any other extension and starts with defaults (nothing mapped,
//! nothing run). An earlier name, `e2e.wsb.generated`, failed exactly that way. The sandbox shuts itself down at the end of the script, so this program
//! never kills a host process.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::Value;

const TIMEOUT: Duration = Duration::from_mins(90);
const POLL: Duration = Duration::from_secs(2);
/// File name of the rendered config under `target/`. Must end in `.wsb` (see module docs).
const GENERATED_CONFIG: &str = "e2e.generated.wsb";

pub fn run(root: &Path) -> Result<ExitCode> {
    sandbox_launcher()?;
    if let Some(name) = running_sandbox_process()? {
        bail!(
            "Windows Sandbox seems to be running already ({name}). Only one can run at a time: \
             close it and try again."
        );
    }

    println!("== building release ==");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let built = Command::new(cargo)
        .args(["build", "--release", "-p", "lw-cli"])
        .current_dir(root)
        .status()
        .context("could not start cargo")?;
    if !built.success() {
        bail!("release build failed");
    }

    let target = root.join("target");
    let dist = fresh_dir(&target.join("sandbox-dist"))?;
    let results = fresh_dir(&target.join("sandbox-results"))?;
    fs::copy(
        target.join("release").join("leanwin.exe"),
        dist.join("leanwin.exe"),
    )
    .context("could not copy leanwin.exe")?;
    copy_dir(&root.join("tools").join("sandbox"), &dist)?;
    // For the first attempts at the system cleanup scenarios only: skip everything else (the test
    // programs, hashing, the older end-to-end sections). The full run is what counts as evidence.
    let m5_only = std::env::var_os("LEANWIN_SANDBOX_M5_ONLY").is_some();
    if m5_only {
        println!("== M5 scenarios only (LEANWIN_SANDBOX_M5_ONLY is set) ==");
        fs::write(dist.join("m5-only"), "")?;
    } else {
        let tests = build_test_programs(root, &dist)?;
        println!("== {} test programs go into the sandbox ==", tests.len());
    }

    let config = render_template(
        &fs::read_to_string(root.join("tools/sandbox/e2e.wsb.template"))
            .context("could not read the .wsb template")?,
        &dist,
        &results,
    );
    let config_path = target.join(GENERATED_CONFIG);
    fs::write(&config_path, config)?;

    println!("== starting Windows Sandbox (no network; a window will open) ==");
    // Open the .wsb through the Windows file association, like a double-click.
    Command::new("cmd.exe")
        .args(["/C", "start", ""])
        .arg(&config_path)
        .status()
        .context("could not open the .wsb file")?;

    let done = results.join("DONE");
    let started = Instant::now();
    while !done.exists() {
        if started.elapsed() > TIMEOUT {
            bail!("no result after 90 minutes. Close the Windows Sandbox window and try again.");
        }
        std::thread::sleep(POLL);
    }

    println!("== results ==");
    println!(
        "{}",
        fs::read_to_string(results.join("results.md")).unwrap_or_default()
    );
    let json: Value = serde_json::from_str(&fs::read_to_string(results.join("results.json"))?)
        .context("results.json is not valid JSON")?;
    if json["passed"].as_bool() == Some(true) {
        println!("sandbox: PASSED");
        Ok(ExitCode::SUCCESS)
    } else {
        println!("sandbox: FAILED");
        Ok(ExitCode::FAILURE)
    }
}

/// Packages whose test programs run inside the sandbox, and whether their unit tests (the
/// `lib` target) go too. `lw-safety`'s unit tests read the path corpus from the source tree
/// through a path fixed at build time, which does not exist in the sandbox; they run on the host
/// and in CI instead, so only its integration tests are shipped.
const SANDBOX_PACKAGES: &[(&str, bool)] = &[
    ("lw-win", true),
    ("lw-exec", true),
    ("lw-testkit", true),
    ("lw-scan", true),
    ("lw-safety", false),
];

/// Builds the (debug, so still confined to test roots, S16) test programs of
/// [`SANDBOX_PACKAGES`] and copies them to `<dist>\tests\`. Returns their file names.
fn build_test_programs(root: &Path, dist: &Path) -> Result<Vec<String>> {
    let tests_dir = dist.join("tests");
    fs::create_dir_all(&tests_dir)?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut copied = Vec::new();
    for (package, with_unit_tests) in SANDBOX_PACKAGES {
        println!("== building the test programs of {package} ==");
        let output = Command::new(&cargo)
            .args(["test", "--no-run", "--message-format=json", "-p", package])
            .current_dir(root)
            .stderr(std::process::Stdio::inherit())
            .output()
            .context("could not start cargo")?;
        if !output.status.success() {
            bail!("building the test programs of {package} failed");
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        for (name, exe) in test_executables(&stdout, *with_unit_tests) {
            let file = format!("{package}-{name}.exe");
            fs::copy(&exe, tests_dir.join(&file))
                .with_context(|| format!("could not copy {}", exe.display()))?;
            copied.push(file);
        }
    }
    if copied.is_empty() {
        bail!("no test programs were built");
    }
    Ok(copied)
}

/// Reads `cargo --message-format=json` output and returns `(target name, executable)` for every
/// test program. Library unit tests are included only when `with_unit_tests` is set.
fn test_executables(cargo_json: &str, with_unit_tests: bool) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for line in cargo_json.lines() {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact" || message["profile"]["test"] != true {
            continue;
        }
        let (Some(exe), Some(name)) = (
            message["executable"].as_str(),
            message["target"]["name"].as_str(),
        ) else {
            continue;
        };
        let kinds = &message["target"]["kind"];
        let is_integration_test = kinds
            .as_array()
            .is_some_and(|k| k.iter().any(|v| v == "test"));
        let is_unit_test = kinds
            .as_array()
            .is_some_and(|k| k.iter().any(|v| v == "lib"));
        if is_integration_test || (with_unit_tests && is_unit_test) {
            let label = if is_unit_test && !is_integration_test {
                format!("unit-{name}")
            } else {
                name.to_string()
            };
            found.push((label, PathBuf::from(exe)));
        }
    }
    found
}

/// `%SystemRoot%\System32\WindowsSandbox.exe`, or a clear error if the feature is off.
fn sandbox_launcher() -> Result<PathBuf> {
    let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let path = PathBuf::from(system_root)
        .join("System32")
        .join("WindowsSandbox.exe");
    if !path.is_file() {
        bail!(
            "WindowsSandbox.exe not found. Enable the Windows Sandbox optional feature \
             (needs admin and a reboot), then retry."
        );
    }
    Ok(path)
}

/// Read-only check of the process list for any Windows Sandbox process.
fn running_sandbox_process() -> Result<Option<String>> {
    let output = Command::new("tasklist.exe")
        .args(["/FO", "CSV", "/NH"])
        .output()
        .context("could not run tasklist.exe")?;
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text
        .lines()
        .filter_map(|l| l.split(',').next())
        .map(|n| n.trim_matches('"'))
        .find(|n| n.to_ascii_lowercase().starts_with("windowssandbox"))
        .map(str::to_string))
}

/// Fills in the two host paths. Paths are made absolute and lose any `\\?\` prefix.
fn render_template(template: &str, dist: &Path, results: &Path) -> String {
    template
        .replace("{{DIST}}", &plain_path(dist))
        .replace("{{RESULTS}}", &plain_path(results))
}

fn plain_path(p: &Path) -> String {
    let abs = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.to_string_lossy().into_owned();
    s.strip_prefix(r"\\?\").map_or(s.clone(), str::to_string)
}

/// Recreates `dir` empty. Only ever called on paths under `<repo>/target/`.
fn fresh_dir(dir: &Path) -> Result<PathBuf> {
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    fs::create_dir_all(dir)?;
    Ok(dir.to_path_buf())
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    for entry in fs::read_dir(from)? {
        let path = entry?.path();
        if path.is_file() && path.extension().is_none_or(|e| e != "template") {
            fs::copy(
                &path,
                to.join(path.file_name().context("file without a name")?),
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_placeholders_are_replaced() {
        let out = render_template(
            "<A>{{DIST}}</A><B>{{RESULTS}}</B>",
            Path::new("C:\\no\\such\\dist"),
            Path::new("C:\\no\\such\\results"),
        );
        assert_eq!(out, "<A>C:\\no\\such\\dist</A><B>C:\\no\\such\\results</B>");
    }

    /// Windows Sandbox only reads a config whose file name ends in `.wsb`; anything else starts
    /// a default sandbox silently. This is what broke the first M0 runs.
    #[test]
    fn the_generated_config_has_the_wsb_extension() {
        assert_eq!(
            Path::new(GENERATED_CONFIG)
                .extension()
                .and_then(|e| e.to_str()),
            Some("wsb")
        );
    }

    /// Keep the template a plain `<Configuration>` document with no comments, so there is no
    /// XML-comment pitfall (`--` inside a comment). Keep notes here instead.
    #[test]
    fn test_programs_are_picked_out_of_cargos_json_output() {
        let lines = [
            r#"{"reason":"compiler-artifact","profile":{"test":true},"executable":"C:\\t\\a-unit.exe","target":{"name":"lw_a","kind":["lib"]}}"#,
            r#"{"reason":"compiler-artifact","profile":{"test":true},"executable":"C:\\t\\a-it.exe","target":{"name":"executor","kind":["test"]}}"#,
            r#"{"reason":"compiler-artifact","profile":{"test":false},"executable":null,"target":{"name":"lw_a","kind":["lib"]}}"#,
            r#"{"reason":"compiler-artifact","profile":{"test":false},"executable":"C:\\t\\leanwin.exe","target":{"name":"leanwin","kind":["bin"]}}"#,
            r#"{"reason":"build-finished","success":true}"#,
            "not json at all",
        ]
        .join("\n");
        let with = test_executables(&lines, true);
        assert_eq!(with.len(), 2);
        assert_eq!(with[0].0, "unit-lw_a");
        assert_eq!(with[1].0, "executor");
        let without = test_executables(&lines, false);
        assert_eq!(without.len(), 1);
        assert_eq!(without[0].0, "executor");
        assert_eq!(without[0].1, PathBuf::from("C:\\t\\a-it.exe"));
    }

    #[test]
    fn the_template_has_no_comments() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let t = fs::read_to_string(root.join("tools/sandbox/e2e.wsb.template")).unwrap();
        assert!(t.starts_with("<Configuration>"));
        assert!(!t.contains("<!--"));
    }

    #[test]
    fn the_real_template_has_exactly_the_expected_placeholders() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let t = fs::read_to_string(root.join("tools/sandbox/e2e.wsb.template")).unwrap();
        assert_eq!(t.matches("<HostFolder>{{DIST}}</HostFolder>").count(), 1);
        assert_eq!(t.matches("<HostFolder>{{RESULTS}}</HostFolder>").count(), 1);
        assert!(t.contains("<Networking>Disable</Networking>"));
        assert!(t.contains("<ReadOnly>true</ReadOnly>"));
    }
}
