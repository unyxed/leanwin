//! The Guard: canonical paths, the hard-coded protected list, confinement mode and quotas.
//!
//! Why it exists: `docs/SAFETY.md` makes this the one place that decides whether an action may
//! happen. It must reach 100% line coverage and provoke every refusal reason (decision T14).
//! Built up piece by piece during milestone M1.

pub mod canonical;
pub mod path;
pub mod protected;

pub use canonical::{CanonError, CanonicalPath, canonicalize};
