use std::cell::Cell;
use std::io::Cursor;

use lw_engine::elevated::{Preview, open_with};
use lw_engine::handoff::{Handoff, TargetUser};
use lw_engine::system::Section;
use lw_safety::{Confinement, ToolOp, canonicalize};
use lw_testkit::TestRoot;

use super::*;

const NOW: i64 = 140_000_000_000_000_000;
const SID: &str = "S-1-5-21-1004336348-1177238915-682003330-1001";

/// A hand-off for a throw-away profile in a test root, with the component store switched on.
fn prepared() -> (TestRoot, Prepared) {
    let root = TestRoot::new().unwrap();
    let profile = root.mkdir("user").unwrap();
    let mut folders = std::collections::BTreeMap::new();
    folders.insert("Profile".to_string(), profile.display().to_string());
    folders.insert(
        "LocalAppData".to_string(),
        profile.join("AppData").join("Local").display().to_string(),
    );
    folders.insert(
        "RoamingAppData".to_string(),
        profile
            .join("AppData")
            .join("Roaming")
            .display()
            .to_string(),
    );
    let target = TargetUser {
        sid: SID.to_string(),
        profile: profile.display().to_string(),
        folders,
    };
    let text = Handoff::new(NOW, target, &[ToolOp::CleanComponentStore])
        .to_json()
        .unwrap();
    let file = root.write("handoff-cli1.json", text.as_bytes()).unwrap();

    let catalog = lw_engine::embedded_catalog().unwrap();
    let rule = catalog
        .rules()
        .iter()
        .find(|r| r.id.as_str() == "system.component-store")
        .unwrap();
    let settings = lw_engine::Settings::defaults()
        .with_unverified_optin(rule, true)
        .unwrap();
    root.write(
        "user/AppData/Roaming/LeanWin/config.toml",
        settings.to_toml().unwrap().as_bytes(),
    )
    .unwrap();

    let confinement = Confinement::for_this_build(false)
        .with_test_root(canonicalize(root.path().to_str().unwrap()).unwrap())
        .unwrap();
    let shown = profile.display().to_string();
    let prepared = open_with(
        &file,
        NOW,
        &move |sid| Ok((sid == SID).then(|| shown.clone())),
        true,
        &confinement,
    )
    .unwrap();
    (root, prepared)
}

/// Fails the test if anything is launched or made: a development build must refuse first.
struct Forbidden;

impl lw_exec::Spawner for Forbidden {
    fn run(&self, _launch: &lw_exec::Launch) -> io::Result<lw_exec::RawRun> {
        panic!("a development build must not start a tool");
    }
}

impl lw_exec::RestorePointMaker for Forbidden {
    fn create(
        &self,
        _approval: &lw_safety::AuthorizedRestorePoint,
        _description: &str,
    ) -> Result<(), String> {
        panic!("a development build must not make a restore point");
    }
}

fn converse(
    opened: Result<Prepared, ElevatedError>,
    typed: &str,
    run: &dyn Fn(&Prepared) -> io::Result<RunReport>,
) -> (u8, String) {
    converse_with(opened, typed, &|_| no_preview(), run)
}

fn no_preview() -> Preview {
    Preview {
        store: None,
        restore: None,
    }
}

fn converse_with(
    opened: Result<Prepared, ElevatedError>,
    typed: &str,
    preview: &dyn Fn(&Prepared) -> Preview,
    run: &dyn Fn(&Prepared) -> io::Result<RunReport>,
) -> (u8, String) {
    let mut input = Cursor::new(typed.as_bytes().to_vec());
    let mut out = Vec::new();
    let code = session(opened, None, &mut input, &mut out, preview, run);
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn the_plan_is_shown_in_plain_words_before_anything_is_asked() {
    let (_root, prepared) = prepared();
    let text = render_plan(&prepared.target().profile, &prepared.describe(), None);
    assert!(text.contains("administrator copy"));
    assert!(text.contains(&prepared.target().profile));
    assert!(text.contains("1. Make a Windows restore point first"));
    assert!(text.contains("2. Windows component store"));
    assert!(text.contains("Not yet verified on a real PC"));
    // The plan is only the list; the question comes after the figures.
    assert!(!text.contains("Type yes"));
}

#[test]
fn the_figures_come_after_the_plan_and_before_the_question() {
    let (_root, prepared) = prepared();
    let (_code, text) = converse_with(
        Ok(prepared),
        "no\n\n",
        &|_| Preview {
            store: Some(Section::Unreadable("the store figure".to_string())),
            restore: Some(Section::NeedsAdmin),
        },
        &|_| Err(io::Error::other("must not run")),
    );
    let plan = text.find("It will do these things").unwrap();
    let figures = text.find("the store figure").unwrap();
    let question = text.find("Type yes").unwrap();
    assert!(plan < figures && figures < question, "{text}");
    assert!(text.contains("Do not close this window"));
    assert!(text.contains("What Windows reports right now"));
    assert!(
        text.trim_end()
            .ends_with("Press Enter to close this window.")
    );
}

#[test]
fn a_restore_point_set_up_problem_is_shown_as_a_warning() {
    let (_root, prepared) = prepared();
    let text = render_plan(
        &prepared.target().profile,
        &prepared.describe(),
        Some("RPC_E_TOO_LATE"),
    );
    assert!(text.contains("Warning"));
    assert!(text.contains("RPC_E_TOO_LATE"));
}

#[test]
fn anything_but_yes_runs_nothing_and_says_so() {
    for typed in ["", "no\n", "y\n", "yess\n", "\n", "maybe yes\n"] {
        let (_root, prepared) = prepared();
        let ran = Cell::new(false);
        let (code, text) = converse(Ok(prepared), typed, &|_| {
            ran.set(true);
            Err(io::Error::other("must not run"))
        });
        assert!(!ran.get(), "{typed:?}");
        assert_eq!(code, DECLINED, "{typed:?}");
        assert!(text.contains("Nothing was changed."), "{text}");
        assert!(text.contains("Press Enter to close"), "the window waits");
    }
}

#[test]
fn a_piped_yes_with_a_byte_order_mark_or_in_utf16_still_counts() {
    // Windows PowerShell can pipe text with a BOM or as UTF-16; the word is what matters.
    let utf16: Vec<u8> = "yes\r\n\r\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    for typed in [b"\xEF\xBB\xBFyes\r\n\r\n".to_vec(), utf16] {
        let (_root, prepared) = prepared();
        let mut input = Cursor::new(typed);
        let mut out = Vec::new();
        let code = session(
            Ok(prepared),
            None,
            &mut input,
            &mut out,
            &|_| no_preview(),
            &|p| p.run(&Forbidden, &Forbidden),
        );
        let text = String::from_utf8(out).unwrap();
        assert_eq!(code, PROBLEM, "{text}");
        assert!(text.contains("Result"), "{text}");
    }
}

#[test]
fn a_declined_run_says_what_was_read() {
    let (_root, prepared) = prepared();
    let (code, text) = converse(Ok(prepared), "maybe\n\n", &|_| Err(io::Error::other("no")));
    assert_eq!(code, DECLINED);
    assert!(text.contains("\"maybe\""), "{text}");
}

#[test]
fn yes_runs_the_plan_and_the_result_is_reported() {
    let (_root, prepared) = prepared();
    // The input holds the confirmation, then the Enter that closes the window.
    let (code, text) = converse(Ok(prepared), "YES\n\n", &|p| p.run(&Forbidden, &Forbidden));
    assert_eq!(code, PROBLEM, "a development build refuses everything");
    assert!(text.contains("Result"), "{text}");
    assert!(text.contains("not allowed"), "{text}");
    assert!(text.contains("The full record of this run is in"), "{text}");
    assert!(text.contains("Press Enter to close"));
}

#[test]
fn an_error_before_the_plan_is_reported_plainly_and_nothing_runs() {
    let ran = Cell::new(false);
    let (code, text) = converse(Err(ElevatedError::NotAdministrator), "yes\n", &|_| {
        ran.set(true);
        Err(io::Error::other("must not run"))
    });
    assert!(!ran.get());
    assert_eq!(code, PROBLEM);
    assert!(text.contains("administrator rights"));
    assert!(text.contains("Press Enter to close"));
}

#[test]
fn the_window_closes_without_waiting_when_there_is_no_input() {
    // A piped run with nothing more to read must not hang on "Press Enter".
    let (_root, prepared) = prepared();
    let (code, _text) = converse(Ok(prepared), "", &|_| Err(io::Error::other("no")));
    assert_eq!(code, DECLINED);
}

#[test]
fn a_journal_failure_means_nothing_started_and_is_said_so() {
    let (_root, prepared) = prepared();
    let (code, text) = converse(Ok(prepared), "yes\n", &|_| {
        Err(io::Error::other("disk full"))
    });
    assert_eq!(code, PROBLEM);
    assert!(text.contains("could not write its record"), "{text}");
    assert!(text.contains("disk full"));
}

#[test]
fn results_are_worded_for_every_outcome() {
    use lw_engine::system_run::Step;
    let results = vec![
        (
            Step::MakeRestorePoint,
            StepResult::Ran(Outcome::Done(Done::RestorePointMade)),
        ),
        (
            Step::Tool(ToolOp::CleanComponentStore),
            StepResult::Ran(Outcome::Done(Done::ToolRan {
                exit_code: 3010,
                reboot_needed: true,
                output: String::new(),
            })),
        ),
        (
            Step::Tool(ToolOp::HibernateOff),
            StepResult::Ran(Outcome::ToolFailed {
                exit_code: Some(5),
                output: String::new(),
            }),
        ),
        (
            Step::Tool(ToolOp::HibernateReduced),
            StepResult::Ran(Outcome::Skipped("driver_gone")),
        ),
        (
            Step::Tool(ToolOp::HibernateOn),
            StepResult::NotRun("stopped_before_this_step"),
        ),
    ];
    let report = RunReport {
        results,
        stopped_early: true,
        journal: Some(std::path::PathBuf::from("J.jsonl")),
    };
    let text = render_result(&report);
    assert!(text.contains("a restore point is in place"));
    assert!(text.contains("needs a restart"));
    assert!(text.contains("Restart Windows"));
    assert!(text.contains("stopped with code 5"));
    assert!(text.contains("that driver is no longer installed"));
    assert!(text.contains("not started"));
    assert!(text.contains("nothing after it was started"));
    assert!(text.contains("J.jsonl"));
    assert!(!report_is_clean(&report));
}

#[test]
fn skip_reasons_cover_every_code_the_rechecks_give() {
    for code in [
        "restore_point_already_made",
        "driver_gone",
        "driver_changed",
        "driver_not_older",
        "restore_point_not_deletable",
        "recheck_unreadable",
        "something_new",
    ] {
        assert_ne!(skip_reason(code), "");
    }
}

#[test]
fn a_file_rule_is_shown_with_its_figures_and_the_no_undo_warning_and_reported_after() {
    use lw_engine::RuleResult;
    use lw_engine::elevated::FoundFiles;
    use lw_engine::system_run::Step;
    let line = |found: FoundFiles| StepInfo {
        step: Step::Files("windows.temp".to_string()),
        rule_name: Some("Windows temp folder".to_string()),
        effect: Some("Old temporary files disappear.".to_string()),
        unverified: true,
        found: Some(found),
    };
    let plan = render_plan(
        "C:/Users/testuser",
        &[
            line(FoundFiles {
                files: 12,
                folders: 3,
                bytes: 3 * 1024 * 1024,
                no_undo: true,
                left_out: None,
            }),
            line(FoundFiles {
                files: 0,
                folders: 0,
                bytes: 0,
                no_undo: true,
                left_out: Some("its folder is not there.".to_string()),
            }),
        ],
        None,
    );
    assert!(
        plan.contains("Windows temp folder: Old temporary files disappear."),
        "{plan}"
    );
    assert!(plan.contains("Found: 12 files, 3 folders"), "{plan}");
    assert!(plan.contains("deleted for good"), "{plan}");
    assert!(
        plan.contains("Nothing to remove right now. its folder is not there."),
        "{plan}"
    );

    let mut done = RuleResult {
        deleted: 15,
        bytes_freed: 3 * 1024 * 1024,
        ..RuleResult::default()
    };
    done.skipped.insert("in_use".to_string(), 2);
    let mut report = RunReport {
        results: vec![(
            Step::Files("windows.temp".to_string()),
            StepResult::Files(done.clone()),
        )],
        stopped_early: false,
        journal: None,
    };
    let text = render_result(&report);
    assert!(text.contains("windows.temp: removed 15 items"), "{text}");
    assert!(text.contains("2 left alone"), "{text}");
    assert!(report_is_clean(&report), "skipped items are harmless");
    done.failed.insert("io".to_string(), 1);
    report.results[0].1 = StepResult::Files(done);
    assert!(!report_is_clean(&report));
}
