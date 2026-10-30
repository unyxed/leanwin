//! Read-only scanners per rule kind, plus leftovers, duplicates, projects, app versions and
//! parsers for Windows tool output.
//!
//! Why it exists: it turns catalog rules into `Finding`s without ever changing anything.
//! Only the `paths` scanner exists so far (milestone M2).

pub mod paths;

pub use paths::{Claim, Finding, Item, ScanError, Skips, now_filetime, scan};
