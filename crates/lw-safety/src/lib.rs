//! The Guard: canonical paths, the hard-coded protected list, confinement mode and quotas.
//!
//! Why it exists: `docs/SAFETY.md` makes this the one place that decides whether an action may
//! happen. It must reach 100% line coverage and provoke every refusal reason (decision T14).
//! Built up piece by piece during milestone M1.

// The `test-support` feature builds approvals that skip the Guard, for other crates' tests only.
// A development or test build is the only place it may exist; no release build can contain it.
// (Only `lw-exec` enables it, as a dev-dependency, which a release build of the program never
// compiles; `cargo xtask check` also scans every manifest for it.)
#[cfg(all(feature = "test-support", not(debug_assertions)))]
compile_error!(
    "the `test-support` feature skips the Guard and must never be part of a release build"
);

pub mod action;
pub mod canonical;
pub mod claim;
pub mod confine;
pub mod guard;
pub mod layout;
pub mod path;
pub mod protected;
pub mod tool;

#[cfg(test)]
mod guard_tests;
#[cfg(test)]
mod property_tests;

pub use action::{Action, ActionKind, ItemIdentity};
pub use canonical::{CanonError, CanonicalPath, canonicalize};
pub use claim::{PatternError, Patterns, claims, pattern_problem};
pub use confine::{ConfineError, Confinement, TEST_ROOT_MARKER};
pub use guard::{
    Authorized, GuardContext, Limits, Refusal, Requester, RuleMeta, TargetFacts, Usage, authorize,
    authorize_purge, authorize_quarantine_destination, authorize_restore,
};
pub use layout::detect_user_data_folders;
pub use protected::{ExtraProtected, Origin, ProtectedHit, ProtectedList, SystemLayout};
pub use tool::{
    AuthorizedRestorePoint, AuthorizedTool, DriveLetter, DriverName, DriverTarget, QueryOp,
    RestorePointStatus, SystemTool, ToolCommand, ToolOp, authorize_restore_point, authorize_tool,
};
