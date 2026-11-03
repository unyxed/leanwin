//! Scanning the whole catalog: one report line per rule, nothing changed.
//!
//! Why it exists: `leanwin scan` and the Clean screen need the same answer to "what could be
//! cleaned, and how much?". A rule is scanned only if it is enabled and its roots pass the
//! protected-list check on this PC (S2); otherwise the report says why it was not, instead of
//! guessing (S7).

use std::collections::HashMap;
use std::fmt;

use lw_catalog::{Catalog, Kind, Rule};
use lw_core::Mode;
use lw_features::{Claim, Finding, now_filetime, paths};
use serde::Serialize;

use crate::env::Environment;

/// What to scan.
#[derive(Debug, Clone, Default)]
pub struct ScanRequest {
    /// Only this rule, when set.
    pub rule: Option<String>,
}

/// Why a request could not be answered at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanRequestError {
    /// The requested rule id is not in the catalog.
    UnknownRule(String),
}

impl fmt::Display for ScanRequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScanRequestError::UnknownRule(id) => write!(f, "There is no rule called `{id}`."),
        }
    }
}

impl std::error::Error for ScanRequestError {}

/// What was left out of a rule's results.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct SkipReport {
    /// Links, never followed.
    pub links: u64,
    /// Cloud files not stored on this PC.
    pub cloud: u64,
    /// System files.
    pub system: u64,
    /// Items changed too recently.
    pub too_new: u64,
    /// Items Windows would not let the scan read.
    pub unreadable: u64,
    /// Folders the rule looks in that this PC does not have.
    pub roots_missing: u64,
}

/// The outcome for one rule.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Status {
    /// The rule was scanned.
    Scanned {
        /// Files it would remove.
        files: u64,
        /// Folders it would remove once empty.
        folders: u64,
        /// Space the files take on disk.
        bytes: u64,
        /// What was left out.
        skipped: SkipReport,
    },
    /// The rule ships switched off.
    Disabled {
        /// Why.
        note: String,
    },
    /// The rule could not be scanned on this PC.
    Unavailable {
        /// Why, in plain words.
        reason: String,
    },
}

/// One line of the report.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RuleReport {
    /// Rule id.
    pub id: String,
    /// Name shown to the user.
    pub name: String,
    /// Risk tier.
    pub tier: &'static str,
    /// Mode the rule starts in.
    pub mode: &'static str,
    /// True when the rule needs administrator rights to act.
    pub admin: bool,
    /// What the scan found.
    #[serde(flatten)]
    pub status: Status,
}

/// The result of scanning the catalog.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ScanReport {
    /// One entry per rule, in catalog order.
    pub rules: Vec<RuleReport>,
    /// Space the scanned files take on disk, summed over all rules.
    pub total_bytes: u64,
}

fn describe(rule: &Rule, mode: Mode, status: Status) -> RuleReport {
    RuleReport {
        id: rule.id.to_string(),
        name: rule.name.clone(),
        tier: rule.tier.as_str(),
        mode: mode.as_str(),
        admin: rule.admin,
        status,
    }
}

fn counted(finding: &Finding) -> Status {
    let folders = finding.items.iter().filter(|i| i.identity.is_dir).count() as u64;
    let files = finding.items.len() as u64 - folders;
    let s = &finding.skips;
    Status::Scanned {
        files,
        folders,
        bytes: finding.total.0,
        skipped: SkipReport {
            links: s.links,
            cloud: s.cloud,
            system: s.system,
            too_new: s.too_new,
            unreadable: s.unreadable,
            roots_missing: s.roots_missing,
        },
    }
}

/// Scans the rules the request selects. `now` is a Windows `FILETIME`.
pub fn scan_catalog(
    catalog: &Catalog,
    env: &Environment,
    request: &ScanRequest,
    now: i64,
) -> Result<ScanReport, ScanRequestError> {
    if let Some(id) = &request.rule
        && !catalog.rules().iter().any(|r| r.id.as_str() == id)
    {
        return Err(ScanRequestError::UnknownRule(id.clone()));
    }
    // Roots in a protected place make a rule unusable here (S2); say so per rule.
    let mut bad_roots: HashMap<String, Vec<String>> = HashMap::new();
    for problem in catalog.check_roots(&env.tokens, &env.protected) {
        if let Some(rule) = problem.rule {
            bad_roots.entry(rule).or_default().push(problem.message);
        }
    }
    let mut rules = Vec::new();
    for rule in catalog.rules() {
        if request
            .rule
            .as_ref()
            .is_some_and(|id| id != rule.id.as_str())
        {
            continue;
        }
        let effective = env.settings.effective(rule);
        let status = if !rule.enabled {
            Status::Disabled {
                note: rule.note.clone(),
            }
        } else if effective.mode == Mode::Off {
            // Off is not scanned (CATALOG section 1); a damaged settings file lands here too.
            Status::Disabled {
                note: effective
                    .problem
                    .clone()
                    .unwrap_or_else(|| "Turned off in your settings.".to_string()),
            }
        } else if let Some(reasons) = bad_roots.get(rule.id.as_str()) {
            Status::Unavailable {
                reason: reasons.join("; "),
            }
        } else {
            scan_rule(rule, env, now)
        };
        rules.push(describe(rule, effective.mode, status));
    }
    let total_bytes = rules.iter().fold(0u64, |sum, r| match &r.status {
        Status::Scanned { bytes, .. } => sum.saturating_add(*bytes),
        _ => sum,
    });
    Ok(ScanReport { rules, total_bytes })
}

fn scan_rule(rule: &Rule, env: &Environment, now: i64) -> Status {
    match rule.kind {
        Kind::Paths => match Claim::of(rule, &env.tokens) {
            Ok(claim) => counted(&paths::scan(rule, &claim, now)),
            Err(e) => Status::Unavailable {
                reason: e.to_string(),
            },
        },
        Kind::Tool(_) => Status::Unavailable {
            reason: "rules that run a tool are not scanned yet".to_string(),
        },
        // Windows system storage is read by its own report (the System screen), never by the
        // file scan, and never cleaned through the file path.
        Kind::System(_) => Status::Unavailable {
            reason: "Windows system storage is shown on the System screen".to_string(),
        },
    }
}

/// Scans the embedded catalog on this PC.
pub fn scan_this_pc(request: &ScanRequest) -> Result<ScanReport, crate::EngineError> {
    let catalog = lw_catalog::embedded().map_err(crate::EngineError::Catalog)?;
    let env = Environment::detect().map_err(crate::EngineError::Environment)?;
    scan_catalog(&catalog, &env, request, now_filetime()).map_err(crate::EngineError::Request)
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
