//! The Executor: the only crate allowed to change files or system state (invariant S3).
//!
//! Why it exists: one choke point can be tested exhaustively. Every action is re-authorized by
//! `lw-safety::Guard` right before it runs, and is journaled. Also owns quarantine, restore and
//! the fixed tool allowlist. Empty until milestone M1.
