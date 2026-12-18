//! The file tree under the file viewer, and the window size reaching both, through the
//! crate's public API (file-tree-browser R7; R7.5 is checked by hand).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{
    AppCtx, AppRequest, FileTreeOverlay, FileViewerOverlay, Handled, KeyInput, Overlay,
    OverlayCommand, OverlayHost, WindowCells,
};
use renderer::file_dock::{DockGeom, DockHandle, DockModel, DockRow, DockRowKind};
use renderer::file_view_model::FileViewHandle;
use winit::keyboard::{Key, KeyCode, ModifiersState as M, NamedKey, PhysicalKey};

/// The bounded wait for the worker.
const WAIT: Duration = Duration::from_secs(5);
/// The window, for the viewer: 80 x 31 cells of 10 x 20 px.
const CELLS: WindowCells = WindowCells {
    cols: 80,
    rows: 31,
    cell: [10.0, 20.0],
};
/// A band of 30 entry rows: the strip, the title row, then 30 rows of 30 px.
const DOCK: DockGeom = DockGeom {
    x: 0.0,
    w: 300.0,
    h: 990.0,
    scale: 1.0,
};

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
            "crewterm-tt7-{}-{tag}-{}",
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

/// R7.1
#[test]
fn r7_1_enter_on_a_file_queues_one_open_request_and_keeps_the_tree() {
    let t = Temp::new("r7-1");
    let file = t.file("f.txt");
    let link = t.root.join("lf");
    std::os::unix::fs::symlink("f.txt", &link).expect("symlink");
    let mut tree = Tree::opened(&t);
    let m = tree.h.model();
    assert_eq!(texts(&m), ["  f.txt", "  lf → f.txt"]);
    assert_eq!(selected(&m), ["  f.txt"]);

    let enter = named(NamedKey::Enter);
    assert_eq!(tree.key(&enter), [AppRequest::OpenFile(file)]);
    assert!(tree.o.visible());

    tree.key(&named(NamedKey::ArrowDown));
    assert_eq!(selected(&tree.h.model()), ["  lf → f.txt"]);
    assert_eq!(tree.key(&enter), [AppRequest::OpenFile(link)]);
    assert!(tree.o.visible());
}

/// R7.2: the dock's band goes to the tree, open or not, and the window's cells to the
/// viewer; neither takes the other's.
#[test]
fn r7_2_the_band_reaches_the_tree_and_the_cells_the_viewer() {
    let t = Temp::new("r7-2");
    let tree = Tree::new(t.home.clone());
    let mut tree_o = tree.o;
    let mut viewer = FileViewerOverlay::new(Arc::new(|| {}), FileViewHandle::new());
    let band = OverlayCommand::DockGeometry(DOCK);
    let cells = OverlayCommand::WindowCells(CELLS);
    assert!(!tree_o.visible(), "the Given: a hidden tree");
    assert_eq!(tree_o.on_command(&band), Handled::Consumed);
    assert_eq!(tree_o.on_command(&cells), Handled::Passthrough);
    assert_eq!(viewer.on_command(&band), Handled::Passthrough);
    assert_eq!(viewer.on_command(&cells), Handled::Consumed);
}

/// Send a key to the host, as the app does.
fn dispatch(host: &mut OverlayHost, input: &KeyInput, cwd: Option<&Path>) {
    let mut pty: Vec<u8> = Vec::new();
    let mut ctx = AppCtx::new(&mut pty, 1, 0, cwd.map(Path::to_path_buf));
    host.dispatch(input, &mut ctx);
}

/// Poll every overlay until `h` shows rows, for at most [`WAIT`].
fn poll_host_until_rows(host: &mut OverlayHost, h: &DockHandle) {
    let deadline = Instant::now() + WAIT;
    loop {
        host.poll_all();
        let m = h.model();
        if !m.rows.is_empty() && !is_loading(&m) {
            return;
        }
        assert!(Instant::now() < deadline, "no rows arrived: {m:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// R7.3
#[test]
fn r7_3_esc_in_a_viewer_above_the_tree_leaves_the_tree_as_it_was() {
    let t = Temp::new("r7-3");
    t.numbered(100);
    let tree = Tree::new(t.home.clone());
    let tree_h = tree.h.clone();
    let viewer_h = FileViewHandle::new();
    let mut host = OverlayHost::default();
    host.register(Box::new(tree.o));
    host.register(Box::new(FileViewerOverlay::new(
        Arc::new(|| {}),
        viewer_h.clone(),
    )));

    host.command(&OverlayCommand::DockGeometry(DOCK));
    dispatch(&mut host, &chord(), Some(&t.root));
    assert!(tree_h.model().visible, "the chord did not open the tree");
    poll_host_until_rows(&mut host, &tree_h);
    for _ in 0..40 {
        dispatch(&mut host, &named(NamedKey::ArrowDown), None);
    }
    let before = tree_h.model();
    assert_eq!(selected(&before), ["  f040.txt"], "the Given: a selection");
    assert_eq!(texts(&before)[0], "  f011.txt", "the Given: scrolled");

    host.command(&OverlayCommand::OpenFile {
        path: t.root.join("f040.txt"),
        line: None,
        col: None,
        cells: CELLS,
    });
    assert!(viewer_h.model().visible, "the Given: the viewer is open");
    let deadline = Instant::now() + WAIT;
    while viewer_h.model().rows.is_empty() {
        assert!(
            Instant::now() < deadline,
            "the viewer never showed the file"
        );
        host.poll_all();
        std::thread::sleep(Duration::from_millis(5));
    }

    dispatch(&mut host, &named(NamedKey::Escape), None);
    assert!(!viewer_h.model().visible, "the first Esc hides the viewer");
    assert!(host.left_dock_visible(), "the tree is still open");
    assert_eq!(tree_h.model(), before);

    dispatch(&mut host, &named(NamedKey::Escape), None);
    assert!(!tree_h.model().visible, "the second Esc hides the tree");
    assert!(!host.left_dock_visible());
}

/// R7.4
#[test]
fn r7_4_a_resize_clamps_the_scroll_and_keeps_an_on_screen_selection_on_screen() {
    let t = Temp::new("r7-4");
    t.numbered(100);
    let mut tree = Tree::opened(&t);
    tree.key(&named(NamedKey::End));
    let m = tree.h.model();
    assert_eq!(selected(&m), ["  f099.txt"]);
    assert_eq!(m.rows.len(), 30);

    let mut resize = |rows: f32| {
        let h = 78.0 + 12.0 + rows * 30.0;
        tree.o
            .on_command(&OverlayCommand::DockGeometry(DockGeom { h, ..DOCK }));
        tree.h.model()
    };
    let m = resize(10.0);
    assert_eq!(m.rows.len(), 10, "a band of 10 rows");
    assert_eq!(selected(&m), ["  f099.txt"], "still on screen");

    let m = resize(200.0);
    assert_eq!(texts(&m)[0], "  f000.txt");
    assert_eq!(selected(&m), ["  f099.txt"]);
}
