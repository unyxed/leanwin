//! Cleaning rules as data: TOML schema, parsing, validation and token expansion.
//!
//! Why it exists: rules are data embedded at build time (decision T3), so they can be reviewed
//! and validated without touching engine code. Empty until milestone M2.
