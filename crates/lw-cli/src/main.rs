//! `leanwin.exe` entry point: argument parsing and exit codes only; the work lives in `lw-engine`.

mod strings;

use std::process::ExitCode;

use clap::Parser;

/// Command line of `leanwin`. Subcommands arrive with milestone M2.
#[derive(Parser)]
#[command(name = "leanwin", version, about = strings::ABOUT)]
struct Cli {}

fn main() -> ExitCode {
    let Cli {} = Cli::parse();
    println!("{}", strings::NOT_BUILT_YET);
    ExitCode::SUCCESS
}
