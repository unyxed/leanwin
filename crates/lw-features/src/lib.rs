//! Read-only scanners per rule kind, plus leftovers, duplicates, projects, app versions and
//! parsers for Windows tool output.
//!
//! Why it exists: it turns catalog rules into `Finding`s without ever changing anything.
//! Only the `paths` scanner exists so far (milestone M2).

pub mod discover;
pub mod paths;
pub mod review;
pub mod system;

pub use discover::{Candidate, Discovery, Search, SearchRoot, discover, looks_like_a_cache};
pub use paths::{Claim, Finding, Item, ScanError, Skips, TICKS_PER_HOUR, now_filetime, scan};
pub use review::{Gathered, gather};
