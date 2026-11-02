//! Reader for the component-store (WinSxS) report printed by DISM's analyze command.
//!
//! Why it exists: Explorer's size for `C:\Windows\WinSxS` is misleading because most of it is hard
//! links to files elsewhere. DISM knows the real figures, and the System screen shows them and
//! decides whether a cleanup is worth offering.
//!
//! The runner always asks DISM for English output (`/English`), so the labels are fixed. If a
//! label is missing, a figure is malformed, or the three parts do not add up to the total, the
//! whole report is rejected and nothing is offered (SAFETY S7).

use std::fmt;

/// The figures from the analyze report. All sizes are in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreReport {
    /// What Explorer shows for the folder (counts hard links twice).
    pub explorer_reported: u64,
    /// What the store really takes on disk.
    pub actual: u64,
    /// Part of `actual` shared with files elsewhere in Windows.
    pub shared: u64,
    /// Part of `actual` that is backups and disabled features.
    pub backups: u64,
    /// Part of `actual` that is cache and temporary data.
    pub cache: u64,
    /// When a cleanup last ran, as DISM printed it.
    pub last_cleanup: Option<String>,
    /// Packages a cleanup could remove.
    pub reclaimable_packages: u32,
    /// DISM's own recommendation.
    pub cleanup_recommended: bool,
}

/// Why the report could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreReportError {
    /// The expected lines were not there (wrong language, failed run, or a format change).
    NotRecognised,
    /// A figure could not be read.
    BadFigure,
    /// DISM printed an error.
    ToolError,
    /// Shared + backups + cache does not match the actual size.
    PartsDoNotAddUp,
}

impl fmt::Display for StoreReportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotRecognised => "Windows' answer was not in the expected form",
            Self::BadFigure => "a figure in Windows' answer could not be read",
            Self::ToolError => "Windows reported an error",
            Self::PartsDoNotAddUp => "the figures in Windows' answer do not add up",
        })
    }
}

impl std::error::Error for StoreReportError {}

/// Parse DISM's `/AnalyzeComponentStore /English` output.
pub fn parse_store_report(text: &str) -> Result<StoreReport, StoreReportError> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    if text
        .lines()
        .any(|l| l.trim_start().to_ascii_lowercase().starts_with("error:"))
    {
        return Err(StoreReportError::ToolError);
    }
    let find = |label: &str| -> Option<&str> {
        text.lines().find_map(|line| {
            let (name, value) = line.split_once(" : ").or_else(|| line.split_once(':'))?;
            (name.trim() == label).then_some(value.trim())
        })
    };
    let size = |label: &str| -> Result<u64, StoreReportError> {
        parse_size(find(label).ok_or(StoreReportError::NotRecognised)?)
    };
    let explorer_reported = size("Windows Explorer Reported Size of Component Store")?;
    let actual = size("Actual Size of Component Store")?;
    let shared = size("Shared with Windows")?;
    let backups = size("Backups and Disabled Features")?;
    let cache = size("Cache and Temporary Data")?;
    let reclaimable_packages: u32 = find("Number of Reclaimable Packages")
        .ok_or(StoreReportError::NotRecognised)?
        .parse()
        .map_err(|_| StoreReportError::BadFigure)?;
    let cleanup_recommended = match find("Component Store Cleanup Recommended") {
        Some("Yes") => true,
        Some("No") => false,
        Some(_) => return Err(StoreReportError::BadFigure),
        None => return Err(StoreReportError::NotRecognised),
    };
    let last_cleanup = find("Date of Last Cleanup")
        .filter(|v| !v.is_empty())
        .map(str::to_string);

    // Each figure is rounded to two decimals of a GB, so allow that much slack per part.
    let parts = shared
        .checked_add(backups)
        .and_then(|v| v.checked_add(cache))
        .ok_or(StoreReportError::BadFigure)?;
    let slack = 4 * (GIB / 100);
    if parts.abs_diff(actual) > slack {
        return Err(StoreReportError::PartsDoNotAddUp);
    }
    Ok(StoreReport {
        explorer_reported,
        actual,
        shared,
        backups,
        cache,
        last_cleanup,
        reclaimable_packages,
        cleanup_recommended,
    })
}

const KIB: u64 = 1024;
const GIB: u64 = KIB * KIB * KIB;

/// "21.32 GB", "512.00 MB", "3 KB", "0 bytes" (binary units, as DISM prints them).
pub(crate) fn parse_size(text: &str) -> Result<u64, StoreReportError> {
    let mut parts = text.split_whitespace();
    let (Some(number), Some(unit), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(StoreReportError::BadFigure);
    };
    let multiplier = match unit {
        "bytes" | "byte" => 1,
        "KB" => KIB,
        "MB" => KIB * KIB,
        "GB" => GIB,
        "TB" => GIB * KIB,
        _ => return Err(StoreReportError::BadFigure),
    };
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let digits_only = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !digits_only(whole) || !digits_only(fraction) || fraction.len() > 2 {
        return Err(StoreReportError::BadFigure);
    }
    let whole: u64 = whole.parse().map_err(|_| StoreReportError::BadFigure)?;
    let hundredths: u64 = if fraction.is_empty() {
        0
    } else {
        let value: u64 = fraction.parse().map_err(|_| StoreReportError::BadFigure)?;
        if fraction.len() == 1 {
            value * 10
        } else {
            value
        }
    };
    let bytes = whole
        .checked_mul(multiplier)
        .and_then(|w| {
            hundredths
                .checked_mul(multiplier)
                .map(|h| h / 100)
                .and_then(|h| w.checked_add(h))
        })
        .ok_or(StoreReportError::BadFigure)?;
    Ok(bytes)
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
