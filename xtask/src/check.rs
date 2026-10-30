//! `cargo xtask check`: everything CI runs, in one command (docs/ARCHITECTURE.md §12).
//!
//! Why it exists: the owner never reads code (D14), so "green" has to mean something. Each step
//! reports pass / FAIL / skipped / not-yet, and steps that have nothing to check yet say so
//! instead of quietly counting as passed.

use std::path::Path;
use std::process::{Command, ExitCode};

use anyhow::{Context, Result};

use crate::{coverage, deps, forbidden};

enum Outcome {
    Pass,
    Fail(String),
    /// Deliberately not run this time (the user asked for it).
    Skipped(&'static str),
    /// Nothing to check until a later milestone.
    NotYet(&'static str),
}

pub fn run(root: &Path, args: &[String]) -> Result<ExitCode> {
    let skip_hook_test = args.iter().any(|a| a == "--skip-hook-test");
    let skip_coverage = args.iter().any(|a| a == "--skip-coverage");
    if let Some(unknown) = args
        .iter()
        .find(|a| *a != "--skip-hook-test" && *a != "--skip-coverage")
    {
        anyhow::bail!("unknown option `{unknown}` (known: --skip-hook-test, --skip-coverage)");
    }

    let mut results: Vec<(&str, Outcome)> = Vec::new();
    let mut step = |name: &'static str, outcome: Result<Outcome>| {
        let outcome = outcome.unwrap_or_else(|e| Outcome::Fail(format!("{e:#}")));
        results.push((name, outcome));
    };

    step("rustfmt", cargo(root, &["fmt", "--all", "--", "--check"]));
    step(
        "clippy",
        cargo(
            root,
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        ),
    );
    step("tests", cargo(root, &["test", "--workspace"]));
    step("forbidden-API scan", forbidden_scan(root));
    step("dependency rule", dependency_rule(root));
    step("cargo-deny", cargo(root, &["deny", "check"]));
    step(
        "host-guard hook self-test",
        if skip_hook_test {
            Ok(Outcome::Skipped("--skip-hook-test"))
        } else {
            hook_self_test(root)
        },
    );
    step(
        "catalog validation",
        Ok(Outcome::NotYet("no catalog until milestone M2")),
    );
    step(
        "lw-safety coverage gate",
        if skip_coverage {
            Ok(Outcome::Skipped("--skip-coverage"))
        } else {
            coverage_gate(root)
        },
    );

    println!("\n== xtask check: summary ==");
    let mut failed = false;
    for (name, outcome) in &results {
        match outcome {
            Outcome::Pass => println!("  pass     {name}"),
            Outcome::Fail(why) => {
                failed = true;
                println!("  FAIL     {name}: {why}");
            }
            Outcome::Skipped(why) => println!("  skipped  {name} ({why})"),
            Outcome::NotYet(why) => println!("  not yet  {name} ({why})"),
        }
    }
    if failed {
        println!("\ncheck FAILED");
        Ok(ExitCode::FAILURE)
    } else {
        println!("\ncheck passed (skipped and not-yet steps are NOT counted as proof)");
        Ok(ExitCode::SUCCESS)
    }
}

/// Runs a cargo subcommand in the workspace root, streaming its output.
fn cargo(root: &Path, args: &[&str]) -> Result<Outcome> {
    println!("\n== cargo {} ==", args.join(" "));
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(args)
        .current_dir(root)
        .status()
        .context("could not start cargo")?;
    Ok(exit_outcome(status.success(), status.code()))
}

fn exit_outcome(success: bool, code: Option<i32>) -> Outcome {
    if success {
        Outcome::Pass
    } else {
        Outcome::Fail(format!(
            "exit code {}",
            code.map_or("?".into(), |c| c.to_string())
        ))
    }
}

fn forbidden_scan(root: &Path) -> Result<Outcome> {
    println!("\n== forbidden-API scan ==");
    let found = forbidden::scan_workspace(root)?;
    if found.is_empty() {
        return Ok(Outcome::Pass);
    }
    for v in &found {
        println!("  {}:{}: `{}`", v.file.display(), v.line, v.token);
    }
    Ok(Outcome::Fail(format!(
        "{} mutating API mention(s) outside lw-exec (invariant S3)",
        found.len()
    )))
}

fn dependency_rule(root: &Path) -> Result<Outcome> {
    println!("\n== dependency rule ==");
    let found = deps::check_workspace(root)?;
    if found.is_empty() {
        return Ok(Outcome::Pass);
    }
    for v in &found {
        println!("  {v}");
    }
    Ok(Outcome::Fail(format!(
        "{} violation(s) (invariant S3)",
        found.len()
    )))
}

/// 100% line coverage of `lw-safety` (decision T14; branch coverage needs nightly). Test files
/// (`*_tests.rs`) and the other crates that get instrumented along with it are not measured, so
/// the number says how much of the Guard's own code the tests execute.
fn coverage_gate(root: &Path) -> Result<Outcome> {
    println!("\n== lw-safety line coverage ==");
    let report = root.join("target").join("lw-safety.lcov");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args([
            "llvm-cov",
            "-p",
            "lw-safety",
            "--ignore-filename-regex",
            r"_tests\.rs$|lw-core|lw-win",
            "--lcov",
            "--output-path",
        ])
        .arg(&report)
        .current_dir(root)
        .status()
        .context("could not start cargo llvm-cov")?;
    if !status.success() {
        return Ok(Outcome::Fail("the tests failed under coverage".into()));
    }
    let lcov = std::fs::read_to_string(&report).context("could not read the lcov report")?;
    let coverage = coverage::parse_lcov(&lcov);
    if coverage.found == 0 {
        return Ok(Outcome::Fail("the report measured no lines".into()));
    }
    for (file, line) in &coverage.missed {
        println!("  not covered: {file}:{line}");
    }
    if coverage.missed.is_empty() {
        println!("  all {} instrumented lines ran", coverage.found);
        Ok(Outcome::Pass)
    } else {
        Ok(Outcome::Fail(format!(
            "{} of {} lines never ran (invariant coverage, decision T14)",
            coverage.missed.len(),
            coverage.found
        )))
    }
}

/// Runs the hook's own test cases. `-ExecutionPolicy Bypass` is needed because this machine
/// blocks unsigned scripts; Claude Code starts the same script the same way (`.claude/settings.json`).
fn hook_self_test(root: &Path) -> Result<Outcome> {
    println!("\n== host-guard hook self-test ==");
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            ".claude/hooks/guard-host.ps1",
            "-SelfTest",
        ])
        .current_dir(root)
        .status()
        .context("could not start powershell.exe")?;
    Ok(exit_outcome(status.success(), status.code()))
}
