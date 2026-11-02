//! Tests for tool operations: exact command lines, and one scenario per refusal reason.

use lw_core::{Mode, RuleId, Tier};

use crate::claim::Patterns;
use crate::confine::Confinement;
use crate::guard::{GuardContext, Limits, Refusal, RuleMeta};
use crate::protected::{ExtraProtected, ProtectedList, SystemLayout};
use crate::tool::{
    AuthorizedTool, DriveLetter, DriverName, DriverTarget, QueryOp, RestorePointStatus, SystemTool,
    ToolOp, authorize_tool,
};

use std::collections::HashSet;

use crate::canonical::CanonicalPath;
use crate::path::LexicalPath;

fn p(text: &str) -> CanonicalPath {
    CanonicalPath::from_lexical(&LexicalPath::parse(text).unwrap()).unwrap()
}

fn drive(c: char) -> DriveLetter {
    DriveLetter::parse(c).unwrap()
}

fn driver(name: &str) -> DriverTarget {
    DriverTarget::new(
        DriverName::parse(name).unwrap(),
        "example.inf",
        "Acme",
        "{4d36e97d-e325-11ce-bfc1-08002be10318}",
        "1.0.0.0",
        Some((2020, 1, 2)),
    )
    .unwrap()
}

fn all_ops() -> Vec<ToolOp> {
    vec![
        ToolOp::CleanComponentStore,
        ToolOp::ResetBaseComponentStore,
        ToolOp::DeleteDriver(driver("oem12.inf")),
        ToolOp::DeleteOldestRestorePoint(drive('C')),
        ToolOp::HibernateReduced,
        ToolOp::HibernateOff,
        ToolOp::HibernateOn,
        ToolOp::DisableReservedStorage,
        ToolOp::EnableReservedStorage,
        ToolOp::ClearDeliveryOptimizationCache,
    ]
}

fn rule_for(op: &ToolOp) -> RuleMeta {
    RuleMeta {
        id: RuleId::new(op.rule_id()),
        tier: Tier::System,
        mode: Mode::Ask,
        max_mode: Mode::Ask,
        roots: Vec::new(),
        include: Patterns::none(),
        exclude: Patterns::none(),
        needs_admin: true,
        min_age_ticks: None,
        quarantine_optout: false,
        allow_link_target: false,
    }
}

fn ctx(confinement: Confinement, elevated: bool) -> GuardContext {
    let system = SystemLayout {
        system_root: p("C:\\Windows"),
        program_files: vec![p("C:\\Program Files")],
        program_data: p("C:\\ProgramData"),
        users_root: p("C:\\Users"),
    };
    GuardContext {
        protected: ProtectedList::new(&system, &ExtraProtected::default()).unwrap(),
        confinement,
        elevated,
        now: 0,
        limits: Limits::standard(),
        large_run_confirmed: HashSet::new(),
    }
}

fn open_ctx() -> GuardContext {
    ctx(Confinement::off_for_test(), true)
}

fn run(
    op: &ToolOp,
    rule: &RuleMeta,
    c: &GuardContext,
    rp: RestorePointStatus,
) -> Result<AuthorizedTool, Refusal> {
    authorize_tool(c, rule, op, rp)
}

// ---- exact command lines ----

fn args(op: &ToolOp) -> Vec<String> {
    op.command().args().to_vec()
}

#[test]
fn command_lines_are_exactly_these() {
    let s = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(
        args(&ToolOp::CleanComponentStore),
        s(&[
            "/Online",
            "/English",
            "/Cleanup-Image",
            "/StartComponentCleanup",
        ])
    );
    assert_eq!(
        args(&ToolOp::ResetBaseComponentStore),
        s(&[
            "/Online",
            "/English",
            "/Cleanup-Image",
            "/StartComponentCleanup",
            "/ResetBase",
        ])
    );
    assert_eq!(
        args(&ToolOp::DeleteDriver(driver("oem12.inf"))),
        s(&["/delete-driver", "oem12.inf"])
    );
    assert_eq!(
        args(&ToolOp::DeleteOldestRestorePoint(drive('C'))),
        s(&["delete", "shadows", "/for=C:", "/oldest", "/quiet"])
    );
    assert_eq!(
        args(&ToolOp::HibernateReduced),
        s(&["/hibernate", "/type", "reduced"])
    );
    assert_eq!(args(&ToolOp::HibernateOff), s(&["/hibernate", "off"]));
    assert_eq!(args(&ToolOp::HibernateOn), s(&["/hibernate", "on"]));
    assert_eq!(
        args(&ToolOp::DisableReservedStorage),
        s(&[
            "/Online",
            "/English",
            "/Set-ReservedStorageState",
            "/State:Disabled",
        ])
    );
    assert_eq!(
        args(&ToolOp::EnableReservedStorage),
        s(&[
            "/Online",
            "/English",
            "/Set-ReservedStorageState",
            "/State:Enabled",
        ])
    );
}

#[test]
fn queries_are_fixed_read_only_command_lines() {
    let s = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
    let cases = [
        (
            QueryOp::ComponentStore,
            SystemTool::Dism,
            s(&[
                "/Online",
                "/English",
                "/Cleanup-Image",
                "/AnalyzeComponentStore",
            ]),
        ),
        (
            QueryOp::DriverList,
            SystemTool::Pnputil,
            s(&["/enum-drivers"]),
        ),
        (
            QueryOp::ShadowStorage,
            SystemTool::Vssadmin,
            s(&["list", "shadowstorage"]),
        ),
        (
            QueryOp::ShadowCopies,
            SystemTool::Vssadmin,
            s(&["list", "shadows"]),
        ),
    ];
    for (query, tool, args) in cases {
        let command = query.command();
        assert_eq!(command.tool(), tool);
        assert_eq!(command.args(), args);
        // A question never contains a verb that changes anything.
        for arg in command.args() {
            let lower = arg.to_ascii_lowercase();
            for word in [
                "delete",
                "remove",
                "startcomponentcleanup",
                "resetbase",
                "set-",
                "resize",
                "/hibernate",
            ] {
                assert!(!lower.contains(word), "{query:?}: {arg}");
            }
        }
    }
}

#[test]
fn each_op_uses_its_own_tool() {
    assert_eq!(
        ToolOp::CleanComponentStore.command().tool(),
        SystemTool::Dism
    );
    assert_eq!(
        ToolOp::DisableReservedStorage.command().tool(),
        SystemTool::Dism
    );
    assert_eq!(
        ToolOp::DeleteDriver(driver("oem1.inf")).command().tool(),
        SystemTool::Pnputil
    );
    assert_eq!(
        ToolOp::DeleteOldestRestorePoint(drive('D'))
            .command()
            .tool(),
        SystemTool::Vssadmin
    );
    assert_eq!(ToolOp::HibernateOff.command().tool(), SystemTool::Powercfg);
}

#[test]
fn executable_names_are_fixed() {
    assert_eq!(SystemTool::Dism.exe_name(), "dism.exe");
    assert_eq!(SystemTool::Pnputil.exe_name(), "pnputil.exe");
    assert_eq!(SystemTool::Vssadmin.exe_name(), "vssadmin.exe");
    assert_eq!(SystemTool::Powercfg.exe_name(), "powercfg.exe");
}

#[test]
fn no_command_line_ever_forces_removes_everything_or_uninstalls() {
    for op in all_ops() {
        for arg in args(&op) {
            let lower = arg.to_ascii_lowercase();
            // The one documented exception: the cache cleanup's `-Force` only skips the cmdlet's
            // own confirmation question. It is pinned exactly in
            // `the_delivery_optimization_command_is_exactly_this_and_never_touches_pinned_files`.
            let is_cmdlet_switch = op == ToolOp::ClearDeliveryOptimizationCache && arg == "-Force";
            assert!(
                is_cmdlet_switch || !lower.contains("force"),
                "{op:?}: {arg}"
            );
            assert!(!lower.contains("uninstall"), "{op:?}: {arg}");
            assert_ne!(lower, "/all", "{op:?}");
            assert_ne!(lower, "/oldest-not", "{op:?}");
        }
    }
}

#[test]
fn only_the_resetbase_op_resets_the_base() {
    for op in all_ops() {
        let has = args(&op)
            .iter()
            .any(|a| a.eq_ignore_ascii_case("/ResetBase"));
        assert_eq!(has, op == ToolOp::ResetBaseComponentStore, "{op:?}");
    }
}

#[test]
fn no_argument_contains_a_shell_character_or_a_space() {
    for op in all_ops() {
        for arg in args(&op) {
            assert!(
                !arg.contains(['&', '|', '>', '<', '^', '%', '"', ' ', '\n', ';']),
                "{op:?}: {arg}"
            );
        }
    }
}

#[test]
fn the_delete_target_is_always_the_one_inside_the_op() {
    for c in ['C', 'D', 'Z'] {
        let a = args(&ToolOp::DeleteOldestRestorePoint(drive(c)));
        assert!(a.contains(&format!("/for={c}:")));
    }
}

// ---- validated values ----

#[test]
fn drive_letters_must_be_a_single_ascii_letter() {
    assert_eq!(DriveLetter::parse('c').unwrap().get(), 'C');
    for bad in ['1', ':', '\\', ' ', 'é', 'Ж', '\0'] {
        assert!(DriveLetter::parse(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn a_driver_target_must_be_described_completely() {
    let name = || DriverName::parse("oem3.inf").unwrap();
    let guid = "{4D36E97D-E325-11CE-BFC1-08002BE10318}";
    let ok = DriverTarget::new(name(), "a.inf", "Acme", guid, "1.0", None).unwrap();
    assert_eq!(ok.class_guid(), guid.to_ascii_lowercase());
    assert_eq!(
        (ok.original(), ok.provider(), ok.version()),
        ("a.inf", "Acme", "1.0")
    );
    assert_eq!(ok.date(), None);
    assert_eq!(ok.name().as_str(), "oem3.inf");
    for (original, provider, class, version) in [
        ("", "Acme", guid, "1.0"),
        ("a.inf", "", guid, "1.0"),
        ("a.inf", "Acme", "", "1.0"),
        ("a.inf", "Acme", guid, " "),
    ] {
        assert!(DriverTarget::new(name(), original, provider, class, version, None).is_none());
    }
}

#[test]
fn driver_names_must_look_like_published_names() {
    assert_eq!(DriverName::parse("OEM7.INF").unwrap().as_str(), "oem7.inf");
    for bad in [
        "",
        "oem.inf",
        "oem1",
        "oem1.inf ",
        " oem1.inf",
        "oem1.inf /force",
        "oem1.inf\n",
        "C:\\oem1.inf",
        "..\\oem1.inf",
        "oem1.sys",
        "oemx.inf",
        "nvhda.inf",
        "oem1.inf.inf",
        "oem1;calc.inf",
        "oem99999999999999999999.inf",
        "oem１.inf",
    ] {
        assert!(DriverName::parse(bad).is_none(), "{bad:?}");
    }
}

// ---- the door ----

#[test]
fn every_available_op_is_authorized_in_the_ordinary_case() {
    for op in all_ops().into_iter().filter(ToolOp::is_available) {
        let rule = rule_for(&op);
        let got = run(&op, &rule, &open_ctx(), RestorePointStatus::Created).unwrap();
        assert_eq!(got.op(), &op);
        assert_eq!(got.command(), op.command());
    }
}

#[test]
fn a_restore_point_needs_the_same_conditions_as_a_tool() {
    use crate::tool::authorize_restore_point;
    let confined = ctx(Confinement::for_build(true, false), true);
    assert_eq!(
        authorize_restore_point(&confined).unwrap_err(),
        Refusal::ToolsConfined
    );
    let no_admin = ctx(Confinement::off_for_test(), false);
    assert_eq!(
        authorize_restore_point(&no_admin).unwrap_err(),
        Refusal::NeedsAdmin
    );
    assert!(authorize_restore_point(&open_ctx()).is_ok());
    assert!(authorize_restore_point(&ctx(Confinement::sandbox_for_test(), true)).is_ok());
}

#[test]
fn turning_reserved_storage_off_is_not_available_until_the_owner_confirms_d21() {
    let op = ToolOp::DisableReservedStorage;
    assert!(!op.is_available());
    // Even with everything else in order, in the most permissive setting.
    let c = ctx(Confinement::sandbox_for_test(), true);
    assert_eq!(
        run(&op, &rule_for(&op), &c, RestorePointStatus::Created).unwrap_err(),
        Refusal::NotInThisBuild(crate::action::ActionKind::RunTool)
    );
    // Turning it back on is the safe direction and stays available.
    assert!(ToolOp::EnableReservedStorage.is_available());
}

#[test]
fn only_that_one_op_is_unavailable() {
    for op in all_ops() {
        assert_eq!(
            op.is_available(),
            op != ToolOp::DisableReservedStorage,
            "{op:?}"
        );
    }
}

#[test]
fn tools_never_run_in_a_confined_build() {
    let confined = ctx(Confinement::for_build(true, false), true);
    let test_root = ctx(
        Confinement::roots_for_test(vec![p("D:\\leanwin-it-1")]),
        true,
    );
    for c in [confined, test_root] {
        for op in all_ops() {
            assert_eq!(
                run(&op, &rule_for(&op), &c, RestorePointStatus::Created).unwrap_err(),
                Refusal::ToolsConfined,
                "{op:?}"
            );
        }
    }
}

#[test]
fn the_sandbox_may_run_tools() {
    let c = ctx(Confinement::sandbox_for_test(), true);
    let op = ToolOp::CleanComponentStore;
    assert!(run(&op, &rule_for(&op), &c, RestorePointStatus::Created).is_ok());
}

#[test]
fn a_rule_may_only_run_its_own_ops() {
    let op = ToolOp::CleanComponentStore;
    for other in all_ops() {
        if other.rule_id() == op.rule_id() {
            continue;
        }
        let rule = rule_for(&other);
        assert_eq!(
            run(&op, &rule, &open_ctx(), RestorePointStatus::Created).unwrap_err(),
            Refusal::ToolNotForThisRule,
            "{other:?} ran {op:?}"
        );
    }
}

#[test]
fn only_system_tier_rules_may_run_tools() {
    for tier in [Tier::Safe, Tier::Moderate, Tier::Review] {
        let op = ToolOp::CleanComponentStore;
        let mut rule = rule_for(&op);
        rule.tier = tier;
        assert_eq!(
            run(&op, &rule, &open_ctx(), RestorePointStatus::Created).unwrap_err(),
            Refusal::ToolNotForThisRule
        );
    }
}

#[test]
fn a_rule_that_is_off_runs_nothing() {
    let op = ToolOp::ResetBaseComponentStore;
    let mut rule = rule_for(&op);
    rule.mode = Mode::Off;
    assert_eq!(
        run(&op, &rule, &open_ctx(), RestorePointStatus::Created).unwrap_err(),
        Refusal::RuleOff
    );
}

#[test]
fn tools_never_run_on_their_own() {
    for op in all_ops() {
        let mut rule = rule_for(&op);
        rule.mode = Mode::Auto;
        rule.max_mode = Mode::Auto;
        assert_eq!(
            run(&op, &rule, &open_ctx(), RestorePointStatus::Created).unwrap_err(),
            Refusal::AutoNotAllowed,
            "{op:?}"
        );
    }
}

#[test]
fn tools_need_administrator_rights() {
    let c = ctx(Confinement::off_for_test(), false);
    for op in all_ops() {
        assert_eq!(
            run(&op, &rule_for(&op), &c, RestorePointStatus::Created).unwrap_err(),
            Refusal::NeedsAdmin,
            "{op:?}"
        );
    }
}

#[test]
fn a_restore_point_or_an_explicit_choice_is_required() {
    for op in all_ops() {
        if !op.needs_restore_point() {
            continue;
        }
        let rule = rule_for(&op);
        assert_eq!(
            run(&op, &rule, &open_ctx(), RestorePointStatus::NotDone).unwrap_err(),
            Refusal::NoRestorePoint,
            "{op:?}"
        );
        if !op.is_available() {
            continue;
        }
        for ok in [
            RestorePointStatus::Created,
            RestorePointStatus::RecentlyCreated,
            RestorePointStatus::UserChoseToGoWithoutOne,
        ] {
            assert!(run(&op, &rule, &open_ctx(), ok).is_ok(), "{op:?} {ok:?}");
        }
    }
}

#[test]
fn deleting_a_restore_point_never_counts_a_fresh_one_as_cover() {
    // Making a restore point just before deleting an old one would make the delete look safe
    // (two copies exist) when it is not, so this op does not ask for one at all.
    let op = ToolOp::DeleteOldestRestorePoint(drive('C'));
    assert!(!op.needs_restore_point());
    assert!(
        run(
            &op,
            &rule_for(&op),
            &open_ctx(),
            RestorePointStatus::NotDone
        )
        .is_ok()
    );
}

#[test]
fn every_other_op_needs_a_restore_point() {
    for op in all_ops() {
        if matches!(op, ToolOp::DeleteOldestRestorePoint(_)) {
            continue;
        }
        assert!(op.needs_restore_point(), "{op:?}");
    }
}

#[test]
fn refusals_are_checked_in_a_fixed_order() {
    // Confined beats everything, then the wrong rule, then off, auto, admin, restore point.
    let op = ToolOp::CleanComponentStore;
    let mut rule = rule_for(&op);
    rule.mode = Mode::Off;
    let confined = ctx(Confinement::for_build(true, false), false);
    assert_eq!(
        run(&op, &rule, &confined, RestorePointStatus::NotDone).unwrap_err(),
        Refusal::ToolsConfined
    );
    let unconfined_no_admin = ctx(Confinement::off_for_test(), false);
    assert_eq!(
        run(
            &op,
            &rule,
            &unconfined_no_admin,
            RestorePointStatus::NotDone
        )
        .unwrap_err(),
        Refusal::RuleOff
    );
    rule.mode = Mode::Ask;
    assert_eq!(
        run(
            &op,
            &rule,
            &unconfined_no_admin,
            RestorePointStatus::NotDone
        )
        .unwrap_err(),
        Refusal::NeedsAdmin
    );
}

#[test]
fn the_rule_ids_are_the_catalog_ones() {
    assert_eq!(
        ToolOp::CleanComponentStore.rule_id(),
        "system.component-store"
    );
    assert_eq!(
        ToolOp::ResetBaseComponentStore.rule_id(),
        "system.component-store-resetbase"
    );
    assert_eq!(
        ToolOp::DeleteDriver(driver("oem1.inf")).rule_id(),
        "system.driver-store"
    );
    assert_eq!(
        ToolOp::DeleteOldestRestorePoint(drive('C')).rule_id(),
        "system.restore-points"
    );
    for op in [
        ToolOp::HibernateReduced,
        ToolOp::HibernateOff,
        ToolOp::HibernateOn,
    ] {
        assert_eq!(op.rule_id(), "system.hibernation");
    }
    for op in [
        ToolOp::DisableReservedStorage,
        ToolOp::EnableReservedStorage,
    ] {
        assert_eq!(op.rule_id(), "system.reserved-storage");
    }
}

/// The codes this door can produce, for the Guard-wide "every refusal is provoked" test.
pub(crate) fn provoked_codes() -> Vec<&'static str> {
    let op = ToolOp::CleanComponentStore;
    let rule = rule_for(&op);
    let confined = ctx(Confinement::for_build(true, false), true);
    let other = rule_for(&ToolOp::HibernateOff);
    vec![
        run(&op, &rule, &confined, RestorePointStatus::Created)
            .unwrap_err()
            .code(),
        run(&op, &other, &open_ctx(), RestorePointStatus::Created)
            .unwrap_err()
            .code(),
        run(&op, &rule, &open_ctx(), RestorePointStatus::NotDone)
            .unwrap_err()
            .code(),
    ]
}

#[cfg(feature = "test-support")]
#[test]
fn the_test_support_approval_carries_its_op() {
    let approved = AuthorizedTool::for_test(ToolOp::HibernateOn);
    assert_eq!(approved.op(), &ToolOp::HibernateOn);
}

#[test]
fn the_new_refusals_have_codes_and_plain_messages() {
    for r in [
        Refusal::ToolsConfined,
        Refusal::ToolNotForThisRule,
        Refusal::NoRestorePoint,
    ] {
        assert!(Refusal::ALL_CODES.contains(&r.code()));
        assert!(r.to_string().len() > 10);
    }
}

#[test]
fn every_tool_operation_belongs_to_a_known_system_area() {
    use lw_core::SystemArea;
    for op in all_ops() {
        let area = SystemArea::parse(op.rule_id())
            .unwrap_or_else(|| panic!("{op:?} names an unknown area {}", op.rule_id()));
        // The only operations of a report-only area are the reserved storage ones (decision
        // D22: not available in this version).
        if area.report_only() {
            assert_eq!(area, SystemArea::ReservedStorage, "{op:?}");
        }
    }
}

#[test]
fn every_area_that_acts_has_a_tool_operation() {
    use lw_core::SystemArea;
    let areas: Vec<_> = all_ops()
        .iter()
        .filter_map(|op| SystemArea::parse(op.rule_id()))
        .collect();
    for area in SystemArea::ALL {
        if !area.report_only() {
            assert!(areas.contains(&area), "{area:?} has no operation");
        }
    }
}

#[test]
fn the_delivery_optimization_command_is_exactly_this_and_never_touches_pinned_files() {
    let op = ToolOp::ClearDeliveryOptimizationCache;
    assert_eq!(op.rule_id(), "windows.delivery-optimization");
    let command = op.command();
    assert_eq!(command.tool(), SystemTool::PowerShell);
    assert_eq!(
        command.args(),
        [
            "-NoProfile",
            "-NonInteractive",
            "-NoLogo",
            "-Command",
            "Delete-DeliveryOptimizationCache",
            "-Force",
        ]
    );
    for arg in command.args() {
        assert!(!arg.to_ascii_lowercase().contains("pinned"), "{arg}");
    }
    assert!(op.needs_restore_point(), "S12 is not relaxed for it");
    assert!(op.is_available());
}

#[test]
fn powershell_is_started_from_its_fixed_place_under_the_system_folder() {
    assert_eq!(SystemTool::PowerShell.exe_name(), "powershell.exe");
    assert_eq!(
        SystemTool::PowerShell.relative_path(),
        r"WindowsPowerShell\v1.0\powershell.exe"
    );
    for tool in [
        SystemTool::Dism,
        SystemTool::Pnputil,
        SystemTool::Vssadmin,
        SystemTool::Powercfg,
    ] {
        assert_eq!(tool.relative_path(), tool.exe_name());
    }
}
