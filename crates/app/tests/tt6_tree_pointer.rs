//! The file tree's pointer through the crate's public API (file-tree-browser R6). Every test
//! drives a real `FileTreeOverlay` over a real temp folder and reads the published model.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{
    AppCtx, AppRequest, FileTreeOverlay, Handled, KeyInput, Overlay, OverlayCommand, WheelDelta,
};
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

/// The middle of the first entry row: the rows start under the 48 px strip and the 30 px
/// title row.
const ROW_0: [f32; 2] = [50.0, 78.0 + 15.0];
/// The middle of the second.
const ROW_1: [f32; 2] = [50.0, 78.0 + 45.0];

/// A temp folder `{unique}/proj`. The tree's root is `proj`, and `home` is its parent, so the
/// header reads `~/proj` and the walk for `.git` stops there.
struct Temp {
    home: PathBuf,
    root: PathBuf,
}

impl Temp {
    fn new(tag: &str) -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let home = std::env::temp_dir().join(format!(
            "crewterm-tt6-{}-{tag}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(home.join("proj")).expect("create temp dir");
        // `/var` is a symlink on macOS: use the real path everywhere.
        let home = home.canonicalize().expect("canonical temp dir");
        let root = home.join("proj");
        Temp { home, root }
    }

    fn file(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        std::fs::write(&path, "x\n").expect("write temp file");
        path
    }

    fn dir(&self, name: &str) {
        std::fs::create_dir(self.root.join(name)).expect("create folder");
    }

    /// `n` files, `f000.txt` and up.
    fn numbered(&self, n: usize) {
        for i in 0..n {
            self.file(&format!("f{i:03}.txt"));
        }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// The overlay and the model its layer draws.
struct Tree {
    o: FileTreeOverlay,
    h: DockHandle,
}

impl Tree {
    fn new(home: PathBuf) -> Tree {
        let h = DockHandle::new();
        let o = FileTreeOverlay::new(Arc::new(|| {}), h.clone()).with_home(Some(home));
        Tree { o, h }
    }

    /// Open `t`'s root by the chord and settle.
    fn opened(t: &Temp) -> Tree {
        let mut tree = Tree::new(t.home.clone());
        tree.chord(Some(&t.root));
        tree.settle();
        tree
    }

    /// Send the chord from `cwd`, after the window's size.
    fn chord(&mut self, cwd: Option<&Path>) {
        self.o.on_command(&OverlayCommand::DockGeometry(DOCK));
        self.key_from(&chord(), cwd);
    }

    fn key_from(&mut self, input: &KeyInput, cwd: Option<&Path>) -> Vec<AppRequest> {
        let mut pty: Vec<u8> = Vec::new();
        let mut ctx = AppCtx::new(&mut pty, 1, 0, cwd.map(Path::to_path_buf));
        self.o.on_key(input, &mut ctx);
        ctx.take_requests()
    }

    fn key(&mut self, input: &KeyInput) -> Vec<AppRequest> {
        self.key_from(input, None)
    }

    /// Poll until nothing reads `Loading…`, for at most [`WAIT`]. The tree must be open: a
    /// hidden one would settle at once.
    fn settle(&mut self) {
        assert!(self.o.visible(), "the tree is not open");
        let deadline = Instant::now() + WAIT;
        loop {
            self.o.poll();
            let m = self.h.model();
            if !is_loading(&m) {
                return;
            }
            assert!(Instant::now() < deadline, "never settled: {m:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn press(&mut self, point: [f32; 2]) -> (Handled, Vec<AppRequest>) {
        let mut pty: Vec<u8> = Vec::new();
        let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
        let handled = self.o.on_press(point, &mut ctx);
        (handled, ctx.take_requests())
    }
}

fn key(key: Key, text: Option<&str>, mods: M) -> KeyInput {
    KeyInput {
        key,
        text: text.map(str::to_owned),
        mods,
        physical: PhysicalKey::Code(KeyCode::KeyE),
    }
}

fn named(k: NamedKey) -> KeyInput {
    key(Key::Named(k), None, M::empty())
}

fn chord() -> KeyInput {
    key(Key::Character("E".into()), None, M::SUPER | M::SHIFT)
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

/// The texts of the published rows tinted as selected.
fn selected(m: &DockModel) -> Vec<String> {
    m.rows.iter().filter(|r| r.selected).map(row_text).collect()
}

fn is_loading(m: &DockModel) -> bool {
    m.message.as_deref() == Some("Loading…") || texts(m).iter().any(|t| t.contains("Loading…"))
}

/// R6.1
#[test]
fn r6_1_a_press_on_a_folder_selects_and_toggles_it() {
    let t = Temp::new("r6-1");
    t.dir("a");
    t.dir("b");
    t.file("b/in.txt");
    let mut tree = Tree::opened(&t);
    let m = tree.h.model();
    assert_eq!(texts(&m), ["▸ a/", "▸ b/"]);
    assert_eq!(selected(&m), ["▸ a/"]);

    tree.press(ROW_1);
    tree.settle();
    let m = tree.h.model();
    assert_eq!(texts(&m), ["▸ a/", "▾ b/", "    in.txt"]);
    assert_eq!(selected(&m), ["▾ b/"]);

    tree.press(ROW_1);
    tree.settle();
    let m = tree.h.model();
    assert_eq!(texts(&m), ["▸ a/", "▸ b/"]);
    assert_eq!(selected(&m), ["▸ b/"]);
}

/// R6.2
#[test]
fn r6_2_a_press_on_a_file_selects_it_and_asks_to_open_it() {
    let t = Temp::new("r6-2");
    let path = t.file("f.txt");
    let mut tree = Tree::opened(&t);
    assert_eq!(texts(&tree.h.model()), ["  f.txt"]);

    let (_, requests) = tree.press(ROW_0);
    assert_eq!(requests, [AppRequest::OpenFile(path)]);
    assert_eq!(selected(&tree.h.model()), ["  f.txt"]);
}

/// R6.2's "selects it", on a file that was not already selected.
#[test]
fn r6_2_a_press_moves_the_selection_to_the_pressed_file() {
    let t = Temp::new("r6-2-move");
    t.file("f.txt");
    let second = t.file("g.txt");
    let mut tree = Tree::opened(&t);
    assert_eq!(selected(&tree.h.model()), ["  f.txt"]);

    let (_, requests) = tree.press(ROW_1);
    assert_eq!(requests, [AppRequest::OpenFile(second)]);
    assert_eq!(selected(&tree.h.model()), ["  g.txt"]);
}

/// R6.3
#[test]
fn r6_3_a_press_on_the_strip_the_title_or_below_the_last_row_does_nothing() {
    let t = Temp::new("r6-3");
    t.dir("a");
    t.file("f.txt");
    let mut tree = Tree::opened(&t);
    let before = tree.h.model();
    assert_eq!(texts(&before), ["▸ a/", "  f.txt"]);

    // The files tab, the title row, and the fifth row's place under two rows.
    for point in [[20.0, 20.0], [50.0, 60.0], [50.0, 78.0 + 4.5 * 30.0]] {
        let (handled, requests) = tree.press(point);
        assert_eq!(handled, Handled::Consumed, "{point:?}");
        assert_eq!(requests, [], "{point:?}");
        assert_eq!(tree.h.model(), before, "{point:?}");
    }
}

/// R6.4
#[test]
fn r6_4_the_wheel_scrolls_three_rows_a_notch_and_leaves_the_selection() {
    let t = Temp::new("r6-4");
    t.numbered(100);
    let mut tree = Tree::opened(&t);
    let m = tree.h.model();
    assert_eq!(m.rows.len(), 30, "a full text area");
    assert_eq!(selected(&m), ["  f000.txt"]);

    for (lines, top) in [
        (-1.0, "  f003.txt"),
        (100.0, "  f000.txt"),
        (-1000.0, "  f070.txt"),
    ] {
        tree.o.on_wheel(WheelDelta::Lines(lines), 20.0);
        assert_eq!(texts(&tree.h.model())[0], top, "after Lines({lines})");
    }

    tree.key(&named(NamedKey::ArrowDown));
    let m = tree.h.model();
    assert_eq!(selected(&m), ["  f001.txt"]);
    assert_eq!(texts(&m)[0], "  f001.txt", "the least scroll that shows it");
}

/// R6.5
#[test]
fn r6_5_hover_and_release_change_nothing() {
    let t = Temp::new("r6-5");
    t.dir("a");
    t.dir("b");
    let mut tree = Tree::opened(&t);
    assert_eq!(texts(&tree.h.model()), ["▸ a/", "▸ b/"]);
    let before = tree.h.model().revision;

    tree.o.on_hover(Some(ROW_1));
    assert_eq!(tree.h.model().revision, before, "hover on a row");
    tree.o.on_hover(None);
    assert_eq!(tree.h.model().revision, before, "hover out");
    tree.o.on_release(ROW_1);
    assert_eq!(tree.h.model().revision, before, "release");
}
