//! file-tree-browser R2: one folder's entries, classified, sorted, capped and safely named
//! (D5).

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use app::{
    display_name, list_dir, list_dir_with_cap, sort_entries, Entry, EntryKind, Listing, READ_CAP,
};

/// RAII temporary directory. The name is short: a Unix socket's path has a 104-byte limit.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cw-tt2-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, "x").expect("write temp file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn names(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|e| e.name.as_str()).collect()
}

#[test]
fn r2_1_entries_carry_their_kind_link_target_and_hidden_flag() {
    let tmp = TempDir::new();
    std::fs::create_dir(tmp.0.join("d")).expect("create d");
    tmp.file("f");
    tmp.file(".h");
    let _socket = UnixListener::bind(tmp.0.join("s")).expect("bind s");
    for (link, target) in [("to_d", "d"), ("to_f", "f"), ("gone", "nowhere")] {
        symlink(target, tmp.0.join(link)).expect("symlink");
    }

    let listing = list_dir(&tmp.0).expect("the folder lists");
    let entry = |name: &str, kind, link: Option<&str>, hidden| Entry {
        name: name.to_owned(),
        path: tmp.0.join(name),
        kind,
        link: link.map(str::to_owned),
        hidden,
    };
    assert_eq!(
        listing,
        Listing {
            entries: vec![
                entry("d", EntryKind::Dir, None, false),
                entry("to_d", EntryKind::Dir, Some("d"), false),
                entry(".h", EntryKind::File, None, true),
                entry("f", EntryKind::File, None, false),
                entry("gone", EntryKind::Broken, Some("nowhere"), false),
                entry("s", EntryKind::Other, None, false),
                entry("to_f", EntryKind::File, Some("f"), false),
            ],
            truncated: false,
        }
    );
}

/// Every order of `items`.
fn orders(items: &[Entry]) -> Vec<Vec<Entry>> {
    if items.is_empty() {
        return vec![Vec::new()];
    }
    let mut all = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(i);
        for mut tail in orders(&rest) {
            tail.insert(0, first.clone());
            all.push(tail);
        }
    }
    all
}

#[test]
fn r2_2_folders_come_first_then_names_without_regard_to_case() {
    let entry = |name: &str, kind| Entry {
        name: name.to_owned(),
        path: Path::new("/w").join(name),
        kind,
        link: None,
        hidden: name.starts_with('.'),
    };
    let given = [
        entry("b", EntryKind::File),
        entry("A", EntryKind::File),
        entry("a", EntryKind::File),
        entry(".z", EntryKind::File),
        entry("Zed", EntryKind::Dir),
        entry("alpha", EntryKind::Dir),
    ];
    for mut order in orders(&given) {
        let before: Vec<String> = order.iter().map(|e| e.name.clone()).collect();
        sort_entries(&mut order);
        assert_eq!(
            names(&order),
            ["alpha", "Zed", ".z", "A", "a", "b"],
            "sorted from {before:?}"
        );
    }
}

#[test]
fn r2_3_one_entry_over_the_cap_marks_the_listing_truncated() {
    for (files, truncated) in [(3, false), (4, true)] {
        let tmp = TempDir::new();
        for i in 0..files {
            tmp.file(&format!("f{i}"));
        }
        let listing = list_dir_with_cap(&tmp.0, 3).expect("the folder lists");
        assert_eq!(listing.entries.len(), 3, "{files} files");
        assert_eq!(listing.truncated, truncated, "{files} files");
    }
    assert_eq!(READ_CAP, 10_000);
}

#[test]
fn r2_4_display_names_are_safe_and_composed() {
    for (name, want) in [
        (&b"a\nb\x1b[31m"[..], "a\u{fffd}b\u{fffd}[31m"),
        (
            "\u{1112}\u{1161}\u{11ab}.txt".as_bytes(),
            "\u{d55c}.txt", // 한.txt, one composed syllable
        ),
        ("\u{1100}\u{1161}".as_bytes(), "\u{ac00}"), // 가
        ("\u{d55c}.txt".as_bytes(), "\u{d55c}.txt"),
        ("\u{11ab}".as_bytes(), "\u{11ab}"),
        (&b"x\xff"[..], "x\u{fffd}"),
    ] {
        let name = OsStr::from_bytes(name);
        assert_eq!(display_name(name), want, "{name:?}");
    }
}

#[test]
fn r2_5_a_folder_that_cannot_be_listed_is_an_error() {
    let tmp = TempDir::new();
    let file = tmp.file("f.txt");
    for (path, want) in [
        (tmp.0.join("missing"), ErrorKind::NotFound),
        (file, ErrorKind::NotADirectory),
    ] {
        assert_eq!(
            list_dir(&path).map_err(|e| e.kind()),
            Err(want),
            "{}",
            path.display()
        );
    }
}

#[test]
fn r2_6_a_symlinks_target_text_is_made_safe_like_a_name() {
    let tmp = TempDir::new();
    symlink("x\ny", tmp.0.join("l")).expect("symlink");
    let listing = list_dir(&tmp.0).expect("the folder lists");
    assert_eq!(names(&listing.entries), ["l"]);
    let l = &listing.entries[0];
    assert_eq!(l.kind, EntryKind::Broken);
    assert_eq!(l.link.as_deref(), Some("x\u{fffd}y"));
}
