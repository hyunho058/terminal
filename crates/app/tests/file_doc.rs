//! The file viewer's document functions, through the crate's re-exports (file-viewer R5.2–
//! R5.5, R6.1–R6.4, R8.1, R8.2). The worker's halves of R5.6, R8.6 and R10.4 need its
//! `#[cfg(test)]` gates and are unit tests inside `crates/app/src/file_doc.rs`.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use app::{find_matches, layout, read_document, Document, LoadError, RowMap};

const LIMIT: u64 = 16 * 1024 * 1024;

/// RAII temporary directory under `std::env::temp_dir()`.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "crewterm-file-doc-it-{}-{tag}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).expect("write temp file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .expect("a file name")
        .to_string_lossy()
        .into_owned()
}

/// The message an open of `path` ends in, or `None` when it shows a document.
fn message(path: &Path) -> Option<String> {
    read_document(path).err().map(|e| e.message(&name(path)))
}

fn strings(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|l| (*l).to_owned()).collect()
}

#[test]
fn r5_2_each_failure_maps_to_its_exact_message() {
    let dir = TempDir::new("r5-2");
    let gone = dir.0.join("gone.rs");
    let src = dir.0.join("src");
    std::fs::create_dir(&src).expect("mkdir src");
    let big = dir.file("big.log", b"");
    File::options()
        .write(true)
        .open(&big)
        .and_then(|f| f.set_len(LIMIT + 1))
        .expect("extend big.log to 16 MiB + 1");
    let mut binary = vec![b'a'; 100];
    binary[50] = 0;
    let bin = dir.file("bin.dat", &binary);
    let secret = dir.file("secret.txt", b"hidden");
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).expect("chmod");

    let messages: Vec<_> = [&gone, &src, &big, &bin, &secret]
        .into_iter()
        .map(|p| message(p))
        .collect();
    assert_eq!(
        messages,
        vec![
            Some("File not found: gone.rs".to_owned()),
            Some("Not a regular file: src".to_owned()),
            Some("big.log is 16.0 MB — too large to view (limit 16.0 MB)".to_owned()),
            Some("bin.dat looks like a binary file".to_owned()),
            Some("Cannot read secret.txt".to_owned()),
        ]
    );
    assert_eq!(
        LoadError::NoThread.message("a.rs"),
        "Cannot open a.rs: no thread available"
    );
}

#[test]
fn r5_3_a_file_of_exactly_16_mib_opens_and_a_late_nul_is_not_binary() {
    let dir = TempDir::new("r5-3");
    let exact: Vec<u8> = b"aaaaaaa\n".repeat((LIMIT / 8) as usize);
    assert_eq!(exact.len() as u64, LIMIT);
    let exact = dir.file("exact.txt", &exact);
    let lines = read_document(&exact).expect("exactly 16 MiB opens");
    assert_eq!(lines.len() as u64, LIMIT / 8 + 1);
    assert_eq!(lines[0], "aaaaaaa");

    let mut late = vec![b'a'; 10_000];
    late[9_000] = 0;
    let late = dir.file("late.txt", &late);
    assert_eq!(message(&late), None);
}

#[test]
fn r5_4_a_file_that_grows_after_its_stat_is_refused_not_truncated() {
    let grown = Document::read_lines(10, io::repeat(b'a').take(LIMIT + 1));
    assert_eq!(grown, Err(LoadError::GrewPastLimit));
    assert_eq!(
        LoadError::GrewPastLimit.message("app.log"),
        "app.log is over 16.0 MB — too large to view"
    );
}

#[test]
fn r5_5_invalid_utf8_crlf_and_an_empty_file_are_shown() {
    let dir = TempDir::new("r5-5");
    let mixed = dir.file("mixed.txt", b"a\xffb\r\nc");
    let empty = dir.file("empty.txt", b"");
    let trailing = dir.file("x.txt", b"x\n");
    assert_eq!(read_document(&mixed), Ok(strings(&["a\u{FFFD}b", "c"])));
    assert_eq!(read_document(&empty), Ok(strings(&[""])));
    assert_eq!(read_document(&trailing), Ok(strings(&["x", ""])));
}

#[test]
fn r6_1_layout_wraps_at_the_text_width_with_a_blank_gutter_continuation() {
    let map = layout(&strings(&["abcdefghij", "xy"]), 4);
    assert_eq!(map.rows, vec![(0, 0), (0, 4), (0, 8), (1, 0)]);
    let numbered: Vec<bool> = (0..map.len()).map(|r| map.is_line_start(r)).collect();
    assert_eq!(numbered, vec![true, false, false, true]);
}

#[test]
fn r6_2_tabs_expand_to_4_columns_and_a_wide_char_never_splits() {
    // `\tab` is 4 + 1 + 1 = 6 columns: one row at width 8, but two at width 5.
    assert_eq!(layout(&strings(&["\tab"]), 8).rows, vec![(0, 0)]);
    assert_eq!(layout(&strings(&["\tab"]), 6).rows, vec![(0, 0)]);
    assert_eq!(layout(&strings(&["\tab"]), 5).rows, vec![(0, 0), (0, 2)]);
    // 가나 is 4 columns; 다 would end at column 6 > 5, so it wraps whole.
    assert_eq!(layout(&strings(&["가나다"]), 5).rows, vec![(0, 0), (0, 2)]);
}

#[test]
fn r6_3_layout_finishes_at_widths_0_1_and_2() {
    let line = strings(&["가a"]);
    for width in [0, 1] {
        assert_eq!(
            layout(&line, width).rows,
            vec![(0, 0), (0, 1)],
            "width {width}"
        );
    }
    assert_eq!(layout(&line, 2).rows, vec![(0, 0), (0, 1)]);
    assert_eq!(layout(&strings(&["ab"]), 2).rows, vec![(0, 0)]);
}

#[test]
fn r6_4_the_gutter_and_text_width_follow_the_line_count() {
    assert_eq!(RowMap::gutter_width(1_234), 6);
    assert_eq!(RowMap::text_width(80, 1_234), 74);
    assert_eq!(RowMap::text_width(5, 1_234), 2);
}

#[test]
fn r8_1_find_matches_is_smart_case_in_haystack_chars() {
    let lines = strings(&["Error error ERROR", "İstanbul"]);
    assert_eq!(find_matches(&lines, "error", 10_000).0.len(), 3);
    assert_eq!(find_matches(&lines, "Error", 10_000).0, vec![(0, 0, 5)]);
    assert_eq!(find_matches(&lines, "i", 10_000), (Vec::new(), false));
}

#[test]
fn r8_2_the_match_cap_is_10000() {
    let lines = vec!["x".repeat(1_000); 12];
    let (list, capped) = find_matches(&lines, "x", 10_000);
    assert_eq!((list.len(), capped), (10_000, true));
    let (list, capped) = find_matches(&lines[..10], "x", 10_000);
    assert_eq!((list.len(), capped), (10_000, false));
}
