//! Keeps the sandbox seed list (`tools/sandbox/seeds.json`) in step with the catalog.
//!
//! Why it exists: the sandbox end-to-end run plants files for every enabled rule and checks that
//! exactly those go. If a rule is added without a seed, or a seed names a path the rule does not
//! claim (or one that some rule claims although it must be kept), the sandbox would pass or fail
//! for the wrong reason. This test makes `cargo xtask check` catch it long before the sandbox.

use std::collections::BTreeSet;

use lw_safety::{CanonicalPath, Patterns, canonicalize, claims};
use serde::Deserialize;

use super::*;

const SEEDS: &str = include_str!("../../../tools/sandbox/seeds.json");

#[derive(Deserialize)]
struct SeedFile {
    schema: u32,
    seeds: Vec<Seed>,
}

#[derive(Deserialize)]
struct Seed {
    rule: String,
    root: String,
    age_hours: u32,
    files: Vec<String>,
    fresh: Vec<String>,
    keep: Vec<String>,
}

fn tokens() -> Tokens {
    Tokens::new()
        .with("LOCALAPPDATA", "C:\\Users\\testuser\\AppData\\Local")
        .with("APPDATA", "C:\\Users\\testuser\\AppData\\Roaming")
        .with("LOCALLOW", "C:\\Users\\testuser\\AppData\\LocalLow")
        .with("USERPROFILE", "C:\\Users\\testuser")
        .with("PROGRAMDATA", "C:\\ProgramData")
        .with("SYSTEMROOT", "C:\\Windows")
        .with("SYSTEMDRIVE", "C:")
}

struct Claim {
    roots: Vec<CanonicalPath>,
    include: Patterns,
    exclude: Patterns,
}

impl Claim {
    fn of(rule: &Rule, tokens: &Tokens) -> Claim {
        Claim {
            roots: rule
                .roots
                .iter()
                // Folders only administrators may look at cannot be resolved here; those rules
                // are disabled and have no seeds, so they claim nothing in this test.
                .filter_map(|r| canonicalize(&tokens.expand(r).unwrap()).ok())
                .collect(),
            include: Patterns::new(&rule.include).unwrap(),
            exclude: Patterns::new(&rule.exclude).unwrap(),
        }
    }

    fn claims(&self, path: &str) -> bool {
        claims(
            &self.roots,
            &self.include,
            &self.exclude,
            &canonicalize(path).unwrap(),
        )
    }
}

fn seeds() -> Vec<Seed> {
    let file: SeedFile = serde_json::from_str(SEEDS).unwrap();
    assert_eq!(file.schema, 1);
    file.seeds
}

#[test]
fn every_enabled_rule_has_exactly_one_seed_and_nothing_else_does() {
    let catalog = embedded().unwrap();
    let enabled: BTreeSet<&str> = catalog
        .rules()
        .iter()
        .filter(|r| r.enabled)
        .map(|r| r.id.as_str())
        .collect();
    let seeded: Vec<String> = seeds().into_iter().map(|s| s.rule).collect();
    let unique: BTreeSet<&str> = seeded.iter().map(String::as_str).collect();
    assert_eq!(unique.len(), seeded.len(), "a rule is seeded twice");
    assert_eq!(unique, enabled, "seeds and enabled rules differ");
}

#[test]
fn seeded_files_are_claimed_by_their_rule_and_old_enough() {
    let catalog = embedded().unwrap();
    let tokens = tokens();
    for seed in seeds() {
        let rule = catalog
            .rules()
            .iter()
            .find(|r| r.id.as_str() == seed.rule)
            .unwrap();
        assert!(
            rule.roots
                .iter()
                .any(|r| r.eq_ignore_ascii_case(&seed.root)),
            "{}: root {} is not one of the rule's roots",
            seed.rule,
            seed.root
        );
        assert!(!seed.files.is_empty(), "{}: nothing is seeded", seed.rule);
        assert!(
            seed.age_hours > rule.min_age_hours,
            "{}: seeds must be older than the rule's minimum age",
            seed.rule
        );
        let claim = Claim::of(rule, &tokens);
        let root = tokens.expand(&seed.root).unwrap();
        for file in seed.files.iter().chain(&seed.fresh) {
            let path = format!("{root}\\{file}");
            assert!(claim.claims(&path), "{}: {path} is not claimed", seed.rule);
        }
        assert!(
            seed.fresh.is_empty() || rule.min_age_hours > 0,
            "{}: `fresh` only makes sense for a rule with a minimum age",
            seed.rule
        );
    }
}

#[test]
fn kept_files_are_claimed_by_no_rule_at_all() {
    let catalog = embedded().unwrap();
    let tokens = tokens();
    let claimants: Vec<(String, Claim)> = catalog
        .rules()
        .iter()
        .map(|r| (r.id.to_string(), Claim::of(r, &tokens)))
        .collect();
    for seed in seeds() {
        for kept in &seed.keep {
            let path = tokens.expand(kept).unwrap();
            for (id, claim) in &claimants {
                assert!(
                    !claim.claims(&path),
                    "{path} is meant to be kept (seed of {}) but rule {id} claims it",
                    seed.rule
                );
            }
        }
    }
}
