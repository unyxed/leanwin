//! Small formatting helpers shared by the screens.

use lw_core::ByteSize;
use lw_engine::session_id;

/// Windows `FILETIME` ticks per day.
const TICKS_PER_DAY: i64 = 864_000_000_000;

/// Sizes in plain units (`3.4 GiB`).
#[must_use]
pub fn bytes(n: u64) -> String {
    ByteSize(n).to_string()
}

/// A count with thousands separators (`412,345`).
#[must_use]
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `2026-10-30 15:30` from a session id like `20261030T153012Z-4242`; the id itself when it
/// does not look like one.
#[must_use]
pub fn session_label(id: &str) -> String {
    let b = id.as_bytes();
    let digits =
        |r: std::ops::Range<usize>| b.get(r).is_some_and(|s| s.iter().all(u8::is_ascii_digit));
    if b.len() >= 15 && digits(0..8) && b[8] == b'T' && digits(9..13) {
        format!(
            "{}-{}-{} {}:{}",
            &id[0..4],
            &id[4..6],
            &id[6..8],
            &id[9..11],
            &id[11..13]
        )
    } else {
        id.to_string()
    }
}

/// The date (`2026-11-06`) that is `days` after the moment `filetime`.
#[must_use]
pub fn date_after(filetime: i64, days: u32) -> String {
    let id = session_id(
        filetime.saturating_add(i64::from(days).saturating_mul(TICKS_PER_DAY)),
        0,
    );
    session_label(&id).chars().take(10).collect()
}

/// Whole days between two moments (never negative).
#[must_use]
pub fn days_between(from: i64, to: i64) -> i64 {
    (to - from).max(0) / TICKS_PER_DAY
}

/// `text` cut to `width` characters, with `…` when something was cut.
#[must_use]
pub fn clip(text: &str, width: usize) -> String {
    let n = text.chars().count();
    if n <= width {
        text.to_string()
    } else if width == 0 {
        String::new()
    } else {
        let head: String = text.chars().take(width - 1).collect();
        format!("{head}…")
    }
}

/// A path cut in the middle so the start and the file name both stay visible.
#[must_use]
pub fn clip_middle(text: &str, width: usize) -> String {
    let n = text.chars().count();
    if n <= width || width < 8 {
        return clip(text, width);
    }
    let tail = (width - 1) / 2;
    let head = width - 1 - tail;
    let a: String = text.chars().take(head).collect();
    let b: String = text.chars().skip(n - tail).collect();
    format!("{a}…{b}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_get_thousands_separators() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1000), "1,000");
        assert_eq!(count(1_234_567), "1,234,567");
    }

    #[test]
    fn session_ids_read_as_dates() {
        assert_eq!(session_label("20261030T153012Z-77"), "2026-10-30 15:30");
        assert_eq!(session_label("odd"), "odd");
    }

    #[test]
    fn clipping_keeps_the_ends() {
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("abc", 4), "abc");
        assert_eq!(
            clip_middle("C:\\Users\\testuser\\AppData\\Local\\Temp\\x.tmp", 20)
                .chars()
                .count(),
            20
        );
    }

    #[test]
    fn dates_after_a_number_of_days() {
        // 2026-10-30 00:00 UTC as FILETIME ticks.
        let start = (1_793_318_400 + 11_644_473_600) * 10_000_000;
        assert_eq!(date_after(start, 7), "2026-11-06");
        assert_eq!(days_between(start, start + 3 * TICKS_PER_DAY), 3);
    }
}
