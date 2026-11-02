//! Cleaning rules as data: TOML schema, parsing, validation and token expansion.
//!
//! Why it exists: rules are data embedded at build time (decision T3), so they can be reviewed
//! and validated without touching engine code. A rule that fails validation is a build failure,
//! not a runtime warning. This crate only reads and judges; it never touches the disk beyond
//! resolving root paths for the protected-list check.

mod check;
mod rule;
mod schema;
pub mod tokens;
mod validate;

pub use check::MAX_EXPLAIN_CHARS;
pub use rule::{Explain, Kind, Rule};
pub use tokens::{TOKEN_NAMES, TokenError, Tokens};
pub use validate::{Catalog, Problem};

/// The catalog files compiled into the program, as `(file name, text)`.
const EMBEDDED: &[(&str, &str)] = &[
    ("user.toml", include_str!("../../../catalog/user.toml")),
    ("shader.toml", include_str!("../../../catalog/shader.toml")),
    ("apps.toml", include_str!("../../../catalog/apps.toml")),
    ("dev.toml", include_str!("../../../catalog/dev.toml")),
    (
        "windows.toml",
        include_str!("../../../catalog/windows.toml"),
    ),
    ("system.toml", include_str!("../../../catalog/system.toml")),
];

/// Parses the embedded catalog. Any problem is returned, never ignored; tests and
/// `cargo xtask check` fail on it.
pub fn embedded() -> Result<Catalog, Vec<Problem>> {
    Catalog::parse(EMBEDDED)
}

#[cfg(test)]
#[path = "embedded_tests.rs"]
mod embedded_tests;

#[cfg(test)]
#[path = "seed_tests.rs"]
mod seed_tests;
