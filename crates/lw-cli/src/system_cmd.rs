//! `leanwin system`: a read-only report on Windows-managed storage, in plain words or JSON.
//!
//! Why it exists: it is the command-line twin of the System screen. It asks Windows' own tools
//! fixed, read-only questions and changes nothing. A figure that could not be read says so; it is
//! never shown as zero.

use std::fmt::Write as _;

use lw_core::ByteSize;
use lw_engine::system::{
    DriverSummary, PagefileInfo, RestoreSummary, Section, StoreReport, SystemReport, report_this_pc,
};
use serde_json::{Value, json};

use crate::clean_cmd::Output;
use crate::strings;

/// Runs the report.
pub fn run_command(json: bool) -> Result<Output, String> {
    let report = report_this_pc()?;
    let text = if json {
        serde_json::to_string_pretty(&json_of(&report)).map_err(|e| e.to_string())?
    } else {
        render(&report)
    };
    Ok(Output { text, code: 0 })
}

pub(crate) fn size(bytes: u64) -> String {
    ByteSize(bytes).to_string()
}

/// The text for a section that has no reading.
fn without_reading<T>(section: &Section<T>) -> Option<String> {
    match section {
        Section::Ready(_) => None,
        Section::NeedsAdmin => Some(strings::SYSTEM_NEEDS_ADMIN.to_string()),
        Section::Unreadable(why) => Some(format!("{} {why}", strings::SYSTEM_UNREADABLE)),
    }
}

/// Writes a line, or the reason the section has no reading.
fn line(out: &mut String, text: &str) {
    let _ = writeln!(out, "  {text}");
}

fn plural<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}

pub(crate) fn render_store(out: &mut String, section: &Section<StoreReport>) {
    let _ = writeln!(out, "{}", strings::SYSTEM_STORE);
    if let Some(why) = without_reading(section) {
        return line(out, &why);
    }
    let Section::Ready(s) = section else { return };
    line(
        out,
        &format!(
            "Explorer shows {}, but the real size is {}.",
            size(s.explorer_reported),
            size(s.actual)
        ),
    );
    line(
        out,
        &format!(
            "Shared with Windows {}, backups and disabled features {}, cache {}.",
            size(s.shared),
            size(s.backups),
            size(s.cache)
        ),
    );
    let n = s.reclaimable_packages as usize;
    line(
        out,
        &format!(
            "{n} {} be cleaned up. Windows {} a cleanup.",
            plural(n, "package could", "packages could"),
            if s.cleanup_recommended {
                "recommends"
            } else {
                "does not recommend"
            }
        ),
    );
}

fn render_drivers(out: &mut String, section: &Section<DriverSummary>) {
    let _ = writeln!(
        out,
        "
{}",
        strings::SYSTEM_DRIVERS
    );
    if let Some(why) = without_reading(section) {
        return line(out, &why);
    }
    if let Section::Ready(d) = section {
        line(
            out,
            &format!(
                "{} driver packages installed, {} of them older copies of a driver that has a newer one.",
                d.total,
                d.older.len()
            ),
        );
    }
}

pub(crate) fn render_restore(out: &mut String, section: &Section<RestoreSummary>) {
    let _ = writeln!(
        out,
        "
{}",
        strings::SYSTEM_RESTORE
    );
    if let Some(why) = without_reading(section) {
        return line(out, &why);
    }
    let Section::Ready(r) = section else { return };
    if r.storage.is_empty() {
        line(out, strings::SYSTEM_NO_RESTORE);
    }
    for s in &r.storage {
        let n = r.copies.get(s.drive);
        line(
            out,
            &format!(
                "Drive {}: {n} restore {} {}.",
                s.drive,
                plural(n, "point uses", "points use"),
                size(s.used)
            ),
        );
    }
    if !r.deletable_drives.is_empty() {
        let drives: Vec<String> = r.deletable_drives.iter().map(ToString::to_string).collect();
        line(
            out,
            &format!(
                "The oldest could be removed on: {}. The newest is always kept.",
                drives.join(", ")
            ),
        );
    }
}

fn render_hibernation(out: &mut String, section: &Section<Option<u64>>) {
    let _ = writeln!(
        out,
        "
{}",
        strings::SYSTEM_HIBERNATION
    );
    match section {
        Section::Ready(Some(n)) => line(out, &format!("The hibernation file takes {}.", size(*n))),
        Section::Ready(None) => line(out, strings::SYSTEM_NO_HIBERNATION),
        other => {
            if let Some(why) = without_reading(other) {
                line(out, &why);
            }
        }
    }
}

fn render_pagefile(out: &mut String, section: &Section<PagefileInfo>) {
    let _ = writeln!(
        out,
        "
{}",
        strings::SYSTEM_PAGEFILE
    );
    if let Some(why) = without_reading(section) {
        return line(out, &why);
    }
    if let Section::Ready(p) = section {
        let show = |label: &str, n: Option<u64>| {
            format!("{label}: {}", n.map_or_else(|| "none".to_string(), size))
        };
        line(out, &show("Paging file", p.pagefile));
        line(out, &show("Swap file", p.swapfile));
    }
}

fn render_upgrade(out: &mut String, section: &Section<Vec<(String, u64)>>) {
    let _ = writeln!(
        out,
        "
{}",
        strings::SYSTEM_UPGRADE
    );
    if let Some(why) = without_reading(section) {
        return line(out, &why);
    }
    let Section::Ready(left) = section else {
        return;
    };
    if left.is_empty() {
        return line(out, strings::SYSTEM_NO_UPGRADE);
    }
    for (name, bytes) in left {
        line(out, &format!("{name}: {}", size(*bytes)));
    }
    line(out, strings::SYSTEM_UPGRADE_NOTE);
}

fn render_package_cache(out: &mut String, section: &Section<Option<u64>>) {
    let _ = writeln!(
        out,
        "
{}",
        strings::SYSTEM_PACKAGE_CACHE
    );
    match section {
        Section::Ready(Some(n)) => line(
            out,
            &format!("{}. {}", size(*n), strings::SYSTEM_PACKAGE_NOTE),
        ),
        Section::Ready(None) => line(out, "none"),
        other => {
            if let Some(why) = without_reading(other) {
                line(out, &why);
            }
        }
    }
}

/// The plain-language report.
#[must_use]
pub fn render(report: &SystemReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}
",
        strings::SYSTEM_HEADER
    );
    render_store(&mut out, &report.store);
    render_drivers(&mut out, &report.drivers);
    render_restore(&mut out, &report.restore);
    render_hibernation(&mut out, &report.hibernation);
    render_pagefile(&mut out, &report.pagefile);
    render_upgrade(&mut out, &report.upgrade_leftovers);
    render_package_cache(&mut out, &report.package_cache);
    out
}

/// One section's state as JSON: `ready`, `needs_admin` or `unreadable` (with the reason).
fn status<T>(section: &Section<T>, ready: impl FnOnce(&T) -> Value) -> Value {
    match section {
        Section::Ready(value) => json!({ "status": "ready", "data": ready(value) }),
        Section::NeedsAdmin => json!({ "status": "needs_admin" }),
        Section::Unreadable(why) => json!({ "status": "unreadable", "reason": why }),
    }
}

/// The report as JSON for other programs. All sizes are in bytes.
#[must_use]
pub fn json_of(report: &SystemReport) -> Value {
    json!({
        "schema": 1,
        "component_store": status(&report.store, |s| json!({
            "explorer_reported": s.explorer_reported,
            "actual": s.actual,
            "shared": s.shared,
            "backups": s.backups,
            "cache": s.cache,
            "reclaimable_packages": s.reclaimable_packages,
            "cleanup_recommended": s.cleanup_recommended,
        })),
        "drivers": status(&report.drivers, |d| json!({
            "total": d.total,
            "older_copies": d.older.iter().map(|p| json!({
                "published": p.published,
                "original": p.original,
                "provider": p.provider,
                "version": p.version,
            })).collect::<Vec<_>>(),
        })),
        "restore_points": status(&report.restore, |r| json!({
            "drives": r.storage.iter().map(|s| json!({
                "drive": s.drive.to_string(),
                "used": s.used,
                "allocated": s.allocated,
                "maximum": s.maximum,
                "copies": r.copies.get(s.drive),
            })).collect::<Vec<_>>(),
            "deletable_drives": r.deletable_drives.iter().map(ToString::to_string).collect::<Vec<_>>(),
        })),
        "hibernation_file": status(&report.hibernation, |h| json!({ "size": h })),
        "paging_files": status(&report.pagefile, |p| json!({
            "pagefile": p.pagefile,
            "swapfile": p.swapfile,
        })),
        "upgrade_leftovers": status(&report.upgrade_leftovers, |l| json!(
            l.iter().map(|(n, b)| json!({ "name": n, "size": b })).collect::<Vec<_>>()
        )),
        "package_cache": status(&report.package_cache, |p| json!({ "size": p })),
    })
}

#[cfg(test)]
#[path = "system_cmd_tests.rs"]
mod tests;
