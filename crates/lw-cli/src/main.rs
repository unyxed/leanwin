//! `leanwin.exe` entry point: argument parsing and exit codes only; the work lives in `lw-engine`.

mod clean_cmd;
mod scan_cmd;
mod strings;

use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use lw_core::Tier;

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
    #[command(about = strings::CLEAN_ABOUT)]
    Clean(CleanArgs),
}

#[derive(Args)]
struct ScanArgs {
    #[arg(long, help = strings::JSON_HELP)]
    json: bool,
    #[arg(long, value_name = "ID", help = strings::RULE_HELP)]
    rule: Option<String>,
}

#[derive(Args)]
struct CleanArgs {
    #[arg(long = "rule", value_name = "ID", help = strings::CLEAN_RULE_HELP)]
    rules: Vec<String>,
    #[arg(long, help = strings::ALL_RULES_HELP)]
    all_rules: bool,
    #[arg(long, value_enum, help = strings::TIER_HELP)]
    tier: Option<TierArg>,
    #[arg(long, help = strings::YES_HELP)]
    yes: bool,
    #[arg(long, help = strings::JSON_HELP)]
    json: bool,
}

/// The tiers `clean` can be narrowed to. System and review rules are not cleaned this way.
#[derive(Clone, Copy, ValueEnum)]
enum TierArg {
    Safe,
    Moderate,
}

impl From<TierArg> for Tier {
    fn from(arg: TierArg) -> Tier {
        match arg {
            TierArg::Safe => Tier::Safe,
            TierArg::Moderate => Tier::Moderate,
        }
    }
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
        Some(Command::Clean(args)) => {
            let options = clean_cmd::Options {
                rules: args.rules,
                all_rules: args.all_rules,
                tier: args.tier.map(Tier::from),
                yes: args.yes,
                json: args.json,
            };
            match clean_cmd::run_command(&options) {
                Ok(output) => {
                    println!("{}", output.text);
                    ExitCode::from(output.code)
                }
                Err(message) => {
                    eprintln!("{message}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
