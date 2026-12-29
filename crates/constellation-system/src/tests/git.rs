use crate::{StoredFile, StoredKind};

#[test]
fn missing_blob_is_a_git_failure_even_for_an_empty_file() {
    let missing = StoredFile::from_blob("empty".into(), StoredKind::File, None).unwrap_err();
    let error = cw_base::Error::from(missing);
    assert_eq!(error.code(), "git_failed");
    assert_eq!(error.kind(), cw_base::Kind::Io);
    assert_eq!(error.to_string(), "git cat-file returned unreadable output");
    let empty = StoredFile::from_blob("empty".into(), StoredKind::File, Some(Vec::new())).unwrap();
    assert!(empty.bytes.is_empty());
}
