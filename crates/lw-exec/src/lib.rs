//! The Executor: the only crate allowed to change the filesystem (invariant S3).
//!
//! Why it exists: one choke point can be tested completely. Every action is authorized by the
//! Guard immediately before it runs, works through a single open handle, and is journaled before
//! and after (S5, S11). See `docs/ARCHITECTURE.md` section 7.

pub mod config_store;
pub mod elevate;
pub mod executor;
pub mod handoff_store;
pub mod journal;
pub mod profile_path;
pub mod quarantine;
pub mod recovery;
mod restore;
pub mod tools;

pub use executor::{Done, Executor, Outcome};
pub use journal::Journal;
pub use profile_path::read_file_in_profile;
pub use quarantine::QuarantineRoots;
pub use tools::{
    ExitClass, Launch, NoRestoreConfirmation, OUTPUT_LIMIT, QueryResult, RawRun, RestorePointMaker,
    Spawner, SystemRestorePointMaker, SystemSpawner, classify_exit, prepare_system_restore,
    program_path_in, run_query,
};
