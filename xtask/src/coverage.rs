//! Reads an lcov report and lists the lines no test executed.
//!
//! Why it exists: the `lw-safety` coverage gate (decision T14) must name the exact lines that are
//! not covered, so a failure tells Claude what test to write. `cargo llvm-cov` can print a
//! percentage but cannot say which line a "1 missed" refers to.

/// Lines that were instrumented, and the ones that never ran.
#[derive(Debug, PartialEq, Eq)]
pub struct LineCoverage {
    /// Number of instrumented lines.
    pub found: usize,
    /// `(file, line)` for every instrumented line with a hit count of zero.
    pub missed: Vec<(String, u32)>,
}

/// Parses lcov text (`SF:` starts a file, `DA:<line>,<hits>` is one line).
pub fn parse_lcov(text: &str) -> LineCoverage {
    let mut file = String::new();
    let mut found = 0;
    let mut missed = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix("SF:") {
            file = name.to_string();
        } else if let Some(data) = line.strip_prefix("DA:") {
            let mut parts = data.split(',');
            let number = parts.next().and_then(|n| n.parse::<u32>().ok());
            let hits = parts.next().and_then(|h| h.parse::<u64>().ok());
            if let (Some(number), Some(hits)) = (number, hits) {
                found += 1;
                if hits == 0 {
                    missed.push((file.clone(), number));
                }
            }
        }
    }
    LineCoverage { found, missed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_every_instrumented_line_and_lists_the_ones_with_no_hits() {
        let lcov = "TN:\nSF:a.rs\nDA:1,5\nDA:2,0\nDA:3,1\nLF:3\nLH:2\nend_of_record\n\
                    SF:b.rs\nDA:10,0\nDA:11,2\nend_of_record\n";
        let c = parse_lcov(lcov);
        assert_eq!(c.found, 5);
        assert_eq!(
            c.missed,
            vec![("a.rs".to_string(), 2), ("b.rs".to_string(), 10)]
        );
    }

    #[test]
    fn a_fully_covered_report_has_nothing_missed() {
        let c = parse_lcov("SF:a.rs\nDA:1,3\nDA:2,1\nend_of_record\n");
        assert_eq!(c.found, 2);
        assert_eq!(c.missed, Vec::<(String, u32)>::new());
    }

    #[test]
    fn an_empty_report_finds_nothing_and_is_not_mistaken_for_success_by_the_caller() {
        let c = parse_lcov("");
        assert_eq!(c.found, 0);
        assert_eq!(c.missed, Vec::<(String, u32)>::new());
    }

    #[test]
    fn lines_with_a_checksum_field_and_garbage_are_handled() {
        let c = parse_lcov("SF:a.rs\nDA:7,0,abcdef\nDA:oops\nDA:8,x\nBRDA:1,0,0,-\n");
        assert_eq!(c.found, 1);
        assert_eq!(c.missed, vec![("a.rs".to_string(), 7)]);
    }
}
