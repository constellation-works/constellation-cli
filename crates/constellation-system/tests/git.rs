//! Git object errors through the public system adapter, without a checkout.
#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "integration test fixture setup")]

use constellation_system::Git;
use cw_git::test_support::{SEARCH_PATH, TestRepo};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

#[test]
fn non_utf8_names_and_links_keep_the_git_failure_contract() {
    let repo = TestRepo::new().unwrap();
    let git = Git::new(Some(SEARCH_PATH.into()), []);
    // Insert raw tree names through the index, even on filesystems that
    // cannot represent the non-UTF-8 name.
    let blob = repo.git(["hash-object", "-w", "--stdin"]).unwrap();
    let id = std::str::from_utf8(&blob.stdout).unwrap().trim();
    for (mode, name) in [("100644", &b"bad-\xff"[..]), ("120000", b"link")] {
        repo.git([
            OsStr::new("update-index"),
            OsStr::new("--add"),
            OsStr::new("--cacheinfo"),
            OsStr::new(mode),
            OsStr::new(id),
            OsStr::from_bytes(name),
        ])
        .unwrap();
    }
    repo.git(["commit", "--quiet", "-m", "fixture"]).unwrap();
    let listing = git.files(repo.root(), "HEAD", "", 1024).unwrap_err();
    let link = git.file(repo.root(), "HEAD", "link", 1024).unwrap_err();
    for error in [&listing, &link] {
        assert_eq!(error.code(), "git_failed");
        assert_eq!(error.kind(), cw_base::Kind::Io);
    }
    assert_eq!(
        listing.to_string(),
        "git ls-tree returned unreadable output"
    );
    assert_eq!(link.to_string(), "\"link\" is not a file at the commit");
}
