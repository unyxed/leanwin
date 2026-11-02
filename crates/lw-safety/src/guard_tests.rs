//! Tests for the Guard. One scenario per refusal reason, plus success paths and ordering.

use std::collections::{BTreeSet, HashSet};

use lw_core::{Mode, RuleId, Tier};
use lw_win::fs::FileFacts;

use crate::action::{Action, ItemIdentity};
use crate::canonical::CanonicalPath;
use crate::claim::Patterns;
use crate::confine::Confinement;
use crate::guard::{
    Authorized, GuardContext, Limits, Refusal, Requester, RuleMeta, TargetFacts, Usage, authorize,
    authorize_purge, authorize_quarantine_destination, authorize_restore,
};
use crate::path::LexicalPath;
use crate::protected::{ExtraProtected, ProtectedList, SystemLayout};

const ROOT: &str = "D:\\leanwin-it-1";
const ITEM: &str = "D:\\leanwin-it-1\\cache\\a.tmp";
const NOW: i64 = 10_000_000_000;

fn p(text: &str) -> CanonicalPath {
    CanonicalPath::from_lexical(&LexicalPath::parse(text).unwrap()).unwrap()
}

fn regular_file() -> FileFacts {
    FileFacts {
        attributes: 0x20,
        reparse_tag: 0,
        volume_serial: 7,
        file_id: 42,
        size: 100,
        allocated: 4096,
        links: 1,
        last_write: 1_000,
        is_dir: false,
        delete_pending: false,
    }
}

/// Everything `authorize` takes, with a valid default that succeeds.
struct Case {
    ctx: GuardContext,
    usage: Usage,
    meta: RuleMeta,
    action: Action,
    facts: TargetFacts,
    review: bool,
}

impl Case {
    fn new() -> Case {
        let system = SystemLayout {
            system_root: p("C:\\Windows"),
            program_files: vec![p("C:\\Program Files")],
            program_data: p("C:\\ProgramData"),
            users_root: p("C:\\Users"),
        };
        let ctx = GuardContext {
            protected: ProtectedList::new(&system, &ExtraProtected::default()).unwrap(),
            confinement: Confinement::roots_for_test(vec![p(ROOT)]),
            elevated: false,
            now: NOW,
            limits: Limits::standard(),
            large_run_confirmed: HashSet::new(),
        };
        let file = regular_file();
        let identity = ItemIdentity::from_facts(p(ITEM), &file);
        Case {
            ctx,
            usage: Usage::default(),
            meta: RuleMeta {
                id: RuleId::new("test.cache"),
                tier: Tier::Safe,
                mode: Mode::Ask,
                max_mode: Mode::Auto,
                roots: vec![p("D:\\leanwin-it-1\\cache")],
                include: Patterns::new(&["**/*"]).unwrap(),
                exclude: Patterns::none(),
                needs_admin: false,
                min_age_ticks: None,
                quarantine_optout: false,
                allow_link_target: false,
            },
            action: Action::Delete(identity),
            facts: TargetFacts {
                final_path: p(ITEM),
                file,
            },
            review: false,
        }
    }

    /// Points both the action and the open-handle facts at `path`.
    fn at(&mut self, path: &str) {
        let identity = ItemIdentity::from_facts(p(path), &self.facts.file);
        self.facts.final_path = p(path);
        self.action = match self.action {
            Action::Quarantine(_) => Action::Quarantine(identity),
            Action::Recycle(_) => Action::Recycle(identity),
            _ => Action::Delete(identity),
        };
    }

    fn make(&mut self, kind: fn(ItemIdentity) -> Action) {
        let id = ItemIdentity::from_facts(p(ITEM), &self.facts.file);
        self.action = kind(id);
    }

    fn run(&mut self) -> Result<Authorized, Refusal> {
        let who = if self.review {
            Requester::UserReview
        } else {
            Requester::Rule(&self.meta)
        };
        authorize(&self.ctx, &mut self.usage, &self.action, who, &self.facts)
    }
}

fn code(case: &mut Case) -> &'static str {
    match case.run() {
        Ok(_) => "ok",
        Err(r) => r.code(),
    }
}

type Scenario = (&'static str, fn(&mut Case), &'static str);

const SCENARIOS: &[Scenario] = &[
    ("a normal safe delete is authorized", |_| {}, "ok"),
    (
        "run-tool has no target",
        |c| c.action = Action::RunTool,
        "not_in_this_build",
    ),
    (
        "hardlink-replace has no target",
        |c| c.action = Action::HardlinkReplace,
        "not_in_this_build",
    ),
    (
        "outside the test roots",
        |c| c.ctx.confinement = Confinement::roots_for_test(vec![p("D:\\other-root")]),
        "outside_confinement",
    ),
    (
        "confined with no roots",
        |c| c.ctx.confinement = Confinement::roots_for_test(vec![]),
        "outside_confinement",
    ),
    (
        "the handle points somewhere else",
        |c| c.facts.final_path = p("D:\\leanwin-it-1\\cache\\b.tmp"),
        "path_changed",
    ),
    (
        "a protected system path",
        |c| {
            c.ctx.confinement = Confinement::off_for_test();
            c.at("C:\\Windows\\System32\\kernel32.dll");
        },
        "protected",
    ),
    (
        "a protected path even when the rule claims it",
        |c| {
            c.ctx.confinement = Confinement::off_for_test();
            c.meta.roots = vec![p("C:\\Windows")];
            c.at("C:\\Windows\\System32\\drivers\\x.sys");
        },
        "protected",
    ),
    (
        "a user document is protected from rules",
        |c| {
            c.ctx.confinement = Confinement::off_for_test();
            c.meta.roots = vec![p("C:\\Users")];
            c.at("C:\\Users\\testuser\\Documents\\a.docx");
        },
        "protected",
    ),
    (
        "a path no rule claims",
        |c| c.meta.roots = vec![p("D:\\leanwin-it-1\\other")],
        "not_claimed",
    ),
    (
        "a rule with no roots claims nothing",
        |c| c.meta.roots = vec![],
        "not_claimed",
    ),
    (
        "review features cannot delete directly",
        |c| c.review = true,
        "review_cannot_delete_directly",
    ),
    ("the rule is off", |c| c.meta.mode = Mode::Off, "rule_off"),
    (
        "auto on a moderate rule",
        |c| {
            c.meta.tier = Tier::Moderate;
            c.meta.mode = Mode::Auto;
            c.meta.quarantine_optout = true;
        },
        "auto_not_allowed",
    ),
    (
        "auto when the catalog caps the rule at ask",
        |c| {
            c.meta.mode = Mode::Auto;
            c.meta.max_mode = Mode::Ask;
        },
        "auto_not_allowed",
    ),
    (
        "auto on a review rule",
        |c| {
            c.meta.tier = Tier::Review;
            c.meta.mode = Mode::Auto;
        },
        "auto_not_allowed",
    ),
    (
        "system tier through files",
        |c| c.meta.tier = Tier::System,
        "system_tier_needs_tool",
    ),
    (
        "moderate delete without an opt-out",
        |c| c.meta.tier = Tier::Moderate,
        "quarantine_required",
    ),
    (
        "review tier delete",
        |c| c.meta.tier = Tier::Review,
        "quarantine_required",
    ),
    (
        "recycle for a safe rule",
        |c| c.make(Action::Recycle),
        "recycle_not_allowed",
    ),
    (
        "recycle for a moderate rule",
        |c| {
            c.meta.tier = Tier::Moderate;
            c.make(Action::Recycle);
        },
        "recycle_not_allowed",
    ),
    (
        "needs admin but is not elevated",
        |c| c.meta.needs_admin = true,
        "needs_admin",
    ),
    (
        "a delete is pending",
        |c| c.facts.file.delete_pending = true,
        "delete_pending",
    ),
    (
        "a link without permission",
        |c| c.facts.file.attributes |= 0x400,
        "reparse_point",
    ),
    (
        "a cloud placeholder (offline)",
        |c| c.facts.file.attributes |= 0x1000,
        "cloud_placeholder",
    ),
    (
        "a cloud placeholder (recall on open)",
        |c| c.facts.file.attributes |= 0x4_0000,
        "cloud_placeholder",
    ),
    (
        "a cloud placeholder (recall on data access)",
        |c| c.facts.file.attributes |= 0x40_0000,
        "cloud_placeholder",
    ),
    (
        "a cloud link is refused even if links are allowed",
        |c| {
            c.meta.allow_link_target = true;
            c.facts.file.attributes |= 0x400 | 0x40_0000;
        },
        "cloud_placeholder",
    ),
    (
        "a system file",
        |c| c.facts.file.attributes |= 0x4,
        "system_file",
    ),
    (
        "the file changed size",
        |c| c.facts.file.size = 999,
        "changed_since_scan",
    ),
    (
        "the file was rewritten",
        |c| c.facts.file.last_write = 5_000,
        "changed_since_scan",
    ),
    (
        "a different file with the same name",
        |c| c.facts.file.file_id = 4242,
        "changed_since_scan",
    ),
    (
        "too new for the rule",
        |c| {
            c.meta.min_age_ticks = Some(1_000_000);
            c.facts.file.last_write = NOW - 10;
            // keep the scan-time identity equal to the current facts
            let id = ItemIdentity::from_facts(p(ITEM), &c.facts.file);
            c.action = Action::Delete(id);
        },
        "too_new",
    ),
    (
        "too many items",
        |c| {
            c.ctx.limits = Limits::for_test(1, u64::MAX);
            c.usage = used(&c.meta.id, 1, 0);
        },
        "quota_items",
    ),
    (
        "too much data",
        |c| {
            c.ctx.limits = Limits::for_test(u64::MAX, 150);
            c.usage = used(&c.meta.id, 1, 100);
        },
        "quota_bytes",
    ),
];

fn used(rule: &RuleId, items: u64, bytes: u64) -> Usage {
    let mut u = Usage::default();
    u.set_for_test(rule.as_str(), items, bytes);
    u
}

#[test]
fn every_scenario_gives_the_expected_answer() {
    let mut failures = Vec::new();
    for (label, tweak, expected) in SCENARIOS {
        let mut case = Case::new();
        tweak(&mut case);
        let got = code(&mut case);
        if got != *expected {
            failures.push(format!("{label}: expected {expected}, got {got}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_refusal_reason_is_provoked_by_some_scenario() {
    let mut provoked: BTreeSet<&str> = SCENARIOS
        .iter()
        .map(|(_, _, expected)| *expected)
        .filter(|c| *c != "ok")
        .collect();
    // `cross_volume` can only come from the destination check, tested separately below.
    provoked.insert(destination_code(
        "E:\\leanwin-it-1\\q\\a.tmp",
        Action::Quarantine,
    ));
    // `not_in_quarantine` can only come from the restore and purge checks, tested below.
    provoked.insert(purge_code("D:\\leanwin-it-1\\cache\\a.tmp"));
    // The tool door has its own scenarios, in `tool_tests`.
    provoked.extend(crate::tool::tests::provoked_codes());
    let all: BTreeSet<&str> = Refusal::ALL_CODES.iter().copied().collect();
    assert_eq!(provoked, all);
    assert_eq!(
        Refusal::ALL_CODES.len(),
        all.len(),
        "duplicate code in ALL_CODES"
    );
}

#[test]
fn every_refusal_has_a_plain_message_and_a_listed_code() {
    let samples = [
        Refusal::NotInThisBuild(crate::action::ActionKind::RunTool),
        Refusal::ToolsConfined,
        Refusal::ToolNotForThisRule,
        Refusal::NoRestorePoint,
        Refusal::OutsideConfinement,
        Refusal::CrossVolume,
        Refusal::NotInQuarantine,
        Refusal::PathChanged,
        Refusal::NotClaimed,
        Refusal::ReviewCannotDeleteDirectly,
        Refusal::RuleOff,
        Refusal::AutoNotAllowed,
        Refusal::SystemTierNeedsTool,
        Refusal::QuarantineRequired,
        Refusal::RecycleNotAllowed,
        Refusal::NeedsAdmin,
        Refusal::DeletePending,
        Refusal::ReparsePoint,
        Refusal::CloudPlaceholder,
        Refusal::SystemFile,
        Refusal::ChangedSinceScan,
        Refusal::TooNew,
        Refusal::QuotaItems,
        Refusal::QuotaBytes,
    ];
    for r in samples {
        assert!(Refusal::ALL_CODES.contains(&r.code()), "{r:?}");
        assert!(r.to_string().ends_with('.'), "{r:?}");
    }
    let mut case = Case::new();
    case.ctx.confinement = Confinement::off_for_test();
    case.at("C:\\Windows\\System32\\x.dll");
    let hit = case.run().unwrap_err();
    assert!(matches!(hit, Refusal::Protected(_)));
    assert!(Refusal::ALL_CODES.contains(&hit.code()));
    assert!(hit.to_string().contains("protected"));
}

#[test]
fn a_safe_rule_can_delete_quarantine_and_in_auto_mode() {
    let mut case = Case::new();
    let ok = case.run().unwrap();
    assert_eq!(ok.kind(), crate::action::ActionKind::Delete);
    assert_eq!(ok.identity().path, p(ITEM));
    assert!(!ok.link_only());

    let mut case = Case::new();
    case.make(Action::Quarantine);
    assert!(case.run().is_ok());

    let mut case = Case::new();
    case.meta.mode = Mode::Auto;
    assert!(case.run().is_ok());
}

#[test]
fn a_moderate_rule_quarantines_and_may_delete_only_with_a_documented_opt_out() {
    let mut case = Case::new();
    case.meta.tier = Tier::Moderate;
    case.make(Action::Quarantine);
    assert!(case.run().is_ok());

    let mut case = Case::new();
    case.meta.tier = Tier::Moderate;
    case.meta.quarantine_optout = true;
    assert!(case.run().is_ok());
}

#[test]
fn a_review_rule_quarantines_or_recycles() {
    for make in [
        Action::Quarantine as fn(ItemIdentity) -> Action,
        Action::Recycle,
    ] {
        let mut case = Case::new();
        case.meta.tier = Tier::Review;
        case.make(make);
        assert!(case.run().is_ok());
    }
}

#[test]
fn user_approved_review_items_may_be_quarantined_or_recycled() {
    for make in [
        Action::Quarantine as fn(ItemIdentity) -> Action,
        Action::Recycle,
    ] {
        let mut case = Case::new();
        case.review = true;
        case.make(make);
        assert!(case.run().is_ok());
    }
}

#[test]
fn s13_user_review_can_reach_user_data_but_never_system_paths() {
    let mut case = Case::new();
    case.review = true;
    case.ctx.confinement = Confinement::off_for_test();
    case.make(Action::Recycle);
    case.at("C:\\Users\\testuser\\Documents\\old.docx");
    case.action = Action::Recycle(ItemIdentity::from_facts(
        p("C:\\Users\\testuser\\Documents\\old.docx"),
        &case.facts.file,
    ));
    assert!(case.run().is_ok());

    let mut case = Case::new();
    case.review = true;
    case.ctx.confinement = Confinement::off_for_test();
    case.action = Action::Recycle(ItemIdentity::from_facts(
        p("C:\\Windows\\System32\\x.dll"),
        &case.facts.file,
    ));
    case.facts.final_path = p("C:\\Windows\\System32\\x.dll");
    assert_eq!(code(&mut case), "protected");
}

#[test]
fn s4_a_rule_allowed_to_remove_links_gets_a_link_only_token() {
    let mut case = Case::new();
    case.meta.allow_link_target = true;
    case.facts.file.attributes |= 0x400;
    let ok = case.run().unwrap();
    assert!(ok.link_only());
}

#[test]
fn d15_read_only_and_hidden_files_are_not_a_reason_to_refuse() {
    let mut case = Case::new();
    case.facts.file.attributes |= 0x1 | 0x2;
    assert!(case.run().is_ok());
}

#[test]
fn admin_rules_pass_when_elevated() {
    let mut case = Case::new();
    case.meta.needs_admin = true;
    case.ctx.elevated = true;
    assert!(case.run().is_ok());
}

#[test]
fn the_minimum_age_is_inclusive() {
    let mut case = Case::new();
    case.meta.min_age_ticks = Some(NOW - 1_000);
    // last_write is 1_000, so the item is exactly old enough.
    assert!(case.run().is_ok());
}

#[test]
fn a_folder_that_changed_inside_is_still_the_same_folder() {
    let mut case = Case::new();
    case.facts.file.is_dir = true;
    case.facts.file.attributes = 0x10;
    let scanned = ItemIdentity::from_facts(p(ITEM), &case.facts.file);
    case.action = Action::Delete(scanned);
    case.facts.file.size = 12_345;
    case.facts.file.last_write = 777;
    assert!(case.run().is_ok());
}

#[test]
fn s1_a_claim_covers_everything_below_the_root_but_not_the_root_or_neighbors() {
    let mut case = Case::new();
    case.at("D:\\leanwin-it-1\\cache");
    assert_eq!(code(&mut case), "not_claimed");
    let mut case = Case::new();
    case.at("D:\\leanwin-it-1\\cache\\sub");
    assert!(case.run().is_ok());
    let mut case = Case::new();
    case.at("D:\\leanwin-it-1\\cache\\deep\\er\\file.bin");
    assert!(case.run().is_ok());
    let mut case = Case::new();
    case.at("D:\\leanwin-it-1\\cache2\\file.bin");
    assert_eq!(code(&mut case), "not_claimed");
}

#[test]
fn s1_include_and_exclude_patterns_limit_what_a_root_claims() {
    // ITEM is `...\cache\a.tmp`.
    let mut case = Case::new();
    case.meta.include = Patterns::new(&["*.db"]).unwrap();
    assert_eq!(code(&mut case), "not_claimed");

    let mut case = Case::new();
    case.meta.include = Patterns::new(&["*.tmp"]).unwrap();
    assert_eq!(code(&mut case), "ok");

    let mut case = Case::new();
    case.meta.exclude = Patterns::new(&["a.tmp"]).unwrap();
    assert_eq!(code(&mut case), "not_claimed");

    let mut case = Case::new();
    case.meta.include = Patterns::none();
    assert_eq!(code(&mut case), "not_claimed");
}

#[test]
fn s16_confinement_is_checked_before_the_protected_list() {
    // Outside the test roots AND protected: the confinement answer wins.
    let mut case = Case::new();
    case.at("C:\\Windows\\System32\\kernel32.dll");
    assert_eq!(code(&mut case), "outside_confinement");
}

#[test]
fn s2_the_protected_list_is_checked_before_the_claim() {
    let mut case = Case::new();
    case.ctx.confinement = Confinement::off_for_test();
    case.meta.roots = vec![];
    case.at("C:\\Windows\\System32\\kernel32.dll");
    assert_eq!(code(&mut case), "protected");
}

#[test]
fn quotas_count_successes_only_and_are_per_rule() {
    let mut case = Case::new();
    case.ctx.limits = Limits::for_test(2, u64::MAX);
    assert!(case.run().is_ok());
    assert!(case.run().is_ok());
    assert_eq!(code(&mut case), "quota_items");
    assert_eq!(case.usage.of("test.cache"), (2, 200));

    // A refused action is not counted.
    let mut case = Case::new();
    case.meta.mode = Mode::Off;
    assert_eq!(code(&mut case), "rule_off");
    assert_eq!(case.usage.of("test.cache"), (0, 0));

    // Another rule has its own allowance.
    let mut case = Case::new();
    case.ctx.limits = Limits::for_test(1, u64::MAX);
    assert!(case.run().is_ok());
    case.meta.id = RuleId::new("test.other");
    assert!(case.run().is_ok());
}

#[test]
fn a_confirmed_large_run_lifts_the_quota_for_that_rule_only() {
    let mut case = Case::new();
    case.ctx.limits = Limits::for_test(1, u64::MAX);
    case.ctx
        .large_run_confirmed
        .insert("test.cache".to_string());
    assert!(case.run().is_ok());
    assert!(case.run().is_ok());

    let mut case = Case::new();
    case.ctx.limits = Limits::for_test(1, u64::MAX);
    case.ctx
        .large_run_confirmed
        .insert("test.unrelated".to_string());
    assert!(case.run().is_ok());
    assert_eq!(code(&mut case), "quota_items");
}

#[test]
fn review_items_share_one_quota_key() {
    let mut case = Case::new();
    case.review = true;
    case.make(Action::Recycle);
    case.ctx.limits = Limits::for_test(1, u64::MAX);
    assert!(case.run().is_ok());
    assert_eq!(code(&mut case), "quota_items");
    assert_eq!(case.usage.of("<review>"), (1, 100));
}

/// Authorizes a quarantine/delete of the standard item, then checks `dest` as its destination.
/// Confinement allows a root on D: and one on E:, so only the drive check can say no to E:.
fn destination_code(dest: &str, make: fn(ItemIdentity) -> Action) -> &'static str {
    let mut case = Case::new();
    case.ctx.confinement = Confinement::roots_for_test(vec![p(ROOT), p("E:\\leanwin-it-1")]);
    case.make(make);
    let approved = case.run().unwrap();
    match authorize_quarantine_destination(&case.ctx, &approved, &p(dest)) {
        Ok(()) => "ok",
        Err(refusal) => refusal.code(),
    }
}

#[test]
fn a_quarantine_destination_must_be_confined_on_the_same_drive_and_for_a_quarantine() {
    assert_eq!(
        destination_code("D:\\leanwin-it-1\\q\\s1\\1\\a.tmp", Action::Quarantine),
        "ok"
    );
    assert_eq!(
        destination_code("E:\\leanwin-it-1\\q\\s1\\1\\a.tmp", Action::Quarantine),
        "cross_volume"
    );
    assert_eq!(
        destination_code("D:\\elsewhere\\a.tmp", Action::Quarantine),
        "outside_confinement"
    );
    // The Guard approved a delete, not a quarantine, so a destination makes no sense.
    assert_eq!(
        destination_code("D:\\leanwin-it-1\\q\\a.tmp", Action::Delete),
        "not_in_this_build"
    );
}

const STORE: &str = "D:\\leanwin-it-1\\quarantine";
const STORED: &str = "D:\\leanwin-it-1\\quarantine\\s1\\1\\a.tmp";

/// A Guard context whose confinement allows D: and E: test roots and whose protected list also
/// has a user exclusion at `D:\leanwin-it-1\keep`.
fn restore_ctx() -> GuardContext {
    let mut ctx = Case::new().ctx;
    ctx.confinement = Confinement::roots_for_test(vec![p(ROOT), p("E:\\leanwin-it-1")]);
    let system = SystemLayout {
        system_root: p("C:\\Windows"),
        program_files: vec![p("C:\\Program Files")],
        program_data: p("C:\\ProgramData"),
        users_root: p("C:\\Users"),
    };
    let extra = ExtraProtected {
        exclusions: vec![p("D:\\leanwin-it-1\\keep")],
        ..ExtraProtected::default()
    };
    ctx.protected = ProtectedList::new(&system, &extra).unwrap();
    ctx
}

fn restore_code(stored: &str, destination: &str) -> &'static str {
    let ctx = restore_ctx();
    let meta = Case::new().meta;
    match authorize_restore(
        &ctx,
        &p(STORE),
        &p(stored),
        &p(destination),
        Requester::Rule(&meta),
    ) {
        Ok(()) => "ok",
        Err(refusal) => refusal.code(),
    }
}

fn purge_code(stored: &str) -> &'static str {
    match authorize_purge(&restore_ctx(), &p(STORE), &p(stored)) {
        Ok(()) => "ok",
        Err(refusal) => refusal.code(),
    }
}

#[test]
fn a_restore_needs_a_stored_item_a_confined_unprotected_destination_on_the_same_drive() {
    let home = "D:\\leanwin-it-1\\cache\\a.tmp";
    assert_eq!(restore_code(STORED, home), "ok");
    assert_eq!(
        restore_code(STORED, "D:\\elsewhere\\a.tmp"),
        "outside_confinement"
    );
    assert_eq!(
        restore_code("D:\\elsewhere\\s1\\1\\a.tmp", home),
        "outside_confinement"
    );
    // The source must be strictly inside the undo store, not the store itself or a neighbor.
    assert_eq!(restore_code(STORE, home), "not_in_quarantine");
    assert_eq!(
        restore_code("D:\\leanwin-it-1\\cache\\b.tmp", home),
        "not_in_quarantine"
    );
    assert_eq!(
        restore_code("D:\\leanwin-it-1\\quarantine2\\s1\\a.tmp", home),
        "not_in_quarantine"
    );
    assert_eq!(
        restore_code(STORED, "E:\\leanwin-it-1\\a.tmp"),
        "cross_volume"
    );
}

#[test]
fn s2_a_restore_cannot_put_an_item_back_into_a_place_that_is_protected_now() {
    assert_eq!(
        restore_code(STORED, "D:\\leanwin-it-1\\keep\\a.tmp"),
        "protected"
    );
    // The same destination is reachable by neither requester kind.
    let ctx = restore_ctx();
    let got = authorize_restore(
        &ctx,
        &p(STORE),
        &p(STORED),
        &p("D:\\leanwin-it-1\\keep\\a.tmp"),
        Requester::UserReview,
    );
    assert!(matches!(got, Err(Refusal::Protected(_))));
}

#[test]
fn a_purge_may_only_remove_things_strictly_inside_the_undo_store() {
    assert_eq!(purge_code(STORED), "ok");
    assert_eq!(purge_code(STORE), "not_in_quarantine");
    assert_eq!(
        purge_code("D:\\leanwin-it-1\\cache\\a.tmp"),
        "not_in_quarantine"
    );
    assert_eq!(
        purge_code("D:\\leanwin-it-1\\quarantine-evil\\a.tmp"),
        "not_in_quarantine"
    );
    assert_eq!(
        purge_code("D:\\elsewhere\\quarantine\\a.tmp"),
        "outside_confinement"
    );
}

#[test]
fn the_standard_limits_match_the_spec() {
    let l = Limits::standard();
    assert_eq!(l.max_items(), 100_000);
    assert_eq!(l.max_bytes(), 200 * 1024 * 1024 * 1024);
}

#[test]
fn exceeded_by_says_when_a_rule_is_big_enough_to_need_confirmation() {
    let limits = Limits::for_test(10, 1000);
    assert!(!limits.exceeded_by(10, 1000));
    assert!(limits.exceeded_by(11, 0));
    assert!(limits.exceeded_by(0, 1001));
    let standard = Limits::standard();
    assert!(!standard.exceeded_by(100_000, 0));
    assert!(standard.exceeded_by(100_001, 0));
    assert!(standard.exceeded_by(0, 200 * 1024 * 1024 * 1024 + 1));
}
