//! Tests for the analyzer views: largest files, by type, biggest children.

use lw_testkit::TestRoot;

use crate::index::Index;
use crate::views::{
    Category, biggest_children, by_category, by_extension, category_of, extension_of, largest_files,
};
use crate::walk::{Control, Options, scan};

fn tree() -> (TestRoot, Index) {
    let root = TestRoot::new().unwrap();
    root.write("movies/big.mkv", &vec![1u8; 3_000_000]).unwrap();
    root.write("movies/small.mp4", &vec![1u8; 1_000_000])
        .unwrap();
    root.write("docs/a.PDF", &vec![1u8; 500_000]).unwrap();
    root.write("docs/b.pdf", &vec![1u8; 500_000]).unwrap();
    root.write("src/main.rs", &vec![1u8; 100_000]).unwrap();
    root.write("noext", &vec![1u8; 50_000]).unwrap();
    let path = root.path().to_string_lossy().into_owned();
    let index = scan(&path, Options { threads: 4 }, &Control::new()).unwrap();
    (root, index)
}

#[test]
fn extensions_are_lower_case_and_dots_are_handled() {
    assert_eq!(extension_of("a.TXT"), "txt");
    assert_eq!(extension_of("archive.tar.gz"), "gz");
    assert_eq!(extension_of(".gitignore"), "");
    assert_eq!(extension_of("noext"), "");
    assert_eq!(extension_of("trailing."), "");
    assert_eq!(category_of("mkv"), Category::Video);
    assert_eq!(category_of("rs"), Category::Dev);
    assert_eq!(category_of("zzz"), Category::Other);
}

#[test]
fn largest_files_are_biggest_first_with_path_tie_breaks() {
    let (_root, index) = tree();
    let top = largest_files(&index, 10, None, None);
    let names: Vec<&str> = top.iter().map(|i| index.name(*i)).collect();
    assert_eq!(&names[..4], ["big.mkv", "small.mp4", "a.PDF", "b.pdf"]);
    assert_eq!(largest_files(&index, 2, None, None).len(), 2);
    assert_eq!(largest_files(&index, 0, None, None).len(), 0);
}

#[test]
fn largest_files_can_be_filtered_by_extension_and_path() {
    let (_root, index) = tree();
    let pdfs = largest_files(&index, 10, Some("pdf"), None);
    assert_eq!(pdfs.len(), 2);
    let in_docs = largest_files(&index, 10, None, Some("\\docs\\"));
    assert_eq!(in_docs.len(), 2);
    let none = largest_files(&index, 10, Some("pdf"), Some("\\movies\\"));
    assert_eq!(none.len(), 0);
}

#[test]
fn categories_add_up_to_the_total() {
    let (_root, index) = tree();
    let rows = by_category(&index);
    let sum: u64 = rows.iter().map(|r| r.alloc).sum();
    assert_eq!(sum, index.stats().total_alloc);
    assert_eq!(rows[0].label, "Video");
    let docs = rows.iter().find(|r| r.label == "Documents").unwrap();
    assert_eq!(docs.files, 2);
    let ext = by_extension(&index, 3);
    assert_eq!(ext.len(), 3);
    assert_eq!(ext[0].label, "mkv");
    let pdf = by_extension(&index, 50)
        .into_iter()
        .find(|r| r.label == "pdf")
        .unwrap();
    assert_eq!(pdf.files, 2, "PDF and pdf are one extension");
}

#[test]
fn a_synthetic_index_has_folders_sizes_and_paths() {
    let index = Index::synthetic(
        "C:\\Users\\testuser",
        &[
            ("Videos\\a.mkv", 900, 1000),
            ("Videos\\b.mp4", 90, 100),
            ("notes.txt", 5, 8),
        ],
    );
    assert_eq!(index.stats().total_alloc, 1108);
    assert_eq!(index.stats().dirs, 2);
    let kids = biggest_children(&index, index.root());
    assert_eq!(index.name(kids[0]), "Videos");
    assert_eq!(index.path(kids[0]), "C:\\Users\\testuser\\Videos");
    assert_eq!(index.info(kids[0]).files, 2);
}

#[test]
fn children_are_ordered_by_size() {
    let (_root, index) = tree();
    let kids = biggest_children(&index, index.root());
    assert_eq!(index.name(kids[0]), "movies");
    assert_eq!(index.name(kids[1]), "docs");
}
