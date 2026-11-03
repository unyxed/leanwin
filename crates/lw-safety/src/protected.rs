//! The hard-coded protected list (docs/SAFETY.md section 3, invariant S2).
//!
//! Why it exists: it is the second line of defense behind the allowlist (S1). It is code, not
//! data: no config file, flag, rule or user choice can remove an entry. Users can only *add*
//! protection (exclusions). Every entry has an id so tests can prove which entry fired.
//!
//! Shape of a decision: [`ProtectedList::check`] finds every entry whose region contains the
//! path. The path is allowed only if each of those entries has a carve-out naming the requesting
//! rule (for example `windows.temp` may touch `%SystemRoot%\Temp`) or, for user-data entries, the
//! request comes from a user-approved review feature. Otherwise the first uncarved entry is
//! returned as the reason for the refusal.
//!
//! Profile entries apply to **every** profile under the users folder, not only the target user's,
//! so a bug elsewhere can never turn another user's credentials into a cleanup target.

use lw_core::RuleId;
use lw_win::text::fold_upper;

use crate::canonical::{CanonError, CanonicalPath};

/// Who is asking to touch a path.
#[derive(Debug, Clone, Copy)]
pub enum Origin<'a> {
    /// A catalog rule (or a feature that identifies itself by a rule id, such as `leftovers.*`).
    Rule(&'a RuleId),
    /// A review feature acting on an item the user approved one by one (analyzer, duplicates).
    UserReview,
}

/// The system folders the list is built around, already resolved and canonical.
#[derive(Debug, Clone)]
pub struct SystemLayout {
    /// `%SystemRoot%`, for example `C:\Windows`.
    pub system_root: CanonicalPath,
    /// Every Program Files folder (64-bit, 32-bit, and the native one when different).
    pub program_files: Vec<CanonicalPath>,
    /// `%ProgramData%`.
    pub program_data: CanonicalPath,
    /// The folder that holds profiles, for example `C:\Users`.
    pub users_root: CanonicalPath,
}

/// Extra protected roots that depend on the machine and the user.
#[derive(Debug, Clone, Default)]
pub struct ExtraProtected {
    /// Relocated Known Folders (Documents on `D:`), OneDrive roots and similar. Review features
    /// may touch files here; rules never.
    pub user_data_folders: Vec<CanonicalPath>,
    /// LeanWin's own quarantine roots, journals and config. Nobody may touch these as targets.
    pub leanwin_roots: Vec<CanonicalPath>,
    /// Folders the user added under Settings, Exclusions. Nobody may touch these.
    pub exclusions: Vec<CanonicalPath>,
}

/// Which rules may touch a carved-out region.
#[derive(Debug, Clone, Copy)]
enum RuleSel {
    Id(&'static str),
    Prefix(&'static str),
}

impl RuleSel {
    fn matches(self, rule: &RuleId) -> bool {
        match self {
            RuleSel::Id(id) => rule.as_str() == id,
            RuleSel::Prefix(prefix) => rule.as_str().starts_with(prefix),
        }
    }
}

/// A part of the filesystem, described in folded names.
#[derive(Debug, Clone)]
enum Region {
    /// This exact path only.
    Exact(CanonicalPath),
    /// This path and everything below it.
    Subtree(CanonicalPath),
    /// Everything strictly below this folder (not the folder itself).
    Below(CanonicalPath),
    /// Files directly inside `dir` whose name starts with `prefix` (folded) and, when `exts` is
    /// not empty, ends with one of the folded extensions.
    DirectChildren {
        dir: CanonicalPath,
        prefix: String,
        exts: Vec<String>,
    },
    /// Files below `dir` (any depth) whose name ends with the folded extension.
    SubtreeWithExt { dir: CanonicalPath, ext: String },
    /// Every volume root, such as `C:\`.
    VolumeRoot,
    /// A named folder or file at the root of any volume, and everything below it.
    RootChild(String),
    /// A folder with this folded name anywhere, and everything below it.
    AnyComponent(String),
    /// A path ending in these folded names (consecutive, last = the file).
    EndsWith(Vec<String>),
    /// A file whose folded name ends with this folded extension, anywhere.
    Extension(String),
    /// A file whose folded name starts with this folded prefix, anywhere.
    NamePrefix(String),
    /// Every direct child of `users_root` (each profile root), exactly.
    ProfileRoots(CanonicalPath),
    /// `rel` below any profile of `users_root`, and everything below it.
    UnderAnyProfile {
        users_root: CanonicalPath,
        rel: Vec<String>,
        /// When true the folder `rel` itself is not part of the region, only what is inside it.
        strict: bool,
    },
    /// A child of any profile whose folded name starts with `prefix` (such as `ONEDRIVE`), and
    /// everything below it.
    ProfileChildPrefix {
        users_root: CanonicalPath,
        prefix: String,
    },
    /// Files directly inside `rel` below any profile whose name starts with `prefix`.
    UnderAnyProfileFiles {
        users_root: CanonicalPath,
        rel: Vec<String>,
        prefix: String,
    },
}

fn starts_with_keys(path: &[String], prefix: &[String]) -> bool {
    path.len() >= prefix.len() && path[..prefix.len()] == *prefix
}

impl Region {
    fn contains(&self, p: &CanonicalPath) -> bool {
        let keys = p.keys();
        match self {
            Region::Exact(e) => p == e,
            Region::Subtree(s) => p.starts_with(s),
            Region::Below(s) => p.starts_with(s) && p.depth() > s.depth(),
            Region::DirectChildren { dir, prefix, exts } => {
                p.depth() == dir.depth() + 1
                    && p.starts_with(dir)
                    && keys.last().is_some_and(|name| {
                        name.starts_with(prefix.as_str())
                            && (exts.is_empty() || exts.iter().any(|e| name.ends_with(e.as_str())))
                    })
            }
            Region::SubtreeWithExt { dir, ext } => {
                p.starts_with(dir)
                    && p.depth() > dir.depth()
                    && keys.last().is_some_and(|n| n.ends_with(ext.as_str()))
            }
            Region::VolumeRoot => p.is_root(),
            Region::RootChild(name) => keys.first() == Some(name),
            Region::AnyComponent(name) => keys.iter().any(|k| k == name),
            Region::EndsWith(tail) => {
                keys.len() >= tail.len() && keys[keys.len() - tail.len()..] == *tail
            }
            Region::Extension(ext) => keys.last().is_some_and(|n| n.ends_with(ext.as_str())),
            Region::NamePrefix(prefix) => {
                keys.last().is_some_and(|n| n.starts_with(prefix.as_str()))
            }
            Region::ProfileRoots(users) => p.depth() == users.depth() + 1 && p.starts_with(users),
            Region::UnderAnyProfile {
                users_root,
                rel,
                strict,
            } => {
                let u = users_root.depth();
                p.starts_with(users_root)
                    && p.depth() >= u + 1 + rel.len() + usize::from(*strict)
                    && starts_with_keys(&keys[u + 1..], rel)
            }
            Region::ProfileChildPrefix { users_root, prefix } => {
                let u = users_root.depth();
                p.starts_with(users_root)
                    && p.depth() > u + 1
                    && keys[u + 1].starts_with(prefix.as_str())
            }
            Region::UnderAnyProfileFiles {
                users_root,
                rel,
                prefix,
            } => {
                let u = users_root.depth();
                p.starts_with(users_root)
                    && p.depth() == u + 1 + rel.len() + 1
                    && starts_with_keys(&keys[u + 1..], rel)
                    && keys.last().is_some_and(|n| n.starts_with(prefix.as_str()))
            }
        }
    }
}

#[derive(Debug, Clone)]
struct CarveOut {
    region: Region,
    rules: Vec<RuleSel>,
}

#[derive(Debug, Clone)]
struct Entry {
    id: &'static str,
    region: Region,
    carve_outs: Vec<CarveOut>,
    /// User-approved review features may touch this region (S13).
    review_ok: bool,
}

/// An entry that refuses a path. `id` names the entry for logs and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtectedHit {
    /// Stable id of the entry that fired, such as `system-root`.
    pub id: &'static str,
}

/// The compiled protected list.
#[derive(Debug, Clone)]
pub struct ProtectedList {
    entries: Vec<Entry>,
}

impl ProtectedList {
    /// Builds the list for this machine. Fails (and the caller must refuse everything) if the
    /// operating system cannot fold a name.
    pub fn new(system: &SystemLayout, extra: &ExtraProtected) -> Result<ProtectedList, CanonError> {
        let mut b = Builder::default();
        Self::root_entries(&mut b)?;
        Self::system_root_entries(&mut b, system)?;
        Self::install_entries(&mut b, system)?;
        Self::profile_entries(&mut b, system)?;
        Self::user_data_entries(&mut b, system, extra)?;
        Self::misc_entries(&mut b, extra)?;
        Ok(ProtectedList { entries: b.entries })
    }

    /// Volume roots and well-known root children, on every volume to be safe.
    fn root_entries(b: &mut Builder) -> Result<(), CanonError> {
        // Volume roots and the well-known root children (any volume, to be safe).
        b.entry("volume-root", Region::VolumeRoot);
        for (id, name) in [
            ("system-volume-information", "System Volume Information"),
            ("recycle-bin", "$Recycle.Bin"),
            ("recovery", "Recovery"),
            ("boot", "Boot"),
            ("efi", "EFI"),
            ("winre-agent", "$WinREAgent"),
            ("sysreset", "$SysReset"),
            ("pagefile", "pagefile.sys"),
            ("swapfile", "swapfile.sys"),
            ("hiberfil", "hiberfil.sys"),
            ("bootmgr", "bootmgr"),
            ("bootnxt", "BOOTNXT"),
        ] {
            b.entry(id, Region::RootChild(fold_upper(name)?));
        }

        Ok(())
    }

    /// `%SystemRoot%` with the exact carve-outs from SAFETY section 3.
    fn system_root_entries(b: &mut Builder, system: &SystemLayout) -> Result<(), CanonError> {
        let sr = &system.system_root;
        let child = |name: &str| -> Result<CanonicalPath, CanonError> { b_child(sr, &[name]) };
        let system_root_carves = vec![
            carve(
                Region::Subtree(child("Temp")?),
                &[RuleSel::Id("windows.temp")],
            ),
            carve(
                Region::Subtree(b_child(sr, &["SoftwareDistribution", "Download"])?),
                &[RuleSel::Id("windows.update-download")],
            ),
            carve(
                Region::Subtree(child("Minidump")?),
                &[RuleSel::Id("crash.minidump")],
            ),
            carve(
                Region::Exact(child("MEMORY.DMP")?),
                &[RuleSel::Id("crash.kernel")],
            ),
            carve(
                Region::SubtreeWithExt {
                    dir: child("LiveKernelReports")?,
                    ext: fold_upper(".dmp")?,
                },
                &[RuleSel::Id("crash.livekernel")],
            ),
            carve(
                Region::DirectChildren {
                    dir: b_child(sr, &["Logs", "CBS"])?,
                    prefix: fold_upper("CbsPersist_")?,
                    exts: vec![fold_upper(".cab")?, fold_upper(".log")?],
                },
                &[RuleSel::Id("windows.cbs-old-logs")],
            ),
            carve(
                Region::DirectChildren {
                    dir: child("Installer")?,
                    prefix: String::new(),
                    exts: vec![fold_upper(".msi")?, fold_upper(".msp")?],
                },
                &[RuleSel::Id("system.installer-orphans")],
            ),
        ];
        b.entry_with(
            "system-root",
            Region::Subtree(sr.clone()),
            system_root_carves,
            false,
        );

        Ok(())
    }

    /// Program Files and ProgramData.
    fn install_entries(b: &mut Builder, system: &SystemLayout) -> Result<(), CanonError> {
        // Program Files: only the leftovers feature, and only below the folder itself.
        for pf in &system.program_files {
            b.entry_with(
                "program-files",
                Region::Subtree(pf.clone()),
                vec![carve(
                    Region::Below(pf.clone()),
                    &[RuleSel::Prefix("leftovers.")],
                )],
                false,
            );
        }

        // ProgramData: rule carve-outs for known cache folders, leftovers for direct children.
        let pd = &system.program_data;
        // The error-report folders are carved out of both the ProgramData entry and the
        // Microsoft entry below it, so both must name them.
        let wer = ["ReportArchive", "ReportQueue", "Temp"]
            .iter()
            .map(|n| {
                Ok(carve(
                    Region::Subtree(b_child(pd, &["Microsoft", "Windows", "WER", n])?),
                    &[RuleSel::Id("windows.wer-machine")],
                ))
            })
            .collect::<Result<Vec<_>, CanonError>>()?;
        let mut program_data_carves = vec![
            carve(Region::Below(pd.clone()), &[RuleSel::Prefix("leftovers.")]),
            carve(
                Region::Subtree(b_child(pd, &["NVIDIA Corporation", "Downloader"])?),
                &[RuleSel::Id("versions.nvidia-installer")],
            ),
        ];
        program_data_carves.extend(wer.iter().cloned());
        b.entry_with(
            "program-data",
            Region::Subtree(pd.clone()),
            program_data_carves,
            false,
        );
        b.entry_with(
            "program-data-microsoft",
            Region::Subtree(b_child(pd, &["Microsoft"])?),
            wer,
            false,
        );
        // Installer cache for repair/uninstall: report-only, nobody may touch it, not even the
        // leftovers feature (which the ProgramData entry would otherwise let in).
        b.entry(
            "package-cache",
            Region::Subtree(b_child(pd, &["Package Cache"])?),
        );

        Ok(())
    }

    /// Users folder, shared profiles, and protected places inside any profile.
    fn profile_entries(b: &mut Builder, system: &SystemLayout) -> Result<(), CanonError> {
        let users = &system.users_root;
        // The users folder, profile roots and the shared profiles.
        b.entry("users-folder", Region::Exact(users.clone()));
        b.entry("profile-root", Region::ProfileRoots(users.clone()));
        for (id, name) in [
            ("default-profile", "Default"),
            ("public-profile", "Public"),
            ("all-users", "All Users"),
        ] {
            b.entry(id, Region::Subtree(b_child(users, &[name])?));
        }

        // Inside any profile.
        for (id, rel) in [
            (
                "profile-credentials-roaming",
                &["AppData", "Roaming", "Microsoft", "Credentials"][..],
            ),
            (
                "profile-credentials-local",
                &["AppData", "Local", "Microsoft", "Credentials"],
            ),
            (
                "profile-dpapi",
                &["AppData", "Roaming", "Microsoft", "Protect"],
            ),
            (
                "profile-crypto",
                &["AppData", "Roaming", "Microsoft", "Crypto"],
            ),
            ("profile-vault", &["AppData", "Local", "Microsoft", "Vault"]),
            (
                "profile-windowsapps",
                &["AppData", "Local", "Microsoft", "WindowsApps"],
            ),
        ] {
            b.entry(id, under_any_profile(users, rel)?);
        }
        // Start Menu and Packages: leftovers may touch broken shortcuts / orphan package folders.
        for (id, rel) in [
            (
                "profile-start-menu",
                &["AppData", "Roaming", "Microsoft", "Windows", "Start Menu"][..],
            ),
            ("profile-packages", &["AppData", "Local", "Packages"]),
        ] {
            b.entry_with(
                id,
                under_any_profile(users, rel)?,
                vec![carve(
                    inside_any_profile(users, rel)?,
                    &[RuleSel::Prefix("leftovers.")],
                )],
                false,
            );
        }
        b.entry(
            "profile-usrclass",
            Region::UnderAnyProfileFiles {
                users_root: users.clone(),
                rel: ["AppData", "Local", "Microsoft", "Windows"]
                    .iter()
                    .map(|s| fold_upper(s))
                    .collect::<Result<_, _>>()?,
                prefix: fold_upper("UsrClass.dat")?,
            },
        );
        b.entry("registry-hive", Region::NamePrefix(fold_upper("NTUSER.")?));

        Ok(())
    }

    /// User data (S13): rules never, user-approved review features yes.
    fn user_data_entries(
        b: &mut Builder,
        system: &SystemLayout,
        extra: &ExtraProtected,
    ) -> Result<(), CanonError> {
        let users = &system.users_root;
        // User data (S13): rules never, user-approved review features yes.
        for (id, name) in [
            ("user-documents", "Documents"),
            ("user-desktop", "Desktop"),
            ("user-pictures", "Pictures"),
            ("user-videos", "Videos"),
            ("user-music", "Music"),
            ("user-downloads", "Downloads"),
            ("user-saved-games", "Saved Games"),
        ] {
            b.review_entry(id, under_any_profile(users, &[name])?);
        }
        b.review_entry(
            "user-onedrive",
            Region::ProfileChildPrefix {
                users_root: users.clone(),
                prefix: fold_upper("OneDrive")?,
            },
        );
        for folder in &extra.user_data_folders {
            b.review_entry("user-data-folder", Region::Subtree(folder.clone()));
        }

        Ok(())
    }

    /// Secrets, virtual disks, LeanWin's own folders and the user's exclusions.
    fn misc_entries(b: &mut Builder, extra: &ExtraProtected) -> Result<(), CanonError> {
        // Secrets and virtual disks, anywhere.
        for name in [".git", ".ssh", ".gnupg", ".aws", ".azure", ".kube"] {
            b.entry("secret-folder", Region::AnyComponent(fold_upper(name)?));
        }
        b.entry(
            "docker-config",
            Region::EndsWith(vec![fold_upper(".docker")?, fold_upper("config.json")?]),
        );
        b.entry("password-vault", Region::Extension(fold_upper(".kdbx")?));
        b.entry("virtual-disk", Region::Extension(fold_upper(".vhdx")?));
        b.entry("virtual-disk", Region::Extension(fold_upper(".vhd")?));

        // LeanWin's own folders and the user's exclusions.
        for root in &extra.leanwin_roots {
            b.entry("leanwin-own-folder", Region::Subtree(root.clone()));
        }
        for root in &extra.exclusions {
            b.entry("user-exclusion", Region::Subtree(root.clone()));
        }

        Ok(())
    }

    /// `Ok(())` when `origin` may touch `path`; otherwise the entry that refuses it.
    pub fn check(&self, path: &CanonicalPath, origin: Origin<'_>) -> Result<(), ProtectedHit> {
        match self.refusing_ids(path, origin).first() {
            Some(id) => Err(ProtectedHit { id }),
            None => Ok(()),
        }
    }

    /// Like [`ProtectedList::check`], for a path given as text. It never produces a
    /// [`CanonicalPath`] for the caller, so it cannot be used to forge one. Meant for showing a
    /// lock next to a path the scanner already read from the disk; it is not an authorization.
    /// `None` means "not protected, or the text is not a usable path".
    #[must_use]
    pub fn check_text(&self, text: &str, origin: Origin<'_>) -> Option<ProtectedHit> {
        let lexical = crate::path::LexicalPath::parse(text).ok()?;
        let path = CanonicalPath::from_lexical(&lexical).ok()?;
        self.check(&path, origin).err()
    }

    /// Ids of every entry that refuses `path` for `origin`, in list order.
    fn refusing_ids(&self, path: &CanonicalPath, origin: Origin<'_>) -> Vec<&'static str> {
        self.entries
            .iter()
            .filter(|entry| entry.region.contains(path))
            .filter(|entry| {
                let carved = match origin {
                    Origin::Rule(rule) => entry.carve_outs.iter().any(|c| {
                        c.region.contains(path) && c.rules.iter().any(|r| r.matches(rule))
                    }),
                    Origin::UserReview => entry.review_ok,
                };
                !carved
            })
            .map(|entry| entry.id)
            .collect()
    }

    /// Number of entries, for tests that make sure none were silently dropped.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the list has no entries (never the case for a built list).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Default)]
struct Builder {
    entries: Vec<Entry>,
}

impl Builder {
    fn entry(&mut self, id: &'static str, region: Region) {
        self.entry_with(id, region, Vec::new(), false);
    }

    fn review_entry(&mut self, id: &'static str, region: Region) {
        self.entry_with(id, region, Vec::new(), true);
    }

    fn entry_with(
        &mut self,
        id: &'static str,
        region: Region,
        carve_outs: Vec<CarveOut>,
        review_ok: bool,
    ) {
        self.entries.push(Entry {
            id,
            region,
            carve_outs,
            review_ok,
        });
    }
}

fn carve(region: Region, rules: &[RuleSel]) -> CarveOut {
    CarveOut {
        region,
        rules: rules.to_vec(),
    }
}

/// `rel` below any profile of `users`, as a region.
fn under_any_profile(users: &CanonicalPath, rel: &[&str]) -> Result<Region, CanonError> {
    profile_region(users, rel, false)
}

/// Like [`under_any_profile`] but without the folder `rel` itself, only what is inside it.
fn inside_any_profile(users: &CanonicalPath, rel: &[&str]) -> Result<Region, CanonError> {
    profile_region(users, rel, true)
}

fn profile_region(users: &CanonicalPath, rel: &[&str], strict: bool) -> Result<Region, CanonError> {
    Ok(Region::UnderAnyProfile {
        users_root: users.clone(),
        rel: rel
            .iter()
            .map(|s| fold_upper(s))
            .collect::<Result<_, _>>()?,
        strict,
    })
}

/// `base` with more names appended, folded for comparison.
fn b_child(base: &CanonicalPath, names: &[&str]) -> Result<CanonicalPath, CanonError> {
    let mut text = base.to_string();
    for n in names {
        if !text.ends_with('\\') {
            text.push('\\');
        }
        text.push_str(n);
    }
    CanonicalPath::from_lexical(&crate::path::LexicalPath::parse(&text)?)
}

#[cfg(test)]
#[path = "protected_tests.rs"]
mod tests;
