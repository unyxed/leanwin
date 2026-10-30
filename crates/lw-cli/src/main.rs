//! `leanwin.exe` entry point: argument parsing and exit codes only; the work lives in `lw-engine`.

mod scan_cmd;
mod strings;

use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

/// Command line of `leanwin`.
#[derive(Parser)]
#[command(name = "leanwin", version, about = strings::ABOUT)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = strings::SCAN_ABOUT)]
    Scan(ScanArgs),
}

#[derive(Args)]
struct ScanArgs {
    #[arg(long, help = strings::JSON_HELP)]
    json: bool,
    #[arg(long, value_name = "ID", help = strings::RULE_HELP)]
    rule: Option<String>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        None => {
            println!("{}", strings::NOT_BUILT_YET);
            ExitCode::SUCCESS
        }
        Some(Command::Scan(args)) => match scan_cmd::run(args.json, args.rule) {
            Ok(text) => {
                println!("{text}");
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("{message}");
                ExitCode::FAILURE
            }
        },
    }
}
