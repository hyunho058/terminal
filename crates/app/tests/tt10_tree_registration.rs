//! Acceptance tests for file-tree-browser R10: the tree is registered as the one left dock,
//! under the overview, hidden; it takes only its chord while hidden, closes on the chord and
//! `Esc`, and starts fresh on every open.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{
    feature_overlays, no_deadline, AppCtx, FileTreeOverlay, Handled, KeyInput, Overlay,
    OverlayCommand,
};
use renderer::file_dock::FILE_DOCK_Z;
use renderer::file_dock::{DockGeom, DockHandle, DockModel, DockRow, DockRowKind};
use winit::keyboard::{Key, KeyCode, ModifiersState as M, NamedKey, PhysicalKey};

/// The bounded wait for the worker.
const WAIT: Duration = Duration::from_secs(5);
/// A band of 30 entry rows: the strip, the title row, then 30 rows of 30 px.
const DOCK: DockGeom = DockGeom {
    x: 0.0,
    w: 300.0,
    h: 990.0,
    scale: 1.0,
};

/// RAII temporary directory under `std::env::temp_dir()`.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "crewterm-tt10-tree-{}-{tag}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }

    /// The tree's root: folder `a` holding `x.txt`, and folder `b`. No `.git`, so the root
    /// is the cwd itself.
    fn root(&self) -> PathBuf {
        let root = self.0.join("proj");
        std::fs::create_dir_all(root.join("a")).expect("create a");
        std::fs::create_dir_all(root.join("b")).expect("create b");
        std::fs::write(root.join("a/x.txt"), "x").expect("write a/x.txt");
        root
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A hidden overlay that knows its window size, with the parent of `root` as home.
fn hidden(root: &Path) -> (FileTreeOverlay, DockHandle) {
    let h = DockHandle::new();
    let mut o = FileTreeOverlay::new(Arc::new(|| {}), h.clone())
        .with_home(root.parent().map(Path::to_path_buf));
    o.on_command(&OverlayCommand::DockGeometry(DOCK));
    assert!(!o.visible(), "the Given: a hidden overlay");
    (o, h)
}

fn ch(s: &str, mods: M) -> KeyInput {
    KeyInput {
        key: Key::Character(s.into()),
        text: mods.is_empty().then(|| s.to_owned()),
        mods,
        physical: PhysicalKey::Code(KeyCode::KeyE),
    }
}

fn named(k: NamedKey, code: KeyCode) -> KeyInput {
    KeyInput {
        key: Key::Named(k),
        text: None,
        mods: M::empty(),
        physical: PhysicalKey::Code(code),
    }
}

fn chord() -> KeyInput {
    ch("E", M::SUPER | M::SHIFT)
}

fn esc() -> KeyInput {
    named(NamedKey::Escape, KeyCode::Escape)
}

/// Send one key with `cwd` as the active tab's folder.
fn press(o: &mut FileTreeOverlay, input: &KeyInput, cwd: &Path) -> Handled {
    let mut pty: Vec<u8> = Vec::new();
    let mut ctx = AppCtx::new(&mut pty, 1, 0, Some(cwd.to_path_buf()));
    o.on_key(input, &mut ctx)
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

fn texts(m: &DockModel) -> Vec<String> {
    m.rows.iter().map(row_text).collect()
}

/// The texts of the rows carrying the selection tint.
fn selected(m: &DockModel) -> Vec<String> {
    m.rows.iter().filter(|r| r.selected).map(row_text).collect()
}

/// Poll until no row or message reads `Loading…`, for at most [`WAIT`].
fn settle(o: &mut FileTreeOverlay, h: &DockHandle) {
    let deadline = Instant::now() + WAIT;
    loop {
        o.poll();
        let m = h.model();
        let loading = m.message.as_deref() == Some("Loading…")
            || texts(&m).iter().any(|t| t.trim() == "Loading…");
        if !loading {
            return;
        }
        assert!(Instant::now() < deadline, "still loading: {m:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Open by the chord, settle, and check that the fresh tree of [`TempDir::root`] is up.
fn open(o: &mut FileTreeOverlay, h: &DockHandle, root: &Path) {
    press(o, &chord(), root);
    settle(o, h);
    let m = h.model();
    assert!(o.visible() && m.visible, "the chord did not show the tree");
    assert_eq!(texts(&m), ["▸ a/", "▸ b/"]);
    assert_eq!(selected(&m), ["▸ a/"]);
}

/// R10.1
#[test]
fn r10_1_one_hidden_left_dock_at_250_under_the_covering_overlays_at_z_40() {
    let overlays = feature_overlays(None, no_deadline());
    assert_eq!(overlays.len(), 8);
    let covering: Vec<i32> = overlays
        .iter()
        .filter(|o| o.covers_window())
        .map(|o| o.priority())
        .collect();
    assert_eq!(covering, [400, 300], "the tree covers nothing");

    let docks: Vec<_> = overlays.iter().filter(|o| o.docks_left()).collect();
    assert_eq!(docks.len(), 1);
    assert_eq!(docks[0].priority(), 250);
    assert!(!docks[0].visible(), "the tree starts hidden");
    assert_eq!(docks[0].layer().z_order(), FILE_DOCK_Z);
    assert_eq!(FILE_DOCK_Z, 40);
}

/// R10.2
#[test]
fn r10_2_hidden_it_takes_only_its_chord() {
    let dir = TempDir::new("r10-2");
    let root = dir.root();
    for letter in ["e", "E"] {
        let (mut o, h) = hidden(&root);
        for (name, k) in [
            ("e", ch("e", M::empty())),
            ("Cmd+E", ch("e", M::SUPER)),
            ("Ctrl+Shift+E", ch("E", M::CONTROL | M::SHIFT)),
            (
                "Cmd+Ctrl+Shift+E",
                ch("E", M::SUPER | M::CONTROL | M::SHIFT),
            ),
            ("Cmd+Opt+Shift+E", ch("E", M::SUPER | M::ALT | M::SHIFT)),
            ("Esc", esc()),
        ] {
            assert_eq!(press(&mut o, &k, &root), Handled::Passthrough, "{name}");
            assert!(!o.visible() && !h.model().visible, "{name} showed the tree");
        }
        assert_eq!(
            o.on_command(&OverlayCommand::ImeCommit("a".into())),
            Handled::Passthrough
        );
        assert!(
            !o.visible() && !h.model().visible,
            "ImeCommit showed the tree"
        );

        let k = ch(letter, M::SUPER | M::SHIFT);
        assert_eq!(
            press(&mut o, &k, &root),
            Handled::Consumed,
            "the chord as {letter:?}"
        );
        assert!(o.visible() && h.model().visible, "the chord as {letter:?}");
    }
}

/// R10.3
#[test]
fn r10_3_the_chord_and_esc_close_it_and_cancel_does_not() {
    let dir = TempDir::new("r10-3");
    let root = dir.root();
    let (mut o, h) = hidden(&root);
    open(&mut o, &h, &root);

    assert_eq!(o.on_command(&OverlayCommand::Cancel), Handled::Passthrough);
    assert!(o.visible() && h.model().visible, "Cancel closed the tree");

    assert_eq!(press(&mut o, &chord(), &root), Handled::Consumed);
    assert!(!o.visible(), "the chord did not close the tree");
    assert!(!h.model().visible, "the chord left the model visible");

    open(&mut o, &h, &root);
    assert_eq!(press(&mut o, &esc(), &root), Handled::Consumed);
    assert!(!o.visible(), "Esc did not close the tree");
    assert!(!h.model().visible, "Esc left the model visible");
}

/// R10.4
#[test]
fn r10_4_a_reopened_tree_remembers_nothing() {
    let dir = TempDir::new("r10-4");
    let root = dir.root();
    let (mut o, h) = hidden(&root);
    open(&mut o, &h, &root);

    // The Given: `a` expanded and `b` selected.
    press(
        &mut o,
        &named(NamedKey::ArrowRight, KeyCode::ArrowRight),
        &root,
    );
    settle(&mut o, &h);
    let down = named(NamedKey::ArrowDown, KeyCode::ArrowDown);
    press(&mut o, &down, &root);
    press(&mut o, &down, &root);
    let m = h.model();
    assert_eq!(texts(&m), ["▾ a/", "    x.txt", "▸ b/"]);
    assert_eq!(selected(&m), ["▸ b/"]);

    press(&mut o, &esc(), &root);
    assert!(!o.visible(), "Esc did not close the tree");

    // `open` asserts the Then: `a` collapsed, and the first row selected.
    open(&mut o, &h, &root);
}
