//! Read-only disk scanning: the parallel directory walker, the NTFS MFT reader and the analyzer index.
//!
//! Why it exists: the analyzer and every rule scanner need fast, correct size accounting. This
//! crate is read-only by construction; the forbidden-API scan in `cargo xtask check` enforces it.

pub mod index;
pub mod mft;
pub mod treemap;
pub mod views;
pub mod walk;

pub use index::{Index, Info, NodeId, Stats};
pub use walk::{Control, Options, ScanError, scan};

#[cfg(test)]
mod treemap_tests;
#[cfg(test)]
mod views_tests;
#[cfg(test)]
mod walk_tests;
