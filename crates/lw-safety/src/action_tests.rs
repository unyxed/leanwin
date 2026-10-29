use super::*;
use crate::path::LexicalPath;

fn path(text: &str) -> CanonicalPath {
    CanonicalPath::from_lexical(&LexicalPath::parse(text).unwrap()).unwrap()
}

pub(crate) fn facts(is_dir: bool) -> FileFacts {
    FileFacts {
        attributes: if is_dir { 0x10 } else { 0x20 },
        reparse_tag: 0,
        volume_serial: 7,
        file_id: 42,
        size: 100,
        allocated: 4096,
        links: 1,
        last_write: 1000,
        is_dir,
        delete_pending: false,
    }
}

#[test]
fn identity_round_trips_from_facts() {
    let f = facts(false);
    let id = ItemIdentity::from_facts(path("C:\\a\\b"), &f);
    assert!(id.matches(&f));
    assert_eq!(
        (id.volume_serial, id.file_id, id.size, id.last_write),
        (7, 42, 100, 1000)
    );
}

#[test]
fn a_file_that_changed_no_longer_matches() {
    let f = facts(false);
    let id = ItemIdentity::from_facts(path("C:\\a\\b"), &f);
    assert!(!id.matches(&FileFacts { size: 101, ..f }));
    assert!(!id.matches(&FileFacts {
        last_write: 1001,
        ..f
    }));
    assert!(!id.matches(&FileFacts { file_id: 43, ..f }));
    assert!(!id.matches(&FileFacts {
        volume_serial: 8,
        ..f
    }));
    assert!(!id.matches(&FileFacts { is_dir: true, ..f }));
}

#[test]
fn a_folder_may_change_inside_but_not_be_replaced() {
    let f = facts(true);
    let id = ItemIdentity::from_facts(path("C:\\a"), &f);
    assert!(id.matches(&FileFacts {
        size: 5,
        last_write: 2000,
        ..f
    }));
    assert!(!id.matches(&FileFacts { file_id: 99, ..f }));
    assert!(!id.matches(&FileFacts { is_dir: false, ..f }));
}

#[test]
fn actions_know_their_kind_and_target() {
    let id = ItemIdentity::from_facts(path("C:\\a"), &facts(false));
    assert_eq!(Action::Delete(id.clone()).kind(), ActionKind::Delete);
    assert_eq!(
        Action::Quarantine(id.clone()).kind(),
        ActionKind::Quarantine
    );
    assert_eq!(Action::Recycle(id.clone()).kind(), ActionKind::Recycle);
    assert_eq!(Action::RunTool.kind(), ActionKind::RunTool);
    assert_eq!(Action::HardlinkReplace.kind(), ActionKind::HardlinkReplace);
    assert_eq!(Action::Delete(id.clone()).target(), Some(&id));
    assert_eq!(Action::Quarantine(id.clone()).target(), Some(&id));
    assert_eq!(Action::Recycle(id.clone()).target(), Some(&id));
    assert_eq!(Action::RunTool.target(), None);
    assert_eq!(Action::HardlinkReplace.target(), None);
}
