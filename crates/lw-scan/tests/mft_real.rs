//! Cross-validation of the MFT reader against the folder walker on a real NTFS volume.
//!
//! Why it exists: the MFT parser is tested on hand-built records, which proves it does what its
//! author understood, not that NTFS agrees. This test reads one real volume both ways and
//! compares every folder the walker could open: size on disk, logical size and file count must
//! match. It needs administrator rights and a volume, so it is ignored by default; the normal way
//! to run it is `cargo xtask fixtures` (elevated), which builds a quiet test volume, runs this
//! test against it and removes the volume again. It can also be pointed at a real drive:
//!
//! On a real drive, folders below online-only cloud folders are counted by the MFT reader (they
//! are real files in the table) but not by the walker (which never enters them), so those folders
//! are expected to differ there; the fixture volume has none.
//!
//! ```text
//! $env:LEANWIN_MFT_DRIVE = "C"          # the drive to read
//! $env:LEANWIN_MFT_TOLERANCE_PCT = "1"  # optional; default 0 (exact), use >0 on a busy drive
//! cargo test -p lw-scan --test mft_real -- --ignored --nocapture
//! ```

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::cast_precision_loss,
    clippy::many_single_char_names
)]

use std::collections::HashMap;
use std::time::Instant;

use lw_scan::mft::scan_volume;
use lw_scan::{Control, Index, NodeId, Options, scan};

/// Per node: space the walker reports for files kept *inside* their file-table record (anything
/// under one cluster; the walker rounds their size up to 8 bytes). The MFT reader reports 0 for
/// them on purpose: those bytes live in the `$MFT` itself, which an MFT scan counts as a file.
/// So the exact expectation is `walker - resident == mft`. (Assumes 4 KiB clusters, the default.)
fn resident_in_subtree(index: &Index) -> Vec<u64> {
    let mut sums = vec![0u64; index.len()];
    for id in (0..index.len()).rev() {
        let id = u32::try_from(id).unwrap();
        let info = index.info(id);
        if !info.is_dir && info.alloc > 0 && info.alloc < 4096 {
            sums[id as usize] += info.alloc;
        }
        if let Some(parent) = index.parent(id) {
            sums[parent as usize] += sums[id as usize];
        }
    }
    sums
}

fn paths_of_folders(index: &Index) -> HashMap<String, NodeId> {
    let mut map = HashMap::new();
    let mut stack = vec![index.root()];
    while let Some(id) = stack.pop() {
        map.insert(index.path(id).to_lowercase(), id);
        for c in index.children(id) {
            let info = index.info(*c);
            if info.is_dir && !info.is_link && !info.is_cloud {
                stack.push(*c);
            }
        }
    }
    map
}

#[test]
#[ignore = "needs administrator rights and LEANWIN_MFT_DRIVE (see the file header)"]
fn mft_matches_the_walker() {
    let Ok(drive) = std::env::var("LEANWIN_MFT_DRIVE") else {
        eprintln!("SKIPPED: set LEANWIN_MFT_DRIVE to the drive letter to read");
        return;
    };
    let letter = drive
        .chars()
        .next()
        .expect("a drive letter")
        .to_ascii_uppercase();
    let tolerance: f64 = std::env::var("LEANWIN_MFT_TOLERANCE_PCT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let root = format!("{letter}:\\");

    let t = Instant::now();
    let walker = scan(&root, Options::default(), &Control::new()).expect("walker scan");
    let walker_secs = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let mft = scan_volume(letter, &Control::new()).expect("MFT scan (are you elevated?)");
    let mft_secs = t.elapsed().as_secs_f64();
    println!(
        "walker: {} files, {} folders, {} bytes on disk, {walker_secs:.2} s",
        walker.stats().files,
        walker.stats().dirs,
        walker.stats().total_alloc
    );
    println!(
        "mft:    {} files, {} folders, {} bytes on disk, {mft_secs:.2} s, problems {:?}",
        mft.index.stats().files,
        mft.index.stats().dirs,
        mft.index.stats().total_alloc,
        mft.problems
    );

    let in_mft = paths_of_folders(&mft.index);
    let resident = resident_in_subtree(&walker);
    let mut checked = 0u64;
    let mut extra_total = 0u64;
    let mut streams_extra = 0u64;
    let mut missing = Vec::new();
    let mut different = Vec::new();
    for (path, wid) in paths_of_folders(&walker) {
        let w = walker.info(wid);
        // Folders the walker could not open have no trustworthy figure to compare with. The root
        // is skipped too: the MFT also holds system files no folder listing shows.
        if w.unreadable || wid == walker.root() {
            continue;
        }
        let Some(mid) = in_mft.get(&path) else {
            missing.push(path);
            continue;
        };
        let m = mft.index.info(*mid);
        checked += 1;
        let off = |a: u64, b: u64| {
            let (a, b) = (a as f64, b as f64);
            (a - b).abs() > a.max(b) * tolerance / 100.0
        };
        // The MFT also counts space the walker cannot see: folder name indexes and extra data
        // streams. So it may be larger than the walker's figure (adjusted for in-record files),
        // never smaller; the logical size and the file count must match exactly.
        let expected_alloc = w.total_alloc - resident[wid as usize];
        extra_total += m.total_alloc.saturating_sub(expected_alloc);
        if path.ends_with("\\streams") {
            streams_extra = m.total_alloc.saturating_sub(expected_alloc);
        }
        let under = (m.total_alloc as f64) < expected_alloc as f64 * (1.0 - tolerance / 100.0);
        if under || off(w.total_size, m.total_size) || w.files != m.files {
            different.push(format!(
                "{path}: walker {} on disk / {} bytes / {} files, mft {} / {} / {}",
                w.total_alloc, w.total_size, w.files, m.total_alloc, m.total_size, m.files
            ));
        }
    }
    println!(
        "compared {checked} folders; {} missing, {} different",
        missing.len(),
        different.len()
    );
    for line in missing.iter().take(20) {
        println!("  missing from the MFT result: {line}");
    }
    for line in different.iter().take(40) {
        println!("  differs: {line}");
    }
    println!(
        "space only the file table sees, summed over compared folders (folders nest, so this overlaps): {extra_total} bytes"
    );
    if std::env::var("LEANWIN_MFT_FIXTURE").is_ok() {
        // The fixture's `streams` folder holds one file with a 50,000-byte hidden stream.
        assert!(
            streams_extra >= 50_000,
            "the hidden stream was not counted: {streams_extra}"
        );
    }
    assert!(checked > 0, "nothing was compared");
    assert!(
        missing.is_empty(),
        "{} folders are missing from the MFT result",
        missing.len()
    );
    assert!(different.is_empty(), "{} folders differ", different.len());
}
