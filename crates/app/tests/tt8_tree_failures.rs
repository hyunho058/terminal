//! The file tree's failures through the crate's public API (file-tree-browser R8). R8.5 is a
//! unit test in `crates/app/src/tree_view.rs`, because a failed spawn needs a test hook.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use app::{
    list_dir, AppCtx, AppRequest, FileTreeOverlay, KeyInput, Listing, Overlay, OverlayCommand,
    WheelDelta,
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
            "crewterm-tt8-{}-{tag}-{}",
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
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// Holds a lister until it is opened. Dropping the test's [`Release`] opens it, so a failed
/// assertion never leaves the worker blocked.
#[derive(Default)]
struct Gate {
    /// (a lister arrived, the gate is open)
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl Gate {
    /// The lister's side: arrive, then wait for the release.
    fn pass(&self) {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        s.0 = true;
        self.changed.notify_all();
        drop(self.changed.wait_timeout_while(s, WAIT, |s| !s.1));
    }

    /// The test's side: whether a lister arrived within [`WAIT`].
    fn arrived(&self) -> bool {
        let s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        self.changed
            .wait_timeout_while(s, WAIT, |s| !s.0)
            .is_ok_and(|(s, _)| s.0)
    }
}

struct Release(Arc<Gate>);

impl Drop for Release {
    fn drop(&mut self) {
        let mut s = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        s.1 = true;
        self.0.changed.notify_all();
    }
}

/// The real listing, except that the folder `name` is refused.
fn denying(name: &'static str) -> impl Fn(&Path) -> io::Result<Listing> + Send + Sync {
    move |dir| {
        if dir.ends_with(name) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        list_dir(dir)
    }
}

/// The real listing, except that reading the folder `name` panics.
fn panicking(name: &'static str) -> impl Fn(&Path) -> io::Result<Listing> + Send + Sync {
    move |dir| {
        assert!(!dir.ends_with(name), "the test's lister panics on purpose");
        list_dir(dir)
    }
}

/// The overlay and the model its layer draws.
struct Tree {
    o: FileTreeOverlay,
    h: DockHandle,
    wakes: Arc<AtomicUsize>,
}

impl Tree {
    fn new(
        home: Option<PathBuf>,
        list: impl Fn(&Path) -> io::Result<Listing> + Send + Sync + 'static,
    ) -> Tree {
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let h = DockHandle::new();
        let o = FileTreeOverlay::new(wake, h.clone())
            .with_home(home)
            .with_lister(list);
        Tree { o, h, wakes }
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

    fn open_folder(&mut self, path: &Path) {
        self.o.on_command(&OverlayCommand::OpenFolder {
            path: path.to_path_buf(),
        });
    }

    /// ↓ until `text` is selected.
    fn select(&mut self, text: &str) {
        self.key(&named(NamedKey::Home));
        for _ in 0..20 {
            if selected(&self.h.model()) == [text] {
                return;
            }
            self.key(&named(NamedKey::ArrowDown));
        }
        panic!("{text:?} cannot be selected: {:?}", self.h.model());
    }

    /// Wait for the wake count to reach `n`, for at most [`WAIT`], **without** polling.
    fn wait_wakes(&self, n: usize, what: &str) {
        let deadline = Instant::now() + WAIT;
        while self.wakes() < n {
            assert!(Instant::now() < deadline, "no wake within 5 s: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wakes(&self) -> usize {
        self.wakes.load(Ordering::SeqCst)
    }

    /// Poll for 200 ms: long enough for a wrongly started listing to show.
    fn poll_a_while(&mut self) {
        let end = Instant::now() + Duration::from_millis(200);
        while Instant::now() < end {
            self.o.poll();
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

fn cmd(s: &str) -> KeyInput {
    key(Key::Character(s.into()), None, M::SUPER)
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

/// R8.1
#[test]
fn r8_1_opening_shows_loading_until_the_tree_arrives() {
    let t = Temp::new("r8-1");
    t.file("f.txt");
    let gate = Arc::new(Gate::default());
    let release = Release(Arc::clone(&gate));
    let held = Arc::clone(&gate);
    let mut tree = Tree::new(Some(t.home.clone()), move |dir| {
        held.pass();
        list_dir(dir)
    });

    tree.chord(Some(&t.root));
    assert!(tree.h.model().visible, "the chord did not open the tree");
    assert!(gate.arrived(), "the root was never listed");
    tree.o.poll();
    let m = tree.h.model();
    assert!(m.visible);
    assert_eq!(m.message.as_deref(), Some("Loading…"));
    assert_eq!(m.root, "", "no title row before the tree");

    drop(release);
    tree.settle();
    let m = tree.h.model();
    assert_eq!(m.message, None);
    assert_eq!(texts(&m), ["  f.txt"]);
}

/// R8.2 for one failure: `open` it, read `message`, and see that only Esc and the chord act.
fn assert_root_failure(mut tree: Tree, open: impl Fn(&mut Tree), message: &str) {
    open(&mut tree);
    tree.settle();
    let before = tree.h.model();
    assert_eq!(before.message.as_deref(), Some(message));

    for (name, k) in [
        ("↓", named(NamedKey::ArrowDown)),
        ("Enter", named(NamedKey::Enter)),
        ("Cmd+C", cmd("c")),
        ("Cmd+R", cmd("r")),
    ] {
        assert_eq!(tree.key(&k), [], "{name} on {message:?}");
        assert_eq!(tree.h.model(), before, "{name} on {message:?}");
    }
    tree.poll_a_while();
    assert_eq!(tree.h.model(), before, "later, on {message:?}");

    tree.key(&named(NamedKey::Escape));
    assert!(!tree.o.visible(), "Esc closes {message:?}");

    open(&mut tree);
    tree.settle();
    assert_eq!(tree.h.model().message.as_deref(), Some(message));
    tree.key(&chord());
    assert!(!tree.o.visible(), "the chord closes {message:?}");
}

/// R8.2
#[test]
fn r8_2_no_cwd_and_no_home_says_no_folder_to_show() {
    let tree = Tree::new(None, list_dir);
    assert_root_failure(tree, |tree| tree.chord(None), "No folder to show");
}

/// R8.2
#[test]
fn r8_2_a_missing_root_says_folder_not_found() {
    let t = Temp::new("r8-2-gone");
    let path = t.root.join("gone");
    let tree = Tree::new(Some(t.home.clone()), list_dir);
    assert_root_failure(
        tree,
        |tree| tree.open_folder(&path),
        "Folder not found: gone",
    );
}

/// R8.2
#[test]
fn r8_2_a_file_as_the_root_says_not_a_folder() {
    let t = Temp::new("r8-2-file");
    let path = t.file("f.txt");
    let tree = Tree::new(Some(t.home.clone()), list_dir);
    assert_root_failure(tree, |tree| tree.open_folder(&path), "Not a folder: f.txt");
}

/// R8.2
#[test]
fn r8_2_an_unreadable_root_says_why() {
    let t = Temp::new("r8-2-locked");
    t.dir("locked");
    let path = t.root.join("locked");
    let tree = Tree::new(Some(t.home.clone()), denying("locked"));
    assert_root_failure(
        tree,
        |tree| tree.open_folder(&path),
        "Cannot read locked: permission denied",
    );
}

/// R8.3
#[test]
fn r8_3_an_unreadable_subfolder_shows_its_reason_in_the_tree() {
    let t = Temp::new("r8-3");
    t.dir("a");
    t.dir("b");
    t.file("f.txt");
    let mut tree = Tree::new(Some(t.home.clone()), denying("a"));
    tree.chord(Some(&t.root));
    tree.settle();
    assert_eq!(texts(&tree.h.model()), ["▸ a/", "▸ b/", "  f.txt"]);

    tree.select("▸ a/");
    tree.key(&named(NamedKey::ArrowRight));
    tree.settle();
    assert_eq!(
        texts(&tree.h.model()),
        [
            "▾ a/",
            "    Cannot read: permission denied",
            "▸ b/",
            "  f.txt"
        ]
    );
}

/// R8.4, before the tree
#[test]
fn r8_4_a_worker_that_dies_on_the_root_is_reported() {
    let t = Temp::new("r8-4-root");
    let mut tree = Tree::new(Some(t.home.clone()), panicking("proj"));
    let before = tree.wakes();
    tree.open_folder(&t.root);
    assert!(tree.o.visible(), "OpenFolder did not open the tree");

    // No poll here: in the app, only this wake makes one happen.
    tree.wait_wakes(before + 1, "the worker died on the root");
    tree.o.poll();
    assert_eq!(tree.h.model().message.as_deref(), Some("Cannot read proj"));
}

/// R8.4, after the tree
#[test]
fn r8_4_a_worker_that_dies_after_the_tree_is_reported_in_it() {
    let t = Temp::new("r8-4-sub");
    for d in ["a", "b", "c"] {
        t.dir(d);
    }
    t.file("b/in.txt");
    let mut tree = Tree::new(Some(t.home.clone()), panicking("a"));
    tree.chord(Some(&t.root));
    tree.settle();
    tree.select("▸ b/");
    tree.key(&named(NamedKey::ArrowRight));
    tree.settle();
    assert_eq!(
        texts(&tree.h.model()),
        ["▸ a/", "▾ b/", "    in.txt", "▸ c/"]
    );
    // The worker wakes after each send, so a polled result may precede its own wake. Let both
    // results' wakes land, or a late one would pass for the dying worker's.
    tree.wait_wakes(2, "the tree and b's listing");

    tree.select("▸ a/");
    let before = tree.wakes();
    tree.key(&named(NamedKey::ArrowRight));
    tree.wait_wakes(before + 1, "the worker died on a");
    tree.o.poll();
    let m = tree.h.model();
    assert_eq!(m.note, "listing stopped", "the title row's note");
    assert_eq!(
        texts(&m),
        ["▾ a/", "    listing stopped", "▾ b/", "    in.txt", "▸ c/"]
    );

    tree.select("▸ c/");
    tree.key(&named(NamedKey::ArrowRight));
    tree.settle();
    let stopped = [
        "▾ a/",
        "    listing stopped",
        "▾ b/",
        "    in.txt",
        "▾ c/",
        "    listing stopped",
    ];
    assert_eq!(texts(&tree.h.model()), stopped);

    tree.key(&cmd("r"));
    tree.poll_a_while();
    let m = tree.h.model();
    assert_eq!(texts(&m), stopped, "Cmd+R does nothing");
    assert_eq!(m.note, "listing stopped", "the title row's note");
}

/// R8.6
#[test]
fn r8_6_tiny_windows_do_not_panic() {
    let t = Temp::new("r8-6");
    let names: Vec<String> = (0..10).map(|i| format!("f{i}.txt")).collect();
    for n in &names {
        t.file(n);
    }
    let all: Vec<String> = names.iter().map(|n| format!("  {n}")).collect();
    let mut tree = Tree::new(Some(t.home.clone()), list_dir);
    tree.chord(Some(&t.root));
    tree.settle();
    assert_eq!(texts(&tree.h.model()), all);

    // Bands from nothing to one entry row high, and from nothing to 2 px wide.
    for h in [0.0, 50.0, 90.0, 119.0, 120.0] {
        for w in [0.0, 1.0, 2.0] {
            let (cols, rows) = (w, h);
            let check = |tree: &Tree, step: &str| {
                if h < 120.0 {
                    let m = tree.h.model();
                    assert_eq!(m.rows, [], "{step} at {cols} x {rows}");
                }
            };
            tree.o
                .on_command(&OverlayCommand::DockGeometry(DockGeom { w, h, ..DOCK }));
            check(&tree, "the resize");
            tree.key(&named(NamedKey::ArrowDown));
            check(&tree, "↓");
            tree.key(&named(NamedKey::PageDown));
            check(&tree, "PageDown");
            let mut pty: Vec<u8> = Vec::new();
            tree.o
                .on_press([0.5, 93.0], &mut AppCtx::new(&mut pty, 1, 0, None));
            check(&tree, "the press");
            tree.o.on_wheel(WheelDelta::Lines(-1.0), 20.0);
            check(&tree, "the wheel");
            tree.key(&named(NamedKey::Home));
            check(&tree, "Home");
        }
    }

    tree.o.on_command(&OverlayCommand::DockGeometry(DOCK));
    let m = tree.h.model();
    assert_eq!(texts(&m), all);
    assert_eq!(selected(&m), ["  f0.txt"], "Home was the last key");
}
