//! `cargo xtask`: project automation (checks, sandbox runs, fixtures, release).
//!
//! Why it exists: one command (`cargo xtask check`) is everything CI runs, so "green" means the
//! same thing locally and on GitHub. See docs/ARCHITECTURE.md §12 and docs/TESTING.md.

mod check;
mod coverage;
mod deps;
mod fixtures;
mod forbidden;
mod sandbox;

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <command>\n\n  check [--skip-hook-test]   fmt, clippy, tests, forbidden-API scan, dependency rule, deny, hook self-test\n  sandbox                    build release and run the e2e script in Windows Sandbox\n  fixtures [--big]           (administrator) build a test NTFS volume, prove the MFT reader on it\n  release                    (not built yet: milestone M9)";

fn main() -> anyhow::Result<ExitCode> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| anyhow::anyhow!("xtask is not inside the workspace"))?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("check") => check::run(root, &args[1..]),
        Some("sandbox") => sandbox::run(root),
        Some("fixtures") => fixtures::run(root, &args[1..]),
        Some(name @ "release") => {
            println!("`{name}` is not built yet.");
            Ok(ExitCode::from(2))
        }
        _ => {
            println!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}
