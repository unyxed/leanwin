//! Paths inside another user's profile, handled without trusting the user.
//!
//! Why it exists: the administrator copy of LeanWin works for an ordinary user, in a folder tree
//! that user can change. If it followed a junction or link the user planted there, it would read or
//! write wherever the user pointed it, with administrator rights. So everything it does in that
//! tree goes through here: the path must lie inside the profile, and no folder or file on the way
//! may be a link (S4/S5 in spirit; the journal and the settings file are the two uses).

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path};

/// The parts of `path` below `base`, comparing names the way Windows does (case-insensitively).
/// `None` when `path` is not inside `base`, or has a `.` or `..` part.
pub(crate) fn below(base: &Path, path: &Path) -> Option<Vec<OsString>> {
    let fold = |c: &Component<'_>| c.as_os_str().to_string_lossy().to_lowercase();
    let base_parts: Vec<Component<'_>> = base.components().collect();
    let path_parts: Vec<Component<'_>> = path.components().collect();
    if path_parts.len() < base_parts.len() {
        return None;
    }
    if !base_parts
        .iter()
        .zip(&path_parts)
        .all(|(a, b)| fold(a) == fold(b))
    {
        return None;
    }
    path_parts[base_parts.len()..]
        .iter()
        .map(|c| match c {
            Component::Normal(name) => Some((*name).to_os_string()),
            _ => None,
        })
        .collect()
}

/// True for a symbolic link, a junction or any other reparse point.
pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    meta.file_type().is_symlink() || meta.file_attributes() & REPARSE_POINT != 0
}

fn refuse(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why.to_string())
}

/// Reads a small text file below `profile`. `Ok(None)` when it does not exist. Refused when the
/// path is not inside the profile, when any folder on the way or the file itself is a link, when
/// it is not a plain file, when it is larger than `max_bytes`, or when it is not valid text.
pub fn read_file_in_profile(
    profile: &Path,
    file: &Path,
    max_bytes: u64,
) -> io::Result<Option<String>> {
    let rest = below(profile, file)
        .filter(|rest| !rest.is_empty())
        .ok_or_else(|| refuse("the file is not inside the user's profile"))?;
    let mut current = profile.to_path_buf();
    let last = rest.len() - 1;
    for (index, part) in rest.iter().enumerate() {
        current.push(part);
        let meta = match fs::symlink_metadata(&current) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if is_link(&meta) {
            return Err(refuse("a link is on the way to the file"));
        }
        let right_kind = if index == last {
            meta.is_file()
        } else {
            meta.is_dir()
        };
        if !right_kind {
            return Err(refuse("something unexpected is on the way to the file"));
        }
    }
    let mut bytes = Vec::new();
    fs::File::open(&current)?
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(refuse("the file is too large"));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| refuse("the file is not text"))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn profile() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::Builder::new()
            .prefix("leanwin-it-")
            .tempdir()
            .unwrap();
        let p = dir.path().join("user");
        fs::create_dir(&p).unwrap();
        (dir, p)
    }

    fn settings_path(p: &Path) -> PathBuf {
        p.join("AppData")
            .join("Roaming")
            .join("LeanWin")
            .join("config.toml")
    }

    #[test]
    fn a_plain_file_is_read_and_a_missing_one_is_none() {
        let (_d, p) = profile();
        let file = settings_path(&p);
        assert_eq!(read_file_in_profile(&p, &file, 1000).unwrap(), None);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "version = 1\n").unwrap();
        assert_eq!(
            read_file_in_profile(&p, &file, 1000).unwrap().as_deref(),
            Some("version = 1\n")
        );
    }

    #[test]
    fn a_file_outside_the_profile_is_refused() {
        let (d, p) = profile();
        let other = d.path().join("admin.toml");
        fs::write(&other, "x").unwrap();
        for bad in [other, p.join("..").join("admin.toml"), p.clone()] {
            assert!(read_file_in_profile(&p, &bad, 1000).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_link_on_the_way_is_refused_and_nothing_behind_it_is_read() {
        let (d, p) = profile();
        let secret = d.path().join("secret");
        fs::create_dir(&secret).unwrap();
        fs::write(secret.join("config.toml"), "version = 1\n").unwrap();
        fs::create_dir_all(p.join("AppData")).unwrap();
        lw_testkit::junction(&p.join("AppData").join("Roaming"), &secret).unwrap();
        let file = p.join("AppData").join("Roaming").join("config.toml");
        assert!(read_file_in_profile(&p, &file, 1000).is_err());
    }

    #[test]
    fn a_folder_instead_of_a_file_and_odd_content_are_refused() {
        let (_d, p) = profile();
        let file = settings_path(&p);
        fs::create_dir_all(&file).unwrap();
        assert!(read_file_in_profile(&p, &file, 1000).is_err());
        fs::remove_dir(&file).unwrap();
        fs::write(&file, vec![0xff, 0xfe, 0x00]).unwrap();
        assert!(read_file_in_profile(&p, &file, 1000).is_err());
        fs::write(&file, "x".repeat(2000)).unwrap();
        assert!(read_file_in_profile(&p, &file, 1000).is_err());
        assert!(read_file_in_profile(&p, &file, 2000).is_ok());
    }
}
