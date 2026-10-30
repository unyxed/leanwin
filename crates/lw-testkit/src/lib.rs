//! Test harness: throwaway test roots, fake profiles, link traps and untouched-folder proofs.
//!
//! Why it exists: the Guard and the Executor must be tested against real NTFS behavior (links,
//! locked files, long paths), but only ever inside folders made for the purpose. A [`TestRoot`]
//! lives under the temp directory as `leanwin-it-<random>` and carries the marker file that
//! development builds require before they will act at all (invariant S16). Everything here
//! refuses to touch a path outside its root.
//!
//! This crate creates and removes files, so the forbidden-API scan exempts it (decision T13). In
//! return `cargo xtask check` makes it a dev-dependency-only crate, so it can never be part of a
//! shipped binary.

mod manifest;
mod root;
mod traps;

pub use manifest::{Entry, Manifest, snapshot};
pub use root::{FakeProfile, MARKER_FILE, TestRoot};
pub use traps::{Traps, hard_link, junction, set_attrib, symlink_dir, symlink_file};
