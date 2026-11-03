//! `leanwin.exe` entry point: argument parsing and exit codes only; the work lives in `lw-engine`.

mod analyze_cmd;
mod clean_cmd;
mod discover_cmd;
mod doctor_cmd;
mod elevated_cmd;
mod scan_cmd;
mod strings;
mod system_cmd;
mod ticker;
mod undo_cmd;

use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use clean_cmd::Output;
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
    #[command(about = strings::DISCOVER_ABOUT)]
    Discover(DiscoverArgs),
    #[command(about = strings::ANALYZE_ABOUT)]
    Analyze(AnalyzeArgs),
    #[command(about = strings::HISTORY_ABOUT)]
    History(JsonArgs),
    #[command(about = strings::RESTORE_ABOUT)]
    Restore(RestoreArgs),
    #[command(subcommand, about = strings::QUARANTINE_ABOUT)]
    Quarantine(QuarantineCommand),
    #[command(about = strings::DOCTOR_ABOUT)]
    Doctor(JsonArgs),
    #[command(about = strings::SYSTEM_ABOUT)]
    System(JsonArgs),
    #[command(hide = true, about = strings::ELEVATED_ABOUT)]
    Elevated(ElevatedArgs),
}

#[derive(Args)]
struct ElevatedArgs {
    #[arg(value_name = "FILE", help = strings::ELEVATED_FILE_HELP)]
    file: std::path::PathBuf,
}

#[derive(Subcommand)]
enum QuarantineCommand {
    #[command(about = strings::PURGE_ABOUT)]
    Purge(PurgeArgs),
}

#[derive(Args)]
struct JsonArgs {
    #[arg(long, help = strings::JSON_HELP)]
    json: bool,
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
    #[arg(long, value_name = "PATH", help = strings::FOUND_HELP)]
    found: Vec<String>,
    #[arg(long, help = strings::YES_HELP)]
    yes: bool,
    #[arg(long, help = strings::JSON_HELP)]
    json: bool,
}

#[derive(Args)]
struct DiscoverArgs {
    #[arg(long, value_name = "MIB", help = strings::MIN_SIZE_HELP)]
    min_size_mb: Option<u64>,
    #[arg(long, help = strings::JSON_HELP)]
    json: bool,
}

#[derive(Args)]
struct AnalyzeArgs {
    #[arg(value_name = "PATH", help = strings::ANALYZE_PATH_HELP)]
    path: String,
    #[arg(long, value_name = "N", default_value_t = 20, help = strings::TOP_HELP)]
    top: usize,
    #[arg(long, value_enum, default_value_t = MethodArg::Auto, help = strings::METHOD_HELP)]
    method: MethodArg,
    #[arg(long, help = strings::JSON_HELP)]
    json: bool,
}

/// How `analyze` reads the disk.
#[derive(Clone, Copy, ValueEnum)]
enum MethodArg {
    Auto,
    Walker,
    Mft,
}

impl From<MethodArg> for lw_engine::Method {
    fn from(arg: MethodArg) -> Self {
        match arg {
            MethodArg::Auto => lw_engine::Method::Auto,
            MethodArg::Walker => lw_engine::Method::Walker,
            MethodArg::Mft => lw_engine::Method::Mft,
        }
    }
}

#[derive(Args)]
struct RestoreArgs {
    #[arg(value_name = "SESSION", help = strings::SESSION_HELP)]
    session: String,
    #[arg(value_name = "ITEM", help = strings::ITEMS_HELP)]
    items: Vec<u64>,
    #[arg(long, help = strings::JSON_HELP)]
    json: bool,
}

// The four flags are the command line itself; grouping them would only hide that.
#[allow(clippy::struct_excessive_bools)]
#[derive(Args)]
struct PurgeArgs {
    #[arg(long, help = strings::EXPIRED_HELP)]
    expired: bool,
    #[arg(long, help = strings::PURGE_ALL_HELP)]
    all: bool,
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

/// Prints a command's answer and turns it into the process exit code (1 for an error message).
fn finish(result: Result<Output, String>) -> ExitCode {
    match result {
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

/// Bare `leanwin`: the interactive screens, when there is a terminal to show them in.
fn open_screens() -> ExitCode {
    use std::io::IsTerminal;
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        println!("{}", strings::NEEDS_A_TERMINAL);
        return ExitCode::SUCCESS;
    }
    match lw_tui::run_this_pc() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// True when this process was started as the administrator copy.
fn is_elevated_command() -> bool {
    std::env::args_os().nth(1).is_some_and(|a| a == "elevated")
}

fn main() -> ExitCode {
    // The administrator copy sets up COM and its security before anything else in the process:
    // Windows accepts that only before other COM use, and the restore point needs it.
    let com_setup = is_elevated_command().then(lw_engine::elevated::prepare_for_restore_points);
    let cli = Cli::parse();
    match cli.command {
        None => open_screens(),
        Some(Command::Scan(args)) => {
            finish(scan_cmd::run(args.json, args.rule).map(|text| Output { text, code: 0 }))
        }
        Some(Command::Clean(args)) if !args.found.is_empty() => {
            if args.rules.is_empty() && !args.all_rules && args.tier.is_none() {
                finish(discover_cmd::clean_found_command(
                    &args.found,
                    args.yes,
                    args.json,
                ))
            } else {
                finish(Err(strings::FOUND_ALONE.to_string()))
            }
        }
        Some(Command::Clean(args)) => finish(clean_cmd::run_command(&clean_cmd::Options {
            rules: args.rules,
            all_rules: args.all_rules,
            tier: args.tier.map(Tier::from),
            yes: args.yes,
            json: args.json,
        })),
        Some(Command::Discover(args)) => {
            finish(discover_cmd::discover_command(args.min_size_mb, args.json))
        }
        Some(Command::Analyze(args)) => finish(analyze_cmd::analyze_command(
            &args.path,
            args.top,
            args.json,
            args.method.into(),
        )),
        Some(Command::Elevated(args)) => {
            let problem = com_setup.and_then(Result::err);
            ExitCode::from(elevated_cmd::run_command(&args.file, problem.as_deref()))
        }
        Some(Command::History(args)) => finish(undo_cmd::history_command(args.json)),
        Some(Command::Restore(args)) => finish(undo_cmd::restore_command(
            &args.session,
            &args.items,
            args.json,
        )),
        Some(Command::Quarantine(QuarantineCommand::Purge(args))) => {
            finish(undo_cmd::purge_command(undo_cmd::PurgeOptions {
                expired: args.expired,
                all: args.all,
                yes: args.yes,
                json: args.json,
            }))
        }
        Some(Command::Doctor(args)) => finish(doctor_cmd::run_command(args.json)),
        Some(Command::System(args)) => finish(system_cmd::run_command(args.json)),
    }
}
