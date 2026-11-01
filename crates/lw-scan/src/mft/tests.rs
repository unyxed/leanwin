//! Tests for the MFT reader on a made-up in-memory volume built from hand-written records.
//! The real-disk check (against the walker, on test volumes) is `cargo xtask fixtures` + the
//! `mft_matches_the_walker` test run elevated; see docs/TESTING.md.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation)]

use lw_win::WinError;

use super::record::{Run, Skip, data_runs, parse};
use super::{Geometry, MftError, Source, read_table};
use crate::walk::Control;

const RECORD: usize = 1024;
const CLUSTER: u64 = 4096;
const MFT_LCN: u64 = 4;

fn align8(n: usize) -> usize {
    n.div_ceil(8) * 8
}

fn resident(kind: u32, name_len: u8, value: &[u8]) -> Vec<u8> {
    let len = align8(0x18 + value.len());
    let mut a = vec![0u8; len];
    a[0..4].copy_from_slice(&kind.to_le_bytes());
    a[4..8].copy_from_slice(&(len as u32).to_le_bytes());
    a[9] = name_len;
    a[0x10..0x14].copy_from_slice(&(value.len() as u32).to_le_bytes());
    a[0x14..0x16].copy_from_slice(&0x18u16.to_le_bytes());
    a[0x18..0x18 + value.len()].copy_from_slice(value);
    a
}

fn non_resident(kind: u32, start_vcn: u64, alloc: u64, size: u64, runs: &[u8]) -> Vec<u8> {
    let len = align8(0x40 + runs.len());
    let mut a = vec![0u8; len];
    a[0..4].copy_from_slice(&kind.to_le_bytes());
    a[4..8].copy_from_slice(&(len as u32).to_le_bytes());
    a[8] = 1;
    a[0x10..0x18].copy_from_slice(&start_vcn.to_le_bytes());
    a[0x20..0x22].copy_from_slice(&0x40u16.to_le_bytes());
    a[0x28..0x30].copy_from_slice(&alloc.to_le_bytes());
    a[0x30..0x38].copy_from_slice(&size.to_le_bytes());
    a[0x38..0x40].copy_from_slice(&size.to_le_bytes());
    a[0x40..0x40 + runs.len()].copy_from_slice(runs);
    a
}

fn std_info(attributes: u32, last_write: u64) -> Vec<u8> {
    let mut v = vec![0u8; 72];
    v[8..16].copy_from_slice(&last_write.to_le_bytes());
    v[32..36].copy_from_slice(&attributes.to_le_bytes());
    resident(0x10, 0, &v)
}

fn file_name(parent: u64, parent_seq: u16, namespace: u8, name: &str) -> Vec<u8> {
    let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut v = vec![0u8; 66 + units.len()];
    v[0..8].copy_from_slice(&(parent | (u64::from(parent_seq) << 48)).to_le_bytes());
    v[64] = name.encode_utf16().count() as u8;
    v[65] = namespace;
    v[66..].copy_from_slice(&units);
    resident(0x30, 0, &v)
}

struct Rec {
    seq: u16,
    flags: u16,
    base: u64,
    attrs: Vec<Vec<u8>>,
}

impl Rec {
    fn file(seq: u16) -> Rec {
        Rec {
            seq,
            flags: 1,
            base: 0,
            attrs: Vec::new(),
        }
    }
    fn dir(seq: u16) -> Rec {
        Rec {
            seq,
            flags: 3,
            base: 0,
            attrs: Vec::new(),
        }
    }
    fn with(mut self, attr: Vec<u8>) -> Rec {
        self.attrs.push(attr);
        self
    }
    fn bytes(&self) -> Vec<u8> {
        let mut r = vec![0u8; RECORD];
        r[0..4].copy_from_slice(b"FILE");
        r[4..6].copy_from_slice(&0x30u16.to_le_bytes());
        r[6..8].copy_from_slice(&3u16.to_le_bytes());
        r[0x10..0x12].copy_from_slice(&self.seq.to_le_bytes());
        r[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
        r[0x16..0x18].copy_from_slice(&self.flags.to_le_bytes());
        r[0x1C..0x20].copy_from_slice(&(RECORD as u32).to_le_bytes());
        r[0x20..0x28].copy_from_slice(&self.base.to_le_bytes());
        let mut at = 0x38;
        for a in &self.attrs {
            r[at..at + a.len()].copy_from_slice(a);
            at += a.len();
        }
        r[at..at + 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        at += 8;
        r[0x18..0x1C].copy_from_slice(&(at as u32).to_le_bytes());
        // Fix-ups: remember the real last two bytes of each 512-byte stride, put the check value.
        let usn = 0x0001u16.to_le_bytes();
        r[0x30..0x32].copy_from_slice(&usn);
        for i in 1..3usize {
            let end = i * 512;
            let (a, b) = (r[end - 2], r[end - 1]);
            r[0x30 + i * 2] = a;
            r[0x30 + i * 2 + 1] = b;
            r[end - 2..end].copy_from_slice(&usn);
        }
        r
    }
}

fn plain_file(seq: u16, parent: u64, parent_seq: u16, name: &str, size: u64, alloc: u64) -> Rec {
    let data = if alloc == 0 {
        resident(0x80, 0, &vec![0u8; size as usize])
    } else {
        non_resident(
            0x80,
            0,
            alloc,
            size,
            &[0x11, (alloc / CLUSTER) as u8, 0x10, 0x00],
        )
    };
    Rec::file(seq)
        .with(std_info(0x20, 1000))
        .with(file_name(parent, parent_seq, 1, name))
        .with(data)
}

fn folder(seq: u16, parent: u64, parent_seq: u16, name: &str, attributes: u32) -> Rec {
    Rec::dir(seq)
        .with(std_info(attributes | 0x10, 2000))
        .with(file_name(parent, parent_seq, 1, name))
}

/// A volume: the `$MFT` at `MFT_LCN`, records laid out in order.
struct Memory {
    bytes: Vec<u8>,
    reads: usize,
}

impl Source for Memory {
    fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), WinError> {
        assert_eq!(offset % 512, 0, "raw reads must be sector aligned");
        assert_eq!(
            buf.len() % 512,
            0,
            "raw reads must be a whole number of sectors"
        );
        self.reads += 1;
        let start = offset as usize;
        for (i, b) in buf.iter_mut().enumerate() {
            *b = self.bytes.get(start + i).copied().unwrap_or(0);
        }
        Ok(())
    }
}

/// Builds a volume from records numbered from 5 (the root); records below that and gaps are blank
/// except record 0, which describes the table itself.
fn volume(records: &[(usize, Rec)], total: usize) -> (Memory, Geometry) {
    let table_bytes = total * RECORD;
    let clusters = table_bytes.div_ceil(CLUSTER as usize);
    let runs = [0x11, clusters as u8, MFT_LCN as u8, 0x00];
    let mft = Rec::file(1)
        .with(std_info(0x6, 0))
        .with(file_name(5, 5, 1, "$MFT"))
        .with(non_resident(
            0x80,
            0,
            (clusters as u64) * CLUSTER,
            table_bytes as u64,
            &runs,
        ));
    let mut bytes = vec![0u8; (MFT_LCN as usize + clusters) * CLUSTER as usize];
    let base = MFT_LCN as usize * CLUSTER as usize;
    bytes[base..base + RECORD].copy_from_slice(&mft.bytes());
    for (n, rec) in records {
        let at = base + n * RECORD;
        bytes[at..at + RECORD].copy_from_slice(&rec.bytes());
    }
    let geometry = Geometry {
        bytes_per_cluster: CLUSTER,
        record_size: RECORD as u64,
        mft_start_lcn: MFT_LCN,
        mft_valid_length: table_bytes as u64,
    };
    (Memory { bytes, reads: 0 }, geometry)
}

fn root() -> (usize, Rec) {
    (
        5,
        Rec::dir(5)
            .with(std_info(0x10, 3000))
            .with(file_name(5, 5, 1, ".")),
    )
}

fn scan(records: &[(usize, Rec)], total: usize) -> (crate::Index, super::table::Problems) {
    let (mut mem, geometry) = volume(records, total);
    let (table, cancelled) = read_table(&mut mem, geometry, &Control::new()).unwrap();
    assert!(!cancelled);
    table.into_index("C:\\", false)
}

fn child(index: &crate::Index, parent: u32, name: &str) -> u32 {
    *index
        .children(parent)
        .iter()
        .find(|c| index.name(**c) == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

// ---- record parsing ---------------------------------------------------------------------

#[test]
fn a_record_gives_its_names_sizes_and_attributes() {
    let rec =
        plain_file(7, 5, 5, "report.docx", 5000, 8192).with(file_name(30, 2, 2, "REPORT~1.DOC")); // DOS alias: not a second name
    let mut bytes = rec.bytes();
    let got = parse(&mut bytes).unwrap();
    assert!(!got.is_dir);
    assert_eq!(got.sequence, 7);
    assert_eq!(got.names.len(), 1, "the 8.3 alias is not counted");
    assert_eq!((got.names[0].parent, got.names[0].parent_seq), (5, 5));
    assert_eq!(got.names[0].name, "report.docx");
    assert_eq!(
        (got.data.unwrap().size, got.data.unwrap().allocated),
        (5000, 8192)
    );
    assert_eq!(got.attributes, 0x20);
    assert_eq!(got.last_write, 1000);
}

#[test]
fn small_files_kept_inside_the_record_take_no_space_of_their_own() {
    let mut bytes = plain_file(1, 5, 5, "tiny.txt", 100, 0).bytes();
    let got = parse(&mut bytes).unwrap();
    assert_eq!(
        (got.data.unwrap().size, got.data.unwrap().allocated),
        (100, 0)
    );
}

#[test]
fn fixups_are_checked_and_a_torn_record_is_damaged() {
    let mut bytes = plain_file(1, 5, 5, "a", 10, 0).bytes();
    bytes[510] ^= 0xFF; // the check value of the first stride no longer matches
    assert_eq!(parse(&mut bytes).unwrap_err(), Skip::Damaged);
}

#[test]
fn blank_free_and_broken_records_are_told_apart() {
    assert_eq!(parse(&mut vec![0u8; RECORD]).unwrap_err(), Skip::NotARecord);
    let mut free = plain_file(1, 5, 5, "a", 10, 0);
    free.flags = 0;
    assert_eq!(parse(&mut free.bytes()).unwrap_err(), Skip::Free);
    // An attribute that claims to run past the record.
    let mut broken = plain_file(1, 5, 5, "a", 10, 0).bytes();
    broken[0x38 + 4..0x38 + 8].copy_from_slice(&0xFFFFu32.to_le_bytes());
    assert_eq!(parse(&mut broken).unwrap_err(), Skip::Damaged);
    // A zero-length attribute would loop forever if believed.
    let mut zero = plain_file(1, 5, 5, "a", 10, 0).bytes();
    zero[0x38 + 4..0x38 + 8].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(parse(&mut zero).unwrap_err(), Skip::Damaged);
}

#[test]
fn data_runs_decode_offsets_signs_and_sparse_stretches() {
    // 8 clusters at 100, then 4 clusters 30 earlier (signed), then 16 sparse, then 2 more.
    let list = [0x11, 8, 100, 0x11, 4, 0xE2, 0x01, 16, 0x11, 2, 5, 0x00];
    assert_eq!(
        data_runs(&list).unwrap(),
        vec![
            Run {
                lcn: Some(100),
                clusters: 8
            },
            Run {
                lcn: Some(70),
                clusters: 4
            },
            Run {
                lcn: None,
                clusters: 16
            },
            Run {
                lcn: Some(75),
                clusters: 2
            },
        ]
    );
    assert!(data_runs(&[0x11, 8]).is_none(), "cut off");
    assert!(
        data_runs(&[0x01 | 0x90, 1, 0]).is_none(),
        "offset field too wide"
    );
    assert_eq!(data_runs(&[0x00]).unwrap().len(), 0);
    assert!(
        data_runs(&[0x11, 1, 0x80, 0x00]).is_none(),
        "negative cluster number"
    );
}

// ---- a whole volume ---------------------------------------------------------------------

#[test]
fn a_small_volume_becomes_the_right_tree() {
    let (index, problems) = scan(
        &[
            root(),
            (30, folder(3, 5, 5, "docs", 0)),
            (31, plain_file(1, 30, 3, "a.txt", 5000, 8192)),
            (32, plain_file(1, 5, 5, "z.bin", 100_000, 102_400)),
            (33, plain_file(1, 5, 5, "tiny", 10, 0)),
        ],
        64,
    );
    assert_eq!(problems, super::table::Problems::default());
    let docs = child(&index, 0, "docs");
    assert!(index.info(docs).is_dir);
    assert_eq!(index.info(docs).total_alloc, 8192);
    assert_eq!(index.info(child(&index, docs, "a.txt")).size, 5000);
    assert_eq!(index.path(child(&index, docs, "a.txt")), "C:\\docs\\a.txt");
    // $MFT itself is a file in the root whose size is the table.
    assert_eq!(
        index.info(child(&index, 0, "$MFT")).size,
        64 * RECORD as u64
    );
    assert_eq!(index.stats().files, 4);
}

#[test]
fn a_file_with_two_names_is_counted_once() {
    let linked = plain_file(1, 5, 5, "z.bin", 100_000, 102_400).with(file_name(30, 3, 1, "a.bin"));
    let (index, _) = scan(
        &[root(), (30, folder(3, 5, 5, "docs", 0)), (32, linked)],
        64,
    );
    let first = index.info(child(&index, child(&index, 0, "docs"), "a.bin"));
    let second = index.info(child(&index, 0, "z.bin"));
    assert!(
        !first.link_copy && second.link_copy,
        "the smaller path carries the size"
    );
    assert_eq!((first.names, second.names), (2, 2));
    assert_eq!(
        index.stats().total_alloc,
        102_400 + index.info(child(&index, 0, "$MFT")).alloc
    );
}

#[test]
fn a_link_folder_with_children_in_the_table_has_them_counted() {
    let (index, _) = scan(
        &[
            root(),
            (30, folder(1, 5, 5, "link", 0x400)),
            (31, plain_file(1, 30, 1, "inside.bin", 9999, 12288)),
        ],
        64,
    );
    let link = child(&index, 0, "link");
    assert!(index.info(link).is_link, "still shown as a link");
    // Physical files under a reparse-point folder (cloud folders have them) are real space.
    assert_eq!(index.children(link).len(), 1);
    assert_eq!(index.info(link).total_alloc, 12288);
    assert_eq!(index.stats().links, 1);
}

#[test]
fn a_name_whose_folder_was_reused_is_an_orphan_and_is_counted() {
    let (index, problems) = scan(
        &[
            root(),
            (30, folder(4, 5, 5, "docs", 0)),
            // Says its folder had sequence 3, but record 30 is now on sequence 4.
            (31, plain_file(1, 30, 3, "ghost.txt", 100, 4096)),
        ],
        64,
    );
    assert_eq!(problems.orphans, 1);
    assert_eq!(index.children(child(&index, 0, "docs")).len(), 0);
}

#[test]
fn data_held_in_an_extension_record_is_joined_to_its_file() {
    let mut base = Rec::file(1)
        .with(std_info(0x20, 5))
        .with(file_name(5, 5, 1, "big.vhd"))
        .with(resident(0x20, 0, &[0u8; 32])); // an attribute list
    base.base = 0;
    let mut ext = Rec::file(1).with(non_resident(
        0x80,
        0,
        2 * CLUSTER,
        5000,
        &[0x11, 2, 0x10, 0],
    ));
    ext.base = 0x28 | (1 << 48);
    let (index, problems) = scan(&[root(), (40, base), (41, ext)], 64);
    assert_eq!(problems.incomplete, 0);
    assert_eq!(index.info(child(&index, 0, "big.vhd")).size, 5000);
}

#[test]
fn a_file_whose_data_never_turns_up_is_reported_incomplete() {
    let base = Rec::file(1)
        .with(std_info(0x20, 5))
        .with(file_name(5, 5, 1, "lost.bin"))
        .with(resident(0x20, 0, &[0u8; 32]));
    let (_, problems) = scan(&[root(), (40, base)], 64);
    assert_eq!(problems.incomplete, 1);
}

#[test]
fn a_damaged_record_is_skipped_and_counted_not_trusted() {
    let mut bad = plain_file(1, 5, 5, "bad.bin", 100, 4096);
    bad.flags = 1;
    let (mut mem, geometry) = volume(&[root(), (30, bad)], 64);
    // Break the fix-up check value of record 30 on the "disk".
    let at = MFT_LCN as usize * CLUSTER as usize + 30 * RECORD + 510;
    mem.bytes[at] ^= 0xFF;
    let (table, _) = read_table(&mut mem, geometry, &Control::new()).unwrap();
    let (index, problems) = table.into_index("C:\\", false);
    assert_eq!(problems.damaged, 1);
    assert!(
        index
            .children(0)
            .iter()
            .all(|c| index.name(*c) != "bad.bin")
    );
}

#[test]
fn reads_are_sector_aligned_and_cover_the_table_in_big_pieces() {
    let (mut mem, geometry) = volume(&[root()], 64);
    read_table(&mut mem, geometry, &Control::new()).unwrap();
    assert!(mem.reads <= 3, "{} reads for a 64 KiB table", mem.reads);
}

#[test]
fn cancelling_returns_what_was_read_marked_as_cancelled() {
    let (mut mem, geometry) = volume(&[root()], 64);
    let control = Control::new();
    control.cancel();
    let (table, cancelled) = read_table(&mut mem, geometry, &control).unwrap();
    assert!(cancelled);
    let (index, _) = table.into_index("C:\\", cancelled);
    assert!(index.stats().cancelled);
}

#[test]
fn a_table_this_reader_cannot_follow_is_refused_not_guessed() {
    // Record 0 damaged.
    let (mut mem, geometry) = volume(&[root()], 64);
    mem.bytes[MFT_LCN as usize * CLUSTER as usize + 510] ^= 0xFF;
    assert!(matches!(
        read_table(&mut mem, geometry, &Control::new()),
        Err(MftError::Unsupported(_))
    ));
    // Record 0 with an attribute list (the table itself is split across records).
    let mft = Rec::file(1)
        .with(std_info(0x6, 0))
        .with(resident(0x20, 0, &[0u8; 32]))
        .with(non_resident(
            0x80,
            0,
            CLUSTER,
            1024,
            &[0x11, 1, MFT_LCN as u8, 0],
        ));
    let (mut mem, geometry) = volume(&[], 4);
    let at = MFT_LCN as usize * CLUSTER as usize;
    mem.bytes[at..at + RECORD].copy_from_slice(&mft.bytes());
    assert!(matches!(
        read_table(&mut mem, geometry, &Control::new()),
        Err(MftError::Unsupported(why)) if why.contains("fragmented")
    ));
    // An odd record size.
    let (mut mem, mut geometry) = volume(&[root()], 64);
    geometry.record_size = 300;
    assert!(read_table(&mut mem, geometry, &Control::new()).is_err());
}

#[test]
fn a_folders_name_index_and_a_files_extra_streams_count_as_space_on_disk() {
    // A folder whose names overflowed into 12 KiB of index blocks.
    let mut index_alloc = non_resident(0xA0, 0, 12288, 12288, &[0x11, 3, 0x20, 0]);
    index_alloc[9] = 4; // named "$I30"
    let busy = folder(1, 5, 5, "busy", 0).with(index_alloc);
    // A file with a 50 KB named stream next to its 5 KB main data.
    let mut stream = non_resident(0x80, 0, 53248, 50_000, &[0x11, 13, 0x30, 0]);
    stream[9] = 4; // a named stream
    let file = plain_file(1, 30, 1, "doc.txt", 5000, 8192).with(stream);
    let (index, _) = scan(&[root(), (30, busy), (31, file)], 64);
    let busy = child(&index, 0, "busy");
    assert_eq!(index.info(busy).total_alloc, 12288 + 8192 + 53248);
    let doc = child(&index, busy, "doc.txt");
    assert_eq!(
        index.info(doc).size,
        5000,
        "the logical size is the main data only"
    );
    assert_eq!(index.info(doc).alloc, 8192 + 53248);
}

#[test]
fn a_sparse_extra_stream_counts_what_is_stored_not_what_it_could_hold() {
    // Sparse, 4 GiB long, 8 KiB actually stored (the change journal looks like this).
    let mut runs = vec![0u8; 8];
    runs[..8].copy_from_slice(&8192u64.to_le_bytes());
    runs.extend([0x11, 2, 0x30, 0]);
    let mut journal = non_resident(0x80, 0, 4 << 30, 4 << 30, &runs);
    journal[9] = 2;
    journal[0xC..0xE].copy_from_slice(&0x8000u16.to_le_bytes());
    journal[0x22..0x24].copy_from_slice(&4u16.to_le_bytes());
    let file = plain_file(1, 5, 5, "usn", 0, 0).with(journal);
    let (index, _) = scan(&[root(), (30, file)], 64);
    assert_eq!(index.info(child(&index, 0, "usn")).alloc, 8192);
}

#[test]
fn the_bad_cluster_file_is_bookkeeping_and_takes_no_space() {
    // `$BadClus` (record 8) keeps a sparse stream as long as the volume; nothing is stored in it.
    let mut bad_stream = non_resident(0x80, 0, 1 << 40, 1 << 40, &[0x01, 1, 0]);
    bad_stream[9] = 4;
    let bad = Rec::file(1)
        .with(std_info(0x6, 0))
        .with(file_name(5, 5, 1, "$BadClus"))
        .with(bad_stream);
    let (index, _) = scan(&[root(), (8, bad)], 64);
    assert_eq!(index.info(child(&index, 0, "$BadClus")).alloc, 0);
}
