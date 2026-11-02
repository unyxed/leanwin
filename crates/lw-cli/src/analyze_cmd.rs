//! `leanwin analyze`: where the space went on a drive or in a folder. Read-only.
//!
//! Why it exists: it is the scriptable face of the analyzer (`PRODUCT.md` section 4.2) and the way
//! to measure it against what Windows reports. It never changes anything. The engine does the
//! scan; this file turns the summary into plain words or JSON. For a whole drive it states the
//! gap between what Windows says is in use and what could be counted, with the reason, instead
//! of hiding it.

use std::fmt::Write as _;
use std::time::Duration;

use lw_core::ByteSize;
use lw_engine::{Control, Method, Options, Summary, analyze_with, summarize};

use crate::clean_cmd::Output;
use crate::strings;

/// `leanwin analyze PATH`.
pub fn analyze_command(
    path: &str,
    top: usize,
    json: bool,
    method: Method,
) -> Result<Output, String> {
    let path = normalize(path);
    let analysis = analyze_with(&path, method, Options::default(), &Control::new())
        .map_err(|e| e.to_string())?;
    let summary = summarize(&analysis, top);
    let text = if json {
        serde_json::to_string_pretty(&serde_json::json!({ "schema": 1, "analysis": summary }))
            .map_err(|e| e.to_string())?
    } else {
        render(&summary)
    };
    Ok(Output { text, code: 0 })
}

/// `C:` and `c:/` are accepted as the drive root; everything else must already be a full path.
fn normalize(path: &str) -> String {
    let path = path.trim().replace('/', "\\");
    if path.len() == 2 && path.ends_with(':') {
        format!("{path}\\")
    } else {
        path
    }
}

fn percent(part: u64, whole: u64) -> String {
    if whole == 0 {
        return "  0%".to_string();
    }
    #[allow(clippy::cast_precision_loss)]
    let p = part as f64 * 100.0 / whole as f64;
    format!("{p:>3.0}%")
}

fn bar(part: u64, whole: u64) -> String {
    const WIDTH: u64 = 20;
    let filled = if whole == 0 {
        0
    } else {
        u64::try_from(u128::from(part) * u128::from(WIDTH) / u128::from(whole)).unwrap_or(WIDTH)
    };
    let filled = usize::try_from(filled.min(WIDTH)).unwrap_or(0);
    format!("{}{}", "#".repeat(filled), ".".repeat(20 - filled))
}

/// The plain-language report.
#[allow(clippy::too_many_lines)] // one flat report, easier to read in one piece
#[must_use]
pub fn render(s: &Summary) -> String {
    let mut out = String::new();
    let t = &s.totals;
    let secs = Duration::from_millis(s.elapsed_ms).as_secs_f64();
    let _ = writeln!(
        out,
        "{} {}  (read in {secs:.1} s)\n",
        strings::ANALYZE_TITLE,
        s.root
    );
    let how = if s.method == "mft" {
        "the file table (fast, administrator)"
    } else {
        "folder by folder"
    };
    let _ = writeln!(out, "  Read by        {how}");
    if s.peak_memory_bytes > 0 {
        let _ = writeln!(
            out,
            "  Memory used    {} (peak)",
            ByteSize(s.peak_memory_bytes)
        );
    }
    if let Some(note) = &s.note {
        let _ = writeln!(out, "                 {note}");
    }
    let _ = writeln!(
        out,
        "  Counted        {}  in {} files and {} folders",
        ByteSize(t.alloc),
        t.files,
        t.dirs
    );
    if let Some(v) = &s.volume {
        let _ = writeln!(
            out,
            "  Windows says   {}  in use of {}",
            ByteSize(v.used),
            ByteSize(v.total)
        );
        if v.reserved > 0 {
            let _ = writeln!(
                out,
                "  Reserved       {}  {}",
                ByteSize(v.reserved),
                strings::ANALYZE_RESERVED
            );
        }
        let _ = writeln!(
            out,
            "  Not visible    {}  {}",
            ByteSize(v.not_counted),
            strings::ANALYZE_NOT_VISIBLE
        );
    }
    if t.unreadable > 0 {
        let _ = writeln!(
            out,
            "  Skipped        {} folders could not be opened (no permission)",
            t.unreadable
        );
    }
    if t.links > 0 {
        let _ = writeln!(out, "  Links          {} not followed", t.links);
    }
    if t.cloud > 0 {
        let _ = writeln!(
            out,
            "  Cloud files    {} (online-only, counted by what they take on this PC)",
            t.cloud
        );
    }
    if t.cancelled {
        let _ = writeln!(out, "\n  {}", strings::ANALYZE_PARTIAL);
    }
    let _ = writeln!(out, "\n{}", strings::ANALYZE_FOLDERS);
    for e in &s.top_level {
        let _ = writeln!(
            out,
            "  {} {} {:>10}  {}{}",
            bar(e.alloc, t.alloc),
            percent(e.alloc, t.alloc),
            ByteSize(e.alloc).to_string(),
            e.name,
            if e.is_dir { "\\" } else { "" }
        );
    }
    let _ = writeln!(out, "\n{}", strings::ANALYZE_FILES);
    for e in &s.largest {
        let _ = writeln!(out, "  {:>10}  {}", ByteSize(e.alloc).to_string(), e.name);
    }
    let _ = writeln!(out, "\n{}", strings::ANALYZE_TYPES);
    for g in &s.by_type {
        let _ = writeln!(
            out,
            "  {} {:>10}  {} ({} files)",
            percent(g.alloc, t.alloc),
            ByteSize(g.alloc).to_string(),
            g.label,
            g.files
        );
    }
    out
}

#[cfg(test)]
#[path = "analyze_cmd_tests.rs"]
mod tests;
