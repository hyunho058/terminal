//! file-tree-browser TT4 (R4.1-R4.6): how the tree's rows, title row and messages read.
//! Drives a real `FileTreeOverlay` with its real worker and reads the published model.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{AppCtx, Entry, EntryKind, FileTreeOverlay, KeyInput, Listing, Overlay, OverlayCommand};
use renderer::file_dock::{DockGeom, DockHandle, DockModel, DockRow, DockRowKind};
use winit::keyboard::{Key, KeyCode, ModifiersState as M, NamedKey, PhysicalKey};

/// The bound on every wait.
const WAIT: Duration = Duration::from_secs(5);
/// A band of 30 entry rows: the strip, the title row, then 30 rows of 30 px.
const DOCK: DockGeom = DockGeom {
    x: 0.0,
    w: 300.0,
    h: 990.0,
    scale: 1.0,
};

/// A temp folder `home` holding the tree's root, `home/root`. Removed on drop.
struct Temp {
    home: PathBuf,
    root: PathBuf,
}

impl Temp {
    fn new(tag: &str) -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "crewterm-tt4-tree-{}-{tag}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(dir.join("root")).expect("create temp dir");
        // macOS temp paths go through a symlink; every path compared here is the real one.
        let home = dir.canonicalize().expect("canonicalize temp dir");
        let root = home.join("root");
        Temp { home, root }
    }

    fn dir(&self, name: &str) {
        std::fs::create_dir_all(self.root.join(name)).expect("create folder");
    }

    fn file(&self, name: &str) {
        std::fs::write(self.root.join(name), "x").expect("write file");
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl Temp {
    fn link(&self, name: &str, target: &str) {
        std::os::unix::fs::symlink(target, self.root.join(name)).expect("create symlink");
    }
}

fn tree(home: &Path) -> (FileTreeOverlay, DockHandle) {
    let handle = DockHandle::new();
    let o =
        FileTreeOverlay::new(Arc::new(|| {}), handle.clone()).with_home(Some(home.to_path_buf()));
    (o, handle)
}

/// A plain entry, for a made-up listing.
fn entry(dir: &Path, name: &str, kind: EntryKind) -> Entry {
    Entry {
        name: name.to_owned(),
        path: dir.join(name),
        kind,
        link: None,
        hidden: false,
    }
}

fn row_text(row: &DockRow) -> String {
    let indent = "  ".repeat(usize::from(row.depth));
    let (marker, slash) = match row.kind {
        DockRowKind::Folder { open: true } => ("▾ ", "/"),
        DockRowKind::Folder { open: false } => ("▸ ", "/"),
        _ => ("  ", ""),
    };
    format!("{indent}{marker}{}{slash}{}", row.name, row.suffix)
}

fn texts(h: &DockHandle) -> Vec<String> {
    h.model().rows.iter().map(row_text).collect()
}

fn loading(m: &DockModel) -> bool {
    m.message.as_deref() == Some("Loading…")
        || m.rows.iter().any(|r| row_text(r).trim() == "Loading…")
}

/// Poll until nothing reads `Loading…`. The tree must be showing, so that a hidden overlay
/// never counts as settled.
fn settle(o: &mut FileTreeOverlay, h: &DockHandle) {
    assert!(o.visible() && h.model().visible, "the tree is not showing");
    let deadline = Instant::now() + WAIT;
    loop {
        o.poll();
        let m = h.model();
        if !loading(&m) {
            return;
        }
        assert!(Instant::now() < deadline, "still loading: {m:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn input(key: Key, text: Option<&str>, mods: M) -> KeyInput {
    KeyInput {
        key,
        text: text.map(str::to_owned),
        mods,
        physical: PhysicalKey::Code(KeyCode::KeyE),
    }
}

fn named(k: NamedKey) -> KeyInput {
    input(Key::Named(k), None, M::empty())
}

/// Open the tree with the chord, in a tab at `cwd`, and settle.
fn open(o: &mut FileTreeOverlay, h: &DockHandle, cwd: &Path) {
    o.on_command(&OverlayCommand::DockGeometry(DOCK));
    let chord = input(Key::Character("E".into()), None, M::SUPER | M::SHIFT);
    let mut pty: Vec<u8> = Vec::new();
    o.on_key(
        &chord,
        &mut AppCtx::new(&mut pty, 1, 0, Some(cwd.to_path_buf())),
    );
    settle(o, h);
}

/// Open `path` as a ⌘-clicked folder and settle.
fn open_folder(o: &mut FileTreeOverlay, h: &DockHandle, path: &Path) {
    o.on_command(&OverlayCommand::OpenFolder {
        path: path.to_path_buf(),
    });
    settle(o, h);
}

fn press(o: &mut FileTreeOverlay, k: NamedKey) {
    let mut pty: Vec<u8> = Vec::new();
    o.on_key(&named(k), &mut AppCtx::new(&mut pty, 1, 0, None));
}

/// R4.1
#[test]
fn r4_1_row_texts_follow_kind_depth_and_state() {
    let t = Temp::new("r4-1");
    for d in ["a", "b", "e"] {
        t.dir(d);
    }
    t.file("a/x.rs");
    t.file("f.txt");
    t.link("lf", "f.txt");
    t.link("lost", "nowhere");
    let (mut o, h) = tree(&t.home);
    open(&mut o, &h, &t.root);

    // Expand `a`, then go past `x.rs` and `b` to `e` and expand it.
    press(&mut o, NamedKey::ArrowRight);
    settle(&mut o, &h);
    for _ in 0..3 {
        press(&mut o, NamedKey::ArrowDown);
    }
    press(&mut o, NamedKey::ArrowRight);
    settle(&mut o, &h);

    assert_eq!(
        texts(&h),
        [
            "▾ a/",
            "    x.rs",
            "▸ b/",
            "▾ e/",
            "    (empty)",
            "  f.txt",
            "  lf → f.txt",
            "  lost → nowhere (broken)",
        ]
    );
    let kinds: Vec<_> = h.model().rows.iter().map(|r| r.kind).collect();
    let (open, closed) = (
        DockRowKind::Folder { open: true },
        DockRowKind::Folder { open: false },
    );
    use DockRowKind::{File, Status};
    assert_eq!(
        kinds,
        [
            open,
            File,
            closed,
            open,
            Status,
            File,
            File,
            DockRowKind::Other
        ]
    );
}

/// R4.1, the entry whose type cannot be read.
#[test]
fn r4_1_a_broken_entry_with_no_link_says_broken() {
    let t = Temp::new("r4-1-z");
    let (o, h) = tree(&t.home);
    let mut o = o.with_lister(|dir: &Path| {
        Ok(Listing {
            entries: vec![entry(dir, "z", EntryKind::Broken)],
            truncated: false,
        })
    });
    open(&mut o, &h, &t.root);
    assert_eq!(texts(&h), ["  z (broken)"]);
}

/// R4.2: hidden entries are drawn muted, and a link shows as what it points at.
#[test]
fn r4_2_hidden_entries_are_muted_and_links_take_their_targets_kind() {
    let t = Temp::new("r4-2");
    t.dir("d");
    t.dir(".g");
    t.file("f");
    t.file(".h");
    t.link("l", "f");
    let (mut o, h) = tree(&t.home);
    open(&mut o, &h, &t.root);

    assert_eq!(texts(&h), ["▸ .g/", "▸ d/", "  .h", "  f", "  l → f"]);
    let rows: Vec<_> = h
        .model()
        .rows
        .iter()
        .map(|r| (r.name.clone(), r.kind, r.dim))
        .collect();
    let closed = DockRowKind::Folder { open: false };
    assert_eq!(
        rows,
        [
            (".g".to_owned(), closed, true),
            ("d".to_owned(), closed, false),
            (".h".to_owned(), DockRowKind::File, true),
            ("f".to_owned(), DockRowKind::File, false),
            ("l".to_owned(), DockRowKind::File, false),
        ]
    );
    assert_eq!(h.model().rows[4].suffix, " → f");
}

/// R4.3
#[test]
fn r4_3_a_truncated_folder_ends_with_the_limit_row_and_an_empty_root_says_so() {
    let t = Temp::new("r4-3");
    let (o, h) = tree(&t.home);
    let mut o = o.with_lister(|dir: &Path| {
        Ok(Listing {
            entries: vec![
                entry(dir, "a.txt", EntryKind::File),
                entry(dir, "b.txt", EntryKind::File),
            ],
            truncated: true,
        })
    });
    open(&mut o, &h, &t.root);
    assert_eq!(
        texts(&h),
        [
            "  a.txt",
            "  b.txt",
            "  … more entries not shown (limit 10,000)",
        ]
    );

    let (mut o, h) = tree(&t.home);
    open(&mut o, &h, &t.root);
    assert_eq!(texts(&h), ["  (empty)"]);
}

/// R4.4
#[test]
fn r4_4_the_selected_row_is_marked_and_only_it() {
    let t = Temp::new("r4-4");
    for f in ["a.txt", "b.txt", "c.txt"] {
        t.file(f);
    }
    let (mut o, h) = tree(&t.home);
    open(&mut o, &h, &t.root);
    assert_eq!(texts(&h), ["  a.txt", "  b.txt", "  c.txt"]);

    press(&mut o, NamedKey::ArrowDown);
    let marks: Vec<_> = h.model().rows.into_iter().map(|r| r.selected).collect();
    assert_eq!(marks, [false, true, false]);
    assert!(h.model().focused, "the tree opened with the keyboard");
}

/// R4.5: the title row names the root by its own name, and the file-system root by its path.
#[test]
fn r4_5_the_title_row_names_the_root() {
    let (o, h) = tree(Path::new("/h"));
    let mut o = o.with_lister(|_: &Path| {
        Ok(Listing {
            entries: Vec::new(),
            truncated: false,
        })
    });
    open_folder(&mut o, &h, Path::new("/h/proj"));
    let m = h.model();
    assert_eq!(m.message, None);
    assert_eq!(m.root, "proj");
    assert_eq!(m.note, "");
    open_folder(&mut o, &h, Path::new("/"));
    assert_eq!(h.model().root, "/");
}

/// R4.6
#[test]
fn r4_6_the_title_row_and_messages_compose_hangul() {
    const JAMO: &str = "\u{1112}\u{1161}\u{11ab}";
    let t = Temp::new("r4-6");
    let root = t.home.join(JAMO);
    std::fs::create_dir(&root).expect("create the Korean folder");

    let (mut o, h) = tree(&t.home);
    open_folder(&mut o, &h, &root);
    assert_eq!(h.model().root, "\u{d55c}");

    // `t.root` is empty, so this folder is missing.
    let (mut o, h) = tree(&t.home);
    open_folder(&mut o, &h, &t.root.join(JAMO));
    assert_eq!(
        h.model().message.as_deref(),
        Some("Folder not found: \u{d55c}")
    );
}
