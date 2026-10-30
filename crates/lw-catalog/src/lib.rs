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
const EMBEDDED: &[(&str, &str)] = &[];

/// Parses the embedded catalog. Any problem is returned, never ignored; tests and
/// `cargo xtask check` fail on it.
pub fn embedded() -> Result<Catalog, Vec<Problem>> {
    Catalog::parse(EMBEDDED)
}

#[cfg(test)]
mod embedded_tests {
    #[test]
    fn the_embedded_catalog_is_valid() {
        if let Err(problems) = super::embedded() {
            let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
            panic!("catalog problems:\n{}", lines.join("\n"));
        }
    }
}
