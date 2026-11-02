//! A validated catalog rule.
//!
//! Why it exists: everything past the loader works with this type, never with raw TOML, so a
//! rule that reached here has already passed every check in `validate` (S9, S10, S13 and the
//! evidence requirement). Fields are public for reading; the only way to get a `Rule` is
//! [`crate::Catalog::parse`].

use lw_core::{Mode, RuleId, SystemArea, Tier, ToolId};

/// How a rule finds its candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Files below fixed roots that match `include`.
    Paths,
    /// A developer tool's own cleanup command, with `roots` as the fallback when the tool is
    /// not installed (T6).
    Tool(ToolId),
    /// A Windows-managed storage area. The rule names the area only; its report and its action are
    /// fixed in code and run through official Windows tools (S6).
    System(SystemArea),
}

/// The three plain-language sentences shown for every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explain {
    /// What the data is.
    pub what: String,
    /// What the user may notice after it is gone.
    pub effect: String,
    /// Whether and how it comes back.
    pub returns: String,
}

/// One rule of the cleaning catalog, validated.
// The four flags mirror the TOML fields one to one; grouping them would only hide the schema.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// Stable dotted id, never reused.
    pub id: RuleId,
    /// Name shown in the UI.
    pub name: String,
    /// UI grouping.
    pub group: String,
    /// Risk tier.
    pub tier: Tier,
    /// Mode a fresh install uses.
    pub default_mode: Mode,
    /// Strongest mode the user may choose (S9).
    pub max_mode: Mode,
    /// True when the rule needs an elevated process.
    pub admin: bool,
    /// Plain-language description.
    pub explain: Explain,
    /// How candidates are found.
    pub kind: Kind,
    /// Root folders, each starting with an environment token.
    pub roots: Vec<String>,
    /// Glob patterns, relative to a root, that the rule claims.
    pub include: Vec<String>,
    /// Glob patterns, relative to a root, that are left alone.
    pub exclude: Vec<String>,
    /// Items changed more recently than this are skipped.
    pub min_age_hours: u32,
    /// Process names (lower case) that must not be running.
    pub apps_closed: Vec<String>,
    /// In Auto mode, clean only when the rule's total exceeds this many MiB.
    pub auto_threshold_mb: Option<u64>,
    /// Move to the undo store instead of deleting.
    pub quarantine: bool,
    /// Why a moderate rule deletes directly (S10); `Some` exactly when that applies.
    pub quarantine_optout_reason: Option<String>,
    /// Where the claim "this is safe to remove" was checked.
    pub evidence: String,
    /// True once the evidence was checked.
    pub verified: bool,
    /// False for a rule that ships switched off.
    pub enabled: bool,
    /// Free-text note, for example why a rule ships disabled.
    pub note: String,
}

impl Rule {
    /// The mode a fresh install uses, never above `max_mode` (validated at load).
    #[must_use]
    pub fn starting_mode(&self) -> Mode {
        if self.enabled {
            self.default_mode
        } else {
            Mode::Off
        }
    }
}
