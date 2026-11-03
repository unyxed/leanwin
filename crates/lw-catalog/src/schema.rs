//! The shape of a catalog file as written in TOML, before any validation.
//!
//! Why it exists: parsing and judging are separate steps. This module only says what the text may
//! contain (unknown keys are errors, so a typo in a safety field cannot be silently ignored);
//! `validate` decides whether the values are acceptable and builds the checked [`crate::Rule`].

use serde::Deserialize;

/// One catalog file: a list of `[[rule]]` tables.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawFile {
    #[serde(default, rename = "rule")]
    pub rules: Vec<RawRule>,
}

/// The three plain-language sentences every rule must carry.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawExplain {
    pub what: Option<String>,
    pub effect: Option<String>,
    pub returns: Option<String>,
}

/// One `[[rule]]` table, exactly as written.
// The four flags mirror the TOML fields one to one.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawRule {
    pub id: String,
    pub name: String,
    pub group: String,
    pub tier: String,
    pub default_mode: String,
    pub max_mode: String,
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub explain: RawExplain,
    pub kind: String,
    pub tool: Option<String>,
    pub system: Option<String>,
    #[serde(default)]
    pub roots: Vec<String>,
    #[serde(default = "default_include")]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub min_age_hours: u32,
    #[serde(default)]
    pub apps_closed: Vec<String>,
    pub auto_threshold_mb: Option<u64>,
    #[serde(default = "default_true")]
    pub quarantine: bool,
    pub quarantine_optout_reason: Option<String>,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub note: String,
}

fn default_include() -> Vec<String> {
    vec!["**/*".to_string()]
}

fn default_true() -> bool {
    true
}
