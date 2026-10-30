//! Environment tokens such as `%LOCALAPPDATA%` in catalog roots.
//!
//! Why it exists: a root must mean "this folder of the *target user*", never whatever the current
//! process environment happens to say (docs/CATALOG.md section 1, SAFETY section 6). The caller
//! supplies the folders (from Known Folders in the product, from a fake profile in tests); this
//! module only substitutes them, and fails on any token it was not given (S7).

use std::collections::HashMap;
use std::fmt;

/// The tokens a catalog root may start with.
pub const TOKEN_NAMES: [&str; 8] = [
    "LOCALAPPDATA",
    "APPDATA",
    "LOCALLOW",
    "USERPROFILE",
    "PROGRAMDATA",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "TEMP",
];

/// Why a root could not be expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenError {
    /// The root does not start with a `%TOKEN%`.
    NoLeadingToken(String),
    /// The token is not one of [`TOKEN_NAMES`].
    UnknownToken(String),
    /// The token is known but the caller did not supply a folder for it.
    Unresolved(String),
    /// A `%` appears again after the leading token.
    StrayPercent(String),
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenError::NoLeadingToken(r) => {
                write!(
                    f,
                    "root `{r}` must start with a token such as %LOCALAPPDATA%"
                )
            }
            TokenError::UnknownToken(t) => write!(f, "unknown token %{t}%"),
            TokenError::Unresolved(t) => write!(f, "no folder was supplied for %{t}%"),
            TokenError::StrayPercent(r) => write!(f, "root `{r}` has a `%` after its first token"),
        }
    }
}

impl std::error::Error for TokenError {}

/// The folder each token stands for, for one target user.
#[derive(Debug, Clone, Default)]
pub struct Tokens {
    folders: HashMap<&'static str, String>,
}

impl Tokens {
    /// An empty set; every expansion fails until folders are added.
    #[must_use]
    pub fn new() -> Tokens {
        Tokens::default()
    }

    /// Sets the folder for a token (name without percent signs). Names outside
    /// [`TOKEN_NAMES`] are ignored, because no root could use them.
    #[must_use]
    pub fn with(mut self, name: &str, folder: &str) -> Tokens {
        if let Some(known) = TOKEN_NAMES.iter().find(|n| n.eq_ignore_ascii_case(name)) {
            self.folders
                .insert(known, folder.trim_end_matches('\\').to_string());
        }
        self
    }

    /// Splits `%TOKEN%\rest` into its token name and the rest, checking only the shape.
    pub(crate) fn split(root: &str) -> Result<(&'static str, &str), TokenError> {
        let Some(body) = root.strip_prefix('%') else {
            return Err(TokenError::NoLeadingToken(root.to_string()));
        };
        let Some((name, rest)) = body.split_once('%') else {
            return Err(TokenError::NoLeadingToken(root.to_string()));
        };
        let Some(known) = TOKEN_NAMES.iter().find(|n| n.eq_ignore_ascii_case(name)) else {
            return Err(TokenError::UnknownToken(name.to_string()));
        };
        if rest.contains('%') {
            return Err(TokenError::StrayPercent(root.to_string()));
        }
        Ok((known, rest))
    }

    /// Replaces the leading token of `root` with its folder.
    pub fn expand(&self, root: &str) -> Result<String, TokenError> {
        let (name, rest) = Tokens::split(root)?;
        let Some(folder) = self.folders.get(name) else {
            return Err(TokenError::Unresolved(name.to_string()));
        };
        Ok(format!("{folder}{rest}"))
    }
}

#[cfg(test)]
#[path = "tokens_tests.rs"]
mod tests;
