//! Read-only questions asked of a finished scan: the largest files, space by kind of file, and
//! a folder's biggest children.
//!
//! Why it exists: the tree, largest-files and by-type screens (`PRODUCT.md` section 4.2) and the
//! `analyze` command all need the same answers, and they must agree. Every function here is
//! deterministic: ties are broken by path, never by the order threads happened to finish in.

use std::cmp::Reverse;
use std::collections::HashMap;

use crate::index::{DIR, Index, NodeId, cmp_ignore_case};

/// Broad kinds of file, for the "by type" view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    /// Video files.
    Video,
    /// Music and other audio.
    Audio,
    /// Photos and images.
    Pictures,
    /// Office files, PDFs, text.
    Documents,
    /// Zip, 7z, rar and similar.
    Archives,
    /// ISO, VHD, VMDK and other disk images.
    DiskImages,
    /// Programs and libraries.
    Executables,
    /// Source code, build output, packages.
    Dev,
    /// Game data packs and assets.
    Games,
    /// Databases, logs, caches.
    Data,
    /// Everything else.
    Other,
}

impl Category {
    /// The name shown to people and used in JSON.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Category::Video => "Video",
            Category::Audio => "Audio",
            Category::Pictures => "Pictures",
            Category::Documents => "Documents",
            Category::Archives => "Archives",
            Category::DiskImages => "Disk images",
            Category::Executables => "Programs",
            Category::Dev => "Developer files",
            Category::Games => "Game data",
            Category::Data => "Data and logs",
            Category::Other => "Other",
        }
    }
}

/// The kind of file an extension (lower case, without the dot) belongs to.
#[must_use]
pub fn category_of(extension: &str) -> Category {
    match extension {
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" | "mpg" | "mpeg" | "ts"
        | "m2ts" => Category::Video,
        "mp3" | "flac" | "wav" | "ogg" | "m4a" | "aac" | "wma" | "opus" | "aiff" => Category::Audio,
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" | "psd"
        | "raw" | "cr2" | "nef" | "svg" | "ico" | "dds" | "tga" | "exr" => Category::Pictures,
        "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "pdf" | "txt" | "rtf" | "odt" | "md"
        | "csv" | "epub" => Category::Documents,
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "cab" | "tgz" | "lz4" => {
            Category::Archives
        }
        "iso" | "vhd" | "vhdx" | "vmdk" | "vdi" | "wim" | "esd" | "img" | "qcow2" => {
            Category::DiskImages
        }
        "exe" | "dll" | "sys" | "msi" | "msix" | "appx" | "com" | "scr" | "ocx" | "drv" | "cpl"
        | "mui" | "winmd" => Category::Executables,
        "rs" | "c" | "cpp" | "h" | "hpp" | "cs" | "java" | "py" | "js" | "jsx" | "tsx" | "go"
        | "lua" | "luau" | "rlib" | "rmeta" | "obj" | "o" | "a" | "lib" | "pdb" | "ilk"
        | "class" | "jar" | "whl" | "pyc" | "node" | "nupkg" | "wasm" | "ninja" | "cmake" => {
            Category::Dev
        }
        "pak" | "bsa" | "vpk" | "uasset" | "umap" | "wad" | "unity3d" | "assets" | "bank"
        | "fsb" | "ucas" | "utoc" | "rpf" | "bik" | "gcf" | "ytd" | "ydr" | "xnb" => {
            Category::Games
        }
        "db" | "sqlite" | "sqlite3" | "mdb" | "ldf" | "mdf" | "log" | "etl" | "dmp" | "tmp"
        | "bak" | "cache" | "dat" | "bin" | "idx" | "json" | "xml" | "evtx" => Category::Data,
        _ => Category::Other,
    }
}

/// The extension of a file name, lower case, without the dot; empty when there is none.
#[must_use]
pub fn extension_of(name: &str) -> String {
    match name.rfind('.') {
        Some(at) if at > 0 && at + 1 < name.len() => name[at + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Space used by one group of files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeRow {
    /// The group's name: a category label or an extension.
    pub label: String,
    /// Files in the group (repeated hard links excluded).
    pub files: u64,
    /// Space on disk, in bytes.
    pub alloc: u64,
}

/// A folder's children ordered by space on disk, biggest first (ties by name).
#[must_use]
pub fn biggest_children(index: &Index, folder: NodeId) -> Vec<NodeId> {
    let mut kids = index.children(folder).to_vec();
    kids.sort_by(|a, b| {
        index
            .info(*b)
            .total_alloc
            .cmp(&index.info(*a).total_alloc)
            .then_with(|| cmp_ignore_case(index.name(*a), index.name(*b)))
    });
    kids
}

/// The `n` files that take the most space on disk, biggest first (ties by path). Repeated hard
/// links, folders and links are not listed. Optionally only files whose lower-case path contains
/// `contains` (already lower case) and whose extension equals `extension`.
#[must_use]
pub fn largest_files(
    index: &Index,
    n: usize,
    extension: Option<&str>,
    contains: Option<&str>,
) -> Vec<NodeId> {
    if n == 0 {
        return Vec::new();
    }
    let mut all: Vec<(u64, NodeId)> = (1..index.nodes.len())
        .filter_map(|i| {
            let node = &index.nodes[i];
            let id = u32::try_from(i).ok()?;
            if node.flags & (DIR | crate::index::LINK | crate::index::LINK_COPY) != 0
                || node.alloc == 0
            {
                return None;
            }
            if let Some(ext) = extension
                && extension_of(index.name(id)) != ext
            {
                return None;
            }
            if let Some(needle) = contains
                && !index.path(id).to_lowercase().contains(needle)
            {
                return None;
            }
            Some((node.alloc, id))
        })
        .collect();
    if all.len() > n {
        // Keep everything at least as big as the n-th, so ties cannot depend on scan order.
        all.select_nth_unstable_by_key(n - 1, |(alloc, _)| Reverse(*alloc));
        let cut = all[n - 1].0;
        all.retain(|(alloc, _)| *alloc >= cut);
    }
    let mut paths: Vec<(u64, String, NodeId)> = all
        .into_iter()
        .map(|(alloc, id)| (alloc, index.path(id), id))
        .collect();
    paths.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| cmp_ignore_case(&a.1, &b.1)));
    paths.truncate(n);
    paths.into_iter().map(|(_, _, id)| id).collect()
}

/// Space by category, biggest first (ties by label). Only files are counted, and repeated hard
/// links are left out, so the rows add up to the scan's total (folders hold no data of their own).
#[must_use]
pub fn by_category(index: &Index) -> Vec<TypeRow> {
    let mut sums: HashMap<Category, (u64, u64)> = HashMap::new();
    for (id, node) in index.nodes.iter().enumerate().skip(1) {
        if node.flags & (DIR | crate::index::LINK_COPY) != 0 {
            continue;
        }
        let Ok(id) = u32::try_from(id) else { continue };
        let category = category_of(&extension_of(index.name(id)));
        let entry = sums.entry(category).or_default();
        entry.0 += 1;
        entry.1 += node.alloc;
    }
    let mut rows: Vec<TypeRow> = sums
        .into_iter()
        .map(|(c, (files, alloc))| TypeRow {
            label: c.label().to_string(),
            files,
            alloc,
        })
        .collect();
    rows.sort_by(|a, b| b.alloc.cmp(&a.alloc).then_with(|| a.label.cmp(&b.label)));
    rows
}

/// Space by extension, biggest first (ties by extension). Files with no extension are grouped
/// under an empty label.
#[must_use]
pub fn by_extension(index: &Index, limit: usize) -> Vec<TypeRow> {
    let mut sums: HashMap<String, (u64, u64)> = HashMap::new();
    for (id, node) in index.nodes.iter().enumerate().skip(1) {
        if node.flags & (DIR | crate::index::LINK_COPY) != 0 {
            continue;
        }
        let Ok(id) = u32::try_from(id) else { continue };
        let entry = sums.entry(extension_of(index.name(id))).or_default();
        entry.0 += 1;
        entry.1 += node.alloc;
    }
    let mut rows: Vec<TypeRow> = sums
        .into_iter()
        .map(|(label, (files, alloc))| TypeRow {
            label,
            files,
            alloc,
        })
        .collect();
    rows.sort_by(|a, b| b.alloc.cmp(&a.alloc).then_with(|| a.label.cmp(&b.label)));
    rows.truncate(limit);
    rows
}
