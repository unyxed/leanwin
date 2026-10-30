//! Turns raw catalog text into a checked catalog, and checks its roots against the protected list.
//!
//! Why it exists: a rule that fails validation is a build failure, not a runtime warning
//! (docs/CATALOG.md). The per-rule checks live in `check`; this module reads the files, rejects
//! duplicate ids across files, and does the one check that needs the machine: S2/S13, roots
//! never sit in protected places. All problems are collected so one run shows everything wrong.

use std::collections::HashSet;
use std::fmt;

use lw_core::RuleId;
use lw_safety::{Origin, ProtectedList, canonicalize};

use crate::check::check_rule;
use crate::rule::Rule;
use crate::schema::RawFile;
use crate::tokens::Tokens;

/// One thing wrong with the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The catalog file the problem is in.
    pub source: String,
    /// The rule it concerns, when there is one.
    pub rule: Option<String>,
    /// What is wrong, in plain words.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.rule {
            Some(rule) => write!(f, "{} [{rule}]: {}", self.source, self.message),
            None => write!(f, "{}: {}", self.source, self.message),
        }
    }
}

/// All rules of the catalog, validated.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    rules: Vec<Rule>,
}

impl Catalog {
    /// Parses and validates catalog files given as `(file name, text)`. Returns every problem
    /// found, or a catalog in which each rule passed every syntactic check.
    pub fn parse(sources: &[(&str, &str)]) -> Result<Catalog, Vec<Problem>> {
        let mut problems = Vec::new();
        let mut rules: Vec<Rule> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (source, text) in sources {
            let file: RawFile = match toml::from_str(text) {
                Ok(file) => file,
                Err(e) => {
                    problems.push(Problem {
                        source: (*source).to_string(),
                        rule: None,
                        message: format!("not a valid catalog file: {}", e.message()),
                    });
                    continue;
                }
            };
            for raw in file.rules {
                let id = raw.id.clone();
                if !seen.insert(id.clone()) {
                    problems.push(problem(source, &id, "this id is used twice".to_string()));
                    continue;
                }
                match check_rule(raw) {
                    Ok(rule) => rules.push(rule),
                    Err(messages) => {
                        problems.extend(messages.into_iter().map(|m| problem(source, &id, m)));
                    }
                }
            }
        }
        if problems.is_empty() {
            Ok(Catalog { rules })
        } else {
            Err(problems)
        }
    }

    /// Every rule, in file order.
    #[must_use]
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// The rule with this id.
    #[must_use]
    pub fn get(&self, id: &RuleId) -> Option<&Rule> {
        self.rules.iter().find(|r| &r.id == id)
    }

    /// Checks that no root of any rule lies in a protected place for that rule (S2, S13), after
    /// expanding tokens for one target user. A root that cannot be expanded or resolved is a
    /// problem too (S7).
    #[must_use]
    pub fn check_roots(&self, tokens: &Tokens, protected: &ProtectedList) -> Vec<Problem> {
        let mut problems = Vec::new();
        for rule in &self.rules {
            for root in &rule.roots {
                let fail = |m: String| problem("catalog", rule.id.as_str(), m);
                let expanded = match tokens.expand(root) {
                    Ok(text) => text,
                    Err(e) => {
                        problems.push(fail(e.to_string()));
                        continue;
                    }
                };
                let path = match canonicalize(&expanded) {
                    Ok(path) => path,
                    Err(e) => {
                        problems.push(fail(format!("root `{root}` cannot be resolved: {e}")));
                        continue;
                    }
                };
                if let Err(hit) = protected.check(&path, Origin::Rule(&rule.id)) {
                    problems.push(fail(format!(
                        "root `{root}` is inside the protected place `{}`",
                        hit.id
                    )));
                }
            }
        }
        problems
    }
}

fn problem(source: &str, rule: &str, message: String) -> Problem {
    Problem {
        source: source.to_string(),
        rule: Some(rule.to_string()),
        message,
    }
}

#[cfg(test)]
#[path = "validate_tests.rs"]
mod tests;
