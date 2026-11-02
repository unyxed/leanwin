//! Turning the engine's system report into what the System screen shows.
//!
//! Why it exists: the screen is tested with made-up values (`model.rs`), and the real report
//! carries more than a screen needs. This is the only place that words the report in plain
//! language and pairs each action with its rule (what it is, what happens, whether the user
//! switched it on) and its exact command line. It reads the report and the settings; it changes
//! nothing.

use lw_core::Mode;
use lw_engine::system::{DriverSummary, RestoreSummary, Section, StoreReport, SystemReport};
use lw_engine::system_run::{
    delivery_optimization_command_line, driver_command_line, hibernation_command_line,
    restore_point_command_line, store_command_line,
};
use lw_engine::{Catalog, Settings};

use crate::fmt::bytes;
use crate::model::{ActionState, SystemAction, SystemActionInfo, SystemRow, SystemView};

/// The rule that owns each action.
fn rule_id(action: &SystemAction) -> &str {
    match action {
        SystemAction::StoreClean => "system.component-store",
        SystemAction::StoreResetBase => "system.component-store-resetbase",
        SystemAction::OlderDrivers => "system.driver-store",
        SystemAction::OldRestorePoints => "system.restore-points",
        SystemAction::HibernationReduced | SystemAction::HibernationOff => "system.hibernation",
        SystemAction::DeliveryOptimization => "windows.delivery-optimization",
        SystemAction::AdminFiles(id) => id,
    }
}

/// The action's rule text and state from the catalog and the user's settings.
fn action_info(
    action: SystemAction,
    commands: Vec<String>,
    catalog: &Catalog,
    settings: &Settings,
) -> Option<SystemActionInfo> {
    let rule = catalog
        .rules()
        .iter()
        .find(|r| r.id.as_str() == rule_id(&action))?;
    let on = settings.effective(rule).mode != Mode::Off;
    Some(SystemActionInfo {
        action,
        what: rule.explain.what.clone(),
        effect: rule.explain.effect.clone(),
        returns: rule.explain.returns.clone(),
        commands,
        state: if on {
            ActionState::Ready
        } else {
            ActionState::SwitchedOff
        },
        unverified: !rule.verified,
    })
}

fn why<T>(section: &Section<T>) -> String {
    match section {
        Section::NeedsAdmin => "Windows lets only administrators read this. The administrator window shows the figures before it asks you.".to_string(),
        Section::Unreadable(reason) => format!("LeanWin could not read it: {reason}"),
        Section::Ready(_) => String::new(),
    }
}

fn store_lines(section: &Section<StoreReport>) -> (String, Vec<String>) {
    match section {
        Section::Ready(s) => {
            let n = s.reclaimable_packages;
            (
                format!("Real size {}", bytes(s.actual)),
                vec![
                    format!(
                        "Explorer shows {}, but the real size is {}.",
                        bytes(s.explorer_reported),
                        bytes(s.actual)
                    ),
                    format!(
                        "Shared with Windows {}, backups and disabled features {}, cache {}.",
                        bytes(s.shared),
                        bytes(s.backups),
                        bytes(s.cache)
                    ),
                    format!(
                        "{n} {} be cleaned up. Windows {} a cleanup.",
                        if n == 1 {
                            "package could"
                        } else {
                            "packages could"
                        },
                        if s.cleanup_recommended {
                            "recommends"
                        } else {
                            "does not recommend"
                        }
                    ),
                ],
            )
        }
        other => ("Needs administrator rights".to_string(), vec![why(other)]),
    }
}

fn driver_lines(section: &Section<DriverSummary>) -> (String, Vec<String>) {
    match section {
        Section::Ready(d) => {
            let mut lines = vec![format!(
                "{} driver packages are installed; {} of them are older copies of a newer driver.",
                d.total,
                d.older.len()
            )];
            for p in d.older.iter().take(8) {
                lines.push(format!("  {}  {}  {}", p.published, p.provider, p.version));
            }
            if d.older.len() > 8 {
                lines.push(format!("  ...and {} more.", d.older.len() - 8));
            }
            (
                format!("{} older copies of {}", d.older.len(), d.total),
                lines,
            )
        }
        other => ("Could not be read".to_string(), vec![why(other)]),
    }
}

fn restore_lines(section: &Section<RestoreSummary>) -> (String, Vec<String>) {
    match section {
        Section::Ready(r) if r.storage.is_empty() => (
            "No restore points".to_string(),
            vec!["No restore points were found.".to_string()],
        ),
        Section::Ready(r) => {
            let mut lines: Vec<String> = r
                .storage
                .iter()
                .map(|s| {
                    format!(
                        "Drive {}: {} used, {} restore point(s).",
                        s.drive,
                        bytes(s.used),
                        r.copies.restore_points(s.drive)
                    )
                })
                .collect();
            lines.push(if r.deletable_drives.is_empty() {
                "The newest restore point is always kept, so nothing is offered.".to_string()
            } else {
                "The newest restore point is always kept; the oldest on a drive with two or more can go.".to_string()
            });
            let used: u64 = r.storage.iter().map(|s| s.used).sum();
            (format!("{} used", bytes(used)), lines)
        }
        other => (
            "Needs administrator rights".to_string(),
            vec![
                why(other),
                "Deleting the oldest restore point is checked again by the administrator window and only goes ahead when two or more exist.".to_string(),
            ],
        ),
    }
}

fn sized(section: &Section<Option<u64>>, none: &str) -> (String, Vec<String>) {
    match section {
        Section::Ready(Some(n)) => (bytes(*n), vec![format!("It uses {}.", bytes(*n))]),
        Section::Ready(None) => (none.to_string(), vec![none.to_string()]),
        other => ("Could not be read".to_string(), vec![why(other)]),
    }
}

/// The System screen for `report`, with each action's state taken from the user's settings.
#[must_use]
pub fn build_view(
    report: &SystemReport,
    catalog: &Catalog,
    settings: &Settings,
    admin: bool,
) -> SystemView {
    let mut rows = Vec::new();

    let (summary, lines) = store_lines(&report.store);
    for (action, reset_base, title) in [
        (
            SystemAction::StoreClean,
            false,
            "Windows component store: clean up",
        ),
        (
            SystemAction::StoreResetBase,
            true,
            "Windows component store: clean up and make updates permanent",
        ),
    ] {
        rows.push(SystemRow {
            title: title.to_string(),
            summary: summary.clone(),
            lines: lines.clone(),
            action: action_info(
                action,
                vec![store_command_line(reset_base)],
                catalog,
                settings,
            ),
        });
    }

    let (summary, lines) = driver_lines(&report.drivers);
    let first_command = match &report.drivers {
        Section::Ready(d) => d.older.iter().find_map(driver_command_line),
        _ => None,
    };
    let driver_commands = first_command.map_or_else(
        || vec!["No older copy was found, so there is nothing to run.".to_string()],
        |command| {
            vec![
                command,
                "...once for each older copy, never with the force option.".to_string(),
            ]
        },
    );
    rows.push(SystemRow {
        title: "Old driver packages".to_string(),
        summary,
        lines,
        action: action_info(
            SystemAction::OlderDrivers,
            driver_commands,
            catalog,
            settings,
        ),
    });

    let (summary, lines) = restore_lines(&report.restore);
    let restore_command =
        restore_point_command_line(report.system_drive).map_or_else(Vec::new, |c| vec![c]);
    rows.push(SystemRow {
        title: "Old restore points".to_string(),
        summary,
        lines,
        action: action_info(
            SystemAction::OldRestorePoints,
            restore_command,
            catalog,
            settings,
        ),
    });

    let (summary, lines) = sized(&report.hibernation, "There is no hibernation file");
    for (action, off, title) in [
        (
            SystemAction::HibernationReduced,
            false,
            "Hibernation file: make it smaller (keeps Fast Startup)",
        ),
        (
            SystemAction::HibernationOff,
            true,
            "Hibernation file: switch hibernation off",
        ),
    ] {
        rows.push(SystemRow {
            title: title.to_string(),
            summary: summary.clone(),
            lines: lines.clone(),
            action: action_info(
                action,
                vec![hibernation_command_line(off)],
                catalog,
                settings,
            ),
        });
    }

    rows.push(SystemRow {
        title: "Delivery Optimization cache".to_string(),
        summary: "Measured by the administrator window".to_string(),
        lines: vec![
            "Windows keeps pieces of updates and apps here to share with other PCs and download faster.".to_string(),
            "Only administrators can look inside it, so LeanWin cannot show its size here.".to_string(),
            "Pinned files are kept.".to_string(),
        ],
        action: action_info(
            SystemAction::DeliveryOptimization,
            vec![delivery_optimization_command_line()],
            catalog,
            settings,
        ),
    });

    // The administrator file rules. A normal copy cannot read these folders, so the figures come
    // from the administrator window, which scans them and shows what it found before it asks.
    for rule in catalog.rules() {
        if !(matches!(rule.kind, lw_engine::Kind::Paths) && rule.admin) {
            continue;
        }
        let commands: Vec<String> = rule
            .roots
            .iter()
            .map(|root| {
                format!(
                    "Deletes files in {root} (matching {})",
                    rule.include.join(", ")
                )
            })
            .collect();
        let mut lines = vec![
            rule.explain.what.clone(),
            "The administrator window measures this before it asks you.".to_string(),
        ];
        if rule.min_age_hours > 0 {
            lines.push(format!(
                "Only files older than {} hours are touched.",
                rule.min_age_hours
            ));
        }
        if lw_engine::system_state::has_precondition(rule.id.as_str()) {
            lines.push(
                "It only runs while Windows is not waiting for a restart and is not installing updates; if Windows will not say, it is left alone."
                    .to_string(),
            );
        }
        lines.push(
            "These files are deleted for good. LeanWin keeps no undo copy of them.".to_string(),
        );
        rows.push(SystemRow {
            title: rule.name.clone(),
            summary: "Measured by the administrator window".to_string(),
            lines,
            action: action_info(
                SystemAction::AdminFiles(rule.id.to_string()),
                commands,
                catalog,
                settings,
            ),
        });
    }

    rows.push(match &report.pagefile {
        Section::Ready(p) => SystemRow {
            title: "Paging files (extra memory on disk)".to_string(),
            summary: bytes(p.pagefile.unwrap_or(0) + p.swapfile.unwrap_or(0)),
            lines: vec![
                format!(
                    "pagefile.sys: {}",
                    p.pagefile.map_or("none".to_string(), bytes)
                ),
                format!(
                    "swapfile.sys: {}",
                    p.swapfile.map_or("none".to_string(), bytes)
                ),
                "Windows needs these to run programs; LeanWin only shows them.".to_string(),
            ],
            action: None,
        },
        other => SystemRow {
            title: "Paging files (extra memory on disk)".to_string(),
            summary: "Could not be read".to_string(),
            lines: vec![why(other)],
            action: None,
        },
    });

    rows.push(match &report.upgrade_leftovers {
        Section::Ready(left) if left.is_empty() => SystemRow {
            title: "Leftovers of a previous Windows".to_string(),
            summary: "None found".to_string(),
            lines: vec!["None found.".to_string()],
            action: None,
        },
        Section::Ready(left) => SystemRow {
            title: "Leftovers of a previous Windows".to_string(),
            summary: left
                .iter()
                .map(|(n, size)| format!("{n} {}", bytes(*size)))
                .collect::<Vec<_>>()
                .join(", "),
            lines: vec![
                "Removing these would end your ability to go back to the previous Windows. LeanWin only shows them.".to_string(),
            ],
            action: None,
        },
        other => SystemRow {
            title: "Leftovers of a previous Windows".to_string(),
            summary: "Could not be read".to_string(),
            lines: vec![why(other)],
            action: None,
        },
    });

    let (summary, mut lines) = sized(&report.package_cache, "There is none");
    lines.push(
        "Programs use it to repair or uninstall themselves, so LeanWin only shows it.".to_string(),
    );
    rows.push(SystemRow {
        title: "Installer package cache".to_string(),
        summary,
        lines,
        action: None,
    });

    SystemView { rows, admin }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog {
        lw_engine::embedded_catalog().unwrap()
    }

    fn report() -> SystemReport {
        SystemReport {
            store: Section::NeedsAdmin,
            drivers: Section::Unreadable("it broke".to_string()),
            restore: Section::NeedsAdmin,
            hibernation: Section::Ready(Some(6_000_000_000)),
            pagefile: Section::Ready(lw_engine::system::PagefileInfo {
                pagefile: Some(2_000_000_000),
                swapfile: None,
            }),
            upgrade_leftovers: Section::Ready(vec![("Windows.old".to_string(), 12_000_000_000)]),
            package_cache: Section::Ready(None),
            system_drive: 'C',
        }
    }

    #[test]
    fn there_is_one_row_per_area_and_only_the_cleanups_have_actions() {
        let view = build_view(&report(), &catalog(), &Settings::defaults(), false);
        let titles: Vec<&str> = view.rows.iter().map(|r| r.title.as_str()).collect();
        let file_rules = catalog()
            .rules()
            .iter()
            .filter(|r| matches!(r.kind, lw_engine::Kind::Paths) && r.admin)
            .count();
        assert!(file_rules >= 5, "the administrator file rules are shown");
        assert_eq!(view.rows.len(), 10 + file_rules, "{titles:?}");
        let with_action: Vec<bool> = view.rows.iter().map(|r| r.action.is_some()).collect();
        let mut expected = vec![true; 7 + file_rules];
        expected.extend([false, false, false]);
        assert_eq!(with_action, expected);
    }

    #[test]
    fn every_cleanup_is_switched_off_until_the_user_switches_it_on() {
        let view = build_view(&report(), &catalog(), &Settings::defaults(), false);
        for row in &view.rows {
            if let Some(a) = &row.action {
                assert_eq!(a.state, ActionState::SwitchedOff, "{}", row.title);
                assert!(a.unverified, "{}", row.title);
            }
        }
        let catalog = catalog();
        let rule = catalog
            .rules()
            .iter()
            .find(|r| r.id.as_str() == "system.hibernation")
            .unwrap();
        let on = Settings::defaults()
            .with_unverified_optin(rule, true)
            .unwrap();
        let view = build_view(&report(), &catalog, &on, false);
        let states: Vec<ActionState> = view
            .rows
            .iter()
            .filter_map(|r| r.action.as_ref().map(|a| a.state))
            .collect();
        // Both hibernation rows (the fifth and sixth cleanups) are ready; the others are not.
        assert_eq!(states[4], ActionState::Ready);
        assert_eq!(states[5], ActionState::Ready);
        assert_eq!(states[0], ActionState::SwitchedOff);
    }

    #[test]
    fn a_report_that_needs_administrator_rights_still_offers_the_fixed_cleanups_and_says_why() {
        let view = build_view(&report(), &catalog(), &Settings::defaults(), false);
        let store = &view.rows[0];
        assert_eq!(store.summary, "Needs administrator rights");
        assert!(store.lines[0].contains("administrator window shows the figures"));
        let commands = &store.action.as_ref().unwrap().commands;
        assert!(
            commands[0].contains("/StartComponentCleanup"),
            "{commands:?}"
        );
        assert!(!commands[0].contains("/ResetBase"));
        let reset = view.rows[1].action.as_ref().unwrap();
        assert!(reset.commands[0].contains("/ResetBase"));
        // A section that could not be read says so; it is never shown as zero.
        assert!(view.rows[2].lines[0].contains("could not read"));
    }

    #[test]
    fn the_commands_never_contain_a_forced_or_all_option() {
        let view = build_view(&report(), &catalog(), &Settings::defaults(), true);
        for row in &view.rows {
            for c in row.action.iter().flat_map(|a| &a.commands) {
                let lower = c.to_lowercase();
                assert!(!lower.contains("/force") && !lower.contains("/all"), "{c}");
                assert!(!lower.contains("/uninstall"), "{c}");
            }
        }
    }

    #[test]
    fn an_administrator_file_row_says_there_is_no_undo_and_is_off_until_switched_on() {
        let view = build_view(&report(), &catalog(), &Settings::defaults(), false);
        let row = view
            .rows
            .iter()
            .find(|r| r.title == "Windows temp folder")
            .expect("the Windows temp rule has a row");
        let action = row.action.as_ref().unwrap();
        assert_eq!(
            action.action,
            SystemAction::AdminFiles("windows.temp".to_string())
        );
        assert_eq!(action.state, ActionState::SwitchedOff);
        let detail = crate::strings::system_detail(row).join(
            "
",
        );
        assert!(detail.contains("no undo copy"), "{detail}");
        assert!(
            !detail.contains("A restore point is made first"),
            "{detail}"
        );
        assert!(row.summary.contains("administrator window"));
        let update = view
            .rows
            .iter()
            .find(|r| r.title == "Downloaded Windows update files")
            .expect("the update download rule has a row");
        assert!(
            update
                .lines
                .iter()
                .any(|l| l.contains("waiting for a restart")),
            "{:?}",
            update.lines
        );
        let ask = crate::strings::opt_in_body("Windows temp folder", true).join(" ");
        assert!(
            ask.contains("for good") && ask.contains("no undo copy"),
            "{ask}"
        );
        let ask = crate::strings::opt_in_body("Old driver packages", false).join(" ");
        assert!(ask.contains("restore point"), "{ask}");
    }
}
