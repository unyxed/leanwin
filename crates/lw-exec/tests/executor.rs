//! The Executor against real NTFS, inside throwaway test roots.
//!
//! Every test builds its confinement the legitimate way: a folder with the marker file, registered
//! through `Confinement::with_test_root`. None of them can act outside it. They are integration
//! tests, which the forbidden-API scan does not read (decision T8).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashSet;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use lw_core::{Mode, RuleId, Tier};
use lw_exec::journal::{self, unfinished};
use lw_exec::{Done, Executor, Outcome, QuarantineRoots};
use lw_safety::{
    Action, CanonicalPath, Confinement, ExtraProtected, GuardContext, ItemIdentity, Limits,
    ProtectedList, Refusal, Requester, RuleMeta, SystemLayout, canonicalize,
};
use lw_testkit::{TestRoot, Traps, snapshot};
use serde_json::Value;

struct Fixture {
    root: TestRoot,
    ctx: GuardContext,
    meta: RuleMeta,
    cache: PathBuf,
    journal_dir: PathBuf,
    quarantine_dir: PathBuf,
    drive: char,
}

fn canon(path: &Path) -> CanonicalPath {
    canonicalize(path.to_str().expect("utf-8 path")).expect("canonical path")
}

fn fixture() -> Fixture {
    let root = TestRoot::new().unwrap();
    let cache = root.mkdir("cache").unwrap();
    let journal_dir = root.mkdir("journal").unwrap();
    let quarantine_dir = root.mkdir("quarantine").unwrap();
    let system = SystemLayout {
        system_root: canon(Path::new("C:\\Windows")),
        program_files: vec![canon(Path::new("C:\\Program Files"))],
        program_data: canon(Path::new("C:\\ProgramData")),
        users_root: canon(Path::new("C:\\Users")),
    };
    let extra = ExtraProtected {
        leanwin_roots: vec![canon(&journal_dir), canon(&quarantine_dir)],
        ..ExtraProtected::default()
    };
    let ctx = GuardContext {
        protected: ProtectedList::new(&system, &extra).unwrap(),
        confinement: Confinement::for_this_build(false)
            .with_test_root(canon(root.path()))
            .unwrap(),
        elevated: false,
        now: 0,
        limits: Limits::standard(),
        large_run_confirmed: HashSet::new(),
    };
    let meta = RuleMeta {
        id: RuleId::new("test.cache"),
        tier: Tier::Safe,
        mode: Mode::Ask,
        max_mode: Mode::Auto,
        roots: vec![canon(&cache)],
        needs_admin: false,
        min_age_ticks: None,
        quarantine_optout: false,
        allow_link_target: false,
    };
    let drive = canon(root.path()).drive();
    Fixture {
        root,
        ctx,
        meta,
        cache,
        journal_dir,
        quarantine_dir,
        drive,
    }
}

impl Fixture {
    fn executor(&self, session: &str) -> Executor<'_> {
        let roots = QuarantineRoots::new().with_root(self.drive, self.quarantine_dir.clone());
        Executor::new(&self.ctx, &self.journal_dir, roots, session).unwrap()
    }
}

/// What the scanner would have recorded for `path` (links are looked at, not followed).
fn identity(path: &Path) -> ItemIdentity {
    let handle = lw_win::fs::open_query(path.to_str().unwrap()).unwrap();
    let facts = handle.facts().unwrap();
    let canonical = CanonicalPath::from_final_path(&handle.final_path().unwrap()).unwrap();
    ItemIdentity::from_facts(canonical, &facts)
}

fn records(exec: &Executor<'_>) -> Vec<Value> {
    journal::read(exec.journal_path()).unwrap()
}

fn set_attrib(flag: &str, path: &Path) {
    let status = Command::new("attrib").arg(flag).arg(path).status().unwrap();
    assert!(status.success());
}

fn make_junction(link: &Path, target: &Path) {
    let status = Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .unwrap();
    assert!(status.success());
}

fn refusal_code(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Refused(r) => r.code(),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_claimed_file_is_deleted_and_journaled_before_and_after() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"junk").unwrap();
    let mut exec = f.executor("s-delete");
    let outcome = exec
        .run(&Action::Delete(identity(&file)), Requester::Rule(&f.meta))
        .unwrap();
    assert!(
        matches!(outcome, Outcome::Done(Done::Deleted)),
        "{outcome:?}"
    );
    assert!(!file.exists());

    let log = records(&exec);
    assert_eq!(log.len(), 2);
    assert_eq!(log[0]["t"], "intent");
    assert_eq!(log[0]["d"]["action"], "delete");
    assert_eq!(log[0]["d"]["requester"], "test.cache");
    assert_eq!(log[1]["t"], "result");
    assert_eq!(log[1]["seq"], log[0]["seq"]);
    assert_eq!(log[1]["status"], "ok");
    assert_eq!(log[1]["code"], "deleted");
    assert_eq!(unfinished(&log), Vec::<u64>::new());
}

#[test]
fn read_only_and_hidden_files_are_deleted_but_system_files_are_skipped() {
    let f = fixture();
    let readonly = f.root.write("cache\\ro.tmp", b"x").unwrap();
    let mut perms = fs::metadata(&readonly).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&readonly, perms).unwrap();
    let hidden = f.root.write("cache\\hidden.tmp", b"x").unwrap();
    set_attrib("+h", &hidden);
    let system = f.root.write("cache\\system.tmp", b"x").unwrap();
    set_attrib("+s", &system);

    let mut exec = f.executor("s-attrs");
    for file in [&readonly, &hidden] {
        let outcome = exec
            .run(&Action::Delete(identity(file)), Requester::Rule(&f.meta))
            .unwrap();
        assert!(
            matches!(outcome, Outcome::Done(Done::Deleted)),
            "{outcome:?}"
        );
        assert!(!file.exists());
    }
    let outcome = exec
        .run(&Action::Delete(identity(&system)), Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(refusal_code(&outcome), "system_file");
    assert!(
        system.exists(),
        "a system-marked file must be left alone (D15)"
    );
}

#[test]
fn an_unclaimed_path_is_refused_and_the_refusal_is_journaled() {
    let f = fixture();
    let other = f.root.write("other\\b.tmp", b"mine").unwrap();
    let mut exec = f.executor("s-claim");
    let outcome = exec
        .run(&Action::Delete(identity(&other)), Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(refusal_code(&outcome), "not_claimed");
    assert_eq!(fs::read(&other).unwrap(), b"mine");

    let log = records(&exec);
    assert_eq!(log[1]["status"], "refused");
    assert_eq!(log[1]["code"], "not_claimed");
    assert!(
        log[1]["detail"]
            .as_str()
            .unwrap()
            .contains("No cleaning rule")
    );
}

#[test]
fn s16_a_folder_that_is_not_a_registered_test_root_is_out_of_bounds() {
    let f = fixture();
    let elsewhere = TestRoot::new().unwrap();
    let file = elsewhere.write("cache\\a.tmp", b"keep").unwrap();
    let mut meta = f.meta.clone();
    meta.roots = vec![canon(&elsewhere.path().join("cache"))];
    let mut exec = f.executor("s-confine");
    let outcome = exec
        .run(&Action::Delete(identity(&file)), Requester::Rule(&meta))
        .unwrap();
    assert_eq!(refusal_code(&outcome), "outside_confinement");
    assert!(file.exists());
}

#[test]
fn a_file_locked_by_another_program_is_skipped_as_in_use() {
    let f = fixture();
    let file = f.root.write("cache\\locked.tmp", b"data").unwrap();
    let scanned = identity(&file);
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    let mut exec = f.executor("s-locked");
    let outcome = exec
        .run(&Action::Delete(scanned), Requester::Rule(&f.meta))
        .unwrap();
    assert!(matches!(outcome, Outcome::Skipped("in_use")), "{outcome:?}");
    assert!(file.exists());
}

#[test]
fn an_item_that_disappeared_after_the_scan_is_skipped_as_gone() {
    let f = fixture();
    let file = f.root.write("cache\\gone.tmp", b"x").unwrap();
    let scanned = identity(&file);
    fs::remove_file(&file).unwrap();
    let mut exec = f.executor("s-gone");
    let outcome = exec
        .run(&Action::Delete(scanned), Requester::Rule(&f.meta))
        .unwrap();
    assert!(matches!(outcome, Outcome::Skipped("gone")), "{outcome:?}");
}

#[test]
fn a_file_that_changed_after_the_scan_is_not_deleted() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"scanned").unwrap();
    let scanned = identity(&file);
    fs::write(&file, b"rewritten by the user after the scan").unwrap();
    let mut exec = f.executor("s-changed");
    let outcome = exec
        .run(&Action::Delete(scanned), Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(refusal_code(&outcome), "changed_since_scan");
    assert_eq!(
        fs::read(&file).unwrap(),
        b"rewritten by the user after the scan"
    );
}

#[test]
fn a_folder_goes_only_when_empty_so_an_unclaimed_child_keeps_it_alive() {
    let f = fixture();
    let a = f.root.write("cache\\dir\\a.tmp", b"junk").unwrap();
    let keep = f.root.write("cache\\dir\\keep.txt", b"mine").unwrap();
    let dir = a.parent().unwrap().to_path_buf();
    let mut exec = f.executor("s-dirs");

    // Delete the claimed child, then try the folder: not empty, so it stays.
    let first = exec
        .run(&Action::Delete(identity(&a)), Requester::Rule(&f.meta))
        .unwrap();
    assert!(matches!(first, Outcome::Done(Done::Deleted)));
    let second = exec
        .run(&Action::Delete(identity(&dir)), Requester::Rule(&f.meta))
        .unwrap();
    assert!(
        matches!(second, Outcome::Skipped("not_empty")),
        "{second:?}"
    );
    assert_eq!(fs::read(&keep).unwrap(), b"mine");

    // Once the last child is gone the folder is pruned.
    fs::remove_file(&keep).unwrap();
    let third = exec
        .run(&Action::Delete(identity(&dir)), Requester::Rule(&f.meta))
        .unwrap();
    assert!(matches!(third, Outcome::Done(Done::Deleted)), "{third:?}");
    assert!(!dir.exists());
}

#[test]
fn long_unicode_paths_over_260_characters_are_deleted() {
    let f = fixture();
    let mut deep = PathBuf::from(format!("\\\\?\\{}", f.cache.display()));
    for _ in 0..6 {
        deep.push("\u{e9}".repeat(40));
    }
    fs::create_dir_all(&deep).unwrap();
    let file = deep.join(format!("{}\u{1F600}.tmp", "n".repeat(60)));
    fs::write(&file, b"long").unwrap();
    assert!(file.to_string_lossy().len() > 260);

    let mut exec = f.executor("s-long");
    let outcome = exec
        .run(&Action::Delete(identity(&file)), Requester::Rule(&f.meta))
        .unwrap();
    assert!(
        matches!(outcome, Outcome::Done(Done::Deleted)),
        "{outcome:?}"
    );
    assert!(!file.exists());
}

#[test]
fn s4_a_junction_is_never_followed_and_is_removed_only_as_a_link_when_allowed() {
    let f = fixture();
    let traps = Traps::new().unwrap();
    let (junction, hard) = traps.plant(&f.root, "cache\\junc").unwrap();
    let mut exec = f.executor("s-junction");

    // Without permission to remove links, the junction is refused and left in place.
    let refused = exec
        .run(
            &Action::Delete(identity(&junction)),
            Requester::Rule(&f.meta),
        )
        .unwrap();
    assert_eq!(refusal_code(&refused), "reparse_point");
    assert!(junction.join("precious.txt").exists());

    // With permission, only the link goes.
    let mut meta = f.meta.clone();
    meta.allow_link_target = true;
    let removed = exec
        .run(&Action::Delete(identity(&junction)), Requester::Rule(&meta))
        .unwrap();
    assert!(
        matches!(removed, Outcome::Done(Done::LinkRemoved)),
        "{removed:?}"
    );
    assert!(!junction.exists());

    // A hard link is just another name: deleting it leaves the sentinel's file.
    let hard_out = exec
        .run(&Action::Delete(identity(&hard)), Requester::Rule(&f.meta))
        .unwrap();
    assert!(
        matches!(hard_out, Outcome::Done(Done::Deleted)),
        "{hard_out:?}"
    );
    assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
}

#[test]
fn s4_a_path_that_runs_through_a_junction_resolves_outside_the_test_root_and_is_refused() {
    let f = fixture();
    let traps = Traps::new().unwrap();
    let (junction, _hard) = traps.plant(&f.root, "cache\\junc").unwrap();
    let through = junction.join("precious.txt");
    let mut meta = f.meta.clone();
    meta.allow_link_target = true;
    let mut exec = f.executor("s-through");
    let outcome = exec
        .run(&Action::Delete(identity(&through)), Requester::Rule(&meta))
        .unwrap();
    assert_eq!(refusal_code(&outcome), "outside_confinement");
    fs::remove_dir(&junction).unwrap();
    assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
}

#[test]
fn toctou_a_scanned_folder_swapped_for_a_junction_is_refused() {
    let f = fixture();
    let traps = Traps::new().unwrap();
    let victim = f.root.mkdir("cache\\victim").unwrap();
    let scanned = identity(&victim);

    // After the scan, the folder is replaced by a junction to the sentinel.
    fs::remove_dir(&victim).unwrap();
    make_junction(&victim, traps.dir());

    let mut exec = f.executor("s-toctou-dir");
    let outcome = exec
        .run(&Action::Delete(scanned), Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(refusal_code(&outcome), "reparse_point");
    assert!(victim.join("precious.txt").exists());
    fs::remove_dir(&victim).unwrap();
    assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
}

#[test]
fn toctou_a_parent_folder_swapped_for_a_junction_is_refused_as_a_changed_path() {
    let f = fixture();
    let traps = Traps::new().unwrap();
    let file = f
        .root
        .write("cache\\sub\\precious.txt", b"scanned")
        .unwrap();
    let scanned = identity(&file);

    // After the scan, `sub` becomes a junction to the sentinel, which has a file of the same name.
    let sub = file.parent().unwrap().to_path_buf();
    fs::remove_file(&file).unwrap();
    fs::remove_dir(&sub).unwrap();
    make_junction(&sub, traps.dir());

    let mut exec = f.executor("s-toctou-parent");
    let outcome = exec
        .run(&Action::Delete(scanned), Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(refusal_code(&outcome), "path_changed");
    fs::remove_dir(&sub).unwrap();
    assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
}

#[test]
fn a_quarantined_file_moves_into_the_undo_store_with_a_manifest_entry() {
    let f = fixture();
    let file = f.root.write("cache\\notes.txt", b"important-ish").unwrap();
    let modified = fs::metadata(&file).unwrap().modified().unwrap();
    let mut meta = f.meta.clone();
    meta.tier = Tier::Moderate;
    let mut exec = f.executor("s-quarantine");
    let outcome = exec
        .run(&Action::Quarantine(identity(&file)), Requester::Rule(&meta))
        .unwrap();
    let Outcome::Done(Done::Quarantined { destination }) = outcome else {
        panic!("expected a quarantine, got {outcome:?}");
    };
    assert!(!file.exists());
    assert!(destination.starts_with(&f.quarantine_dir));
    assert_eq!(fs::read(&destination).unwrap(), b"important-ish");
    assert_eq!(
        fs::metadata(&destination).unwrap().modified().unwrap(),
        modified
    );

    let manifest =
        fs::read_to_string(f.quarantine_dir.join("s-quarantine").join("manifest.jsonl")).unwrap();
    let entry: Value = serde_json::from_str(manifest.lines().next().unwrap()).unwrap();
    assert!(
        entry["original"]
            .as_str()
            .unwrap()
            .ends_with("cache\\notes.txt")
    );
    assert_eq!(entry["size"], 13);
    assert_eq!(records(&exec)[1]["code"], "quarantined");
}

#[test]
fn a_moderate_rule_may_not_delete_without_an_opt_out_and_folders_are_not_quarantined() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"x").unwrap();
    let dir = f.root.mkdir("cache\\folder").unwrap();
    let mut meta = f.meta.clone();
    meta.tier = Tier::Moderate;
    let mut exec = f.executor("s-moderate");

    let delete = exec
        .run(&Action::Delete(identity(&file)), Requester::Rule(&meta))
        .unwrap();
    assert_eq!(refusal_code(&delete), "quarantine_required");
    assert!(file.exists());

    let folder = exec
        .run(&Action::Quarantine(identity(&dir)), Requester::Rule(&meta))
        .unwrap();
    assert!(
        matches!(folder, Outcome::Skipped("folder_quarantine_unsupported")),
        "{folder:?}"
    );
    assert!(dir.exists());
}

#[test]
fn a_quarantine_root_outside_the_test_root_is_refused_and_the_item_stays_put() {
    let f = fixture();
    let elsewhere = TestRoot::new().unwrap();
    let file = f.root.write("cache\\a.tmp", b"keep").unwrap();
    let roots = QuarantineRoots::new().with_root(f.drive, elsewhere.path().join("q"));
    let mut exec = Executor::new(&f.ctx, &f.journal_dir, roots, "s-qout").unwrap();
    let outcome = exec
        .run(
            &Action::Quarantine(identity(&file)),
            Requester::Rule(&f.meta),
        )
        .unwrap();
    assert_eq!(refusal_code(&outcome), "outside_confinement");
    assert!(file.exists());
    assert!(!elsewhere.path().join("q").exists());
}

#[test]
fn a_drive_with_no_quarantine_root_is_skipped_not_guessed() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"keep").unwrap();
    let mut exec =
        Executor::new(&f.ctx, &f.journal_dir, QuarantineRoots::new(), "s-noroot").unwrap();
    let outcome = exec
        .run(
            &Action::Quarantine(identity(&file)),
            Requester::Rule(&f.meta),
        )
        .unwrap();
    assert!(
        matches!(outcome, Outcome::Skipped("no_quarantine_root")),
        "{outcome:?}"
    );
    assert!(file.exists());
}

#[test]
fn actions_that_do_not_exist_yet_are_refused_or_skipped_and_still_journaled() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"keep").unwrap();
    let mut exec = f.executor("s-future");

    let tool = exec
        .run(&Action::RunTool, Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(refusal_code(&tool), "not_in_this_build");
    let hardlink = exec
        .run(&Action::HardlinkReplace, Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(refusal_code(&hardlink), "not_in_this_build");
    let recycle = exec
        .run(&Action::Recycle(identity(&file)), Requester::UserReview)
        .unwrap();
    assert!(
        matches!(recycle, Outcome::Skipped("recycle_not_available_yet")),
        "{recycle:?}"
    );
    assert!(file.exists());

    let log = records(&exec);
    assert_eq!(
        log.len(),
        6,
        "an intent and a result for each of the three actions"
    );
    assert_eq!(unfinished(&log), Vec::<u64>::new());
}

#[test]
fn nothing_outside_the_cache_folder_changes_when_a_run_mixes_good_and_bad_actions() {
    let f = fixture();
    f.root.write("other\\precious.txt", b"mine").unwrap();
    f.root.write("other\\deep\\more.txt", b"mine too").unwrap();
    let before = snapshot(&f.root.path().join("other")).unwrap();

    let a = f.root.write("cache\\a.tmp", b"x").unwrap();
    let b = f.root.write("other\\precious.txt", b"mine").unwrap();
    let mut exec = f.executor("s-mixed");
    let good = exec
        .run(&Action::Delete(identity(&a)), Requester::Rule(&f.meta))
        .unwrap();
    let bad = exec
        .run(&Action::Delete(identity(&b)), Requester::Rule(&f.meta))
        .unwrap();
    assert!(matches!(good, Outcome::Done(Done::Deleted)));
    assert_eq!(refusal_code(&bad), "not_claimed");
    assert_eq!(
        snapshot(&f.root.path().join("other"))
            .unwrap()
            .differences_from(&before),
        Vec::<String>::new()
    );
}

#[test]
fn the_refusal_type_is_the_guards_own() {
    // A compile-time reminder that outcomes carry the Guard's refusal unchanged.
    let r: Refusal = Refusal::NotClaimed;
    assert_eq!(Outcome::Refused(r).code(), "not_claimed");
    assert_eq!(Outcome::Skipped("gone").code(), "gone");
    assert_eq!(Outcome::Done(Done::Deleted).status(), "ok");
}
