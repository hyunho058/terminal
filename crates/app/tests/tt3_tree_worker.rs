//! file-tree-browser R3: folders are read on expand, on the worker, and stale work is
//! dropped (D4). Every lister here reads real temp folders through `list_dir`; some record
//! their calls, and some block inside one folder until the test releases them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use app::{list_dir, AppCtx, FileTreeOverlay, Handled, KeyInput, Overlay, OverlayCommand};
use renderer::file_dock::{DockGeom, DockHandle, DockModel, DockRow, DockRowKind};
use winit::keyboard::{Key, KeyCode, ModifiersState as M, NamedKey, PhysicalKey};

/// The bounded wait for the worker.
const WAIT: Duration = Duration::from_secs(5);
/// The spec's "200 ms": long enough for a result that must not arrive.
const QUIET: Duration = Duration::from_millis(200);
/// A band of 30 entry rows: the strip, the title row, then 30 rows of 30 px.
const DOCK: DockGeom = DockGeom {
    x: 0.0,
    w: 300.0,
    h: 990.0,
    scale: 1.0,
};

/// RAII temporary directory. Its path is canonical, so `/var` and `/private/var` never mix.
struct TempDir(PathBuf);

impl TempDir {
    /// A fresh folder holding the given `files`, with their folders.
    fn with(files: &[&str]) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cw-tt3-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let tmp = TempDir(dir.canonicalize().expect("canonical temp dir"));
        for rel in files {
            let path = tmp.0.join(rel);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("create folder");
            std::fs::write(&path, "x").expect("write temp file");
        }
        tmp
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Holds the lister inside one folder. `(entered, released)`.
#[derive(Default)]
struct Gate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl Gate {
    /// The lister's side: report the arrival, then wait for the release.
    fn hold(&self) {
        let mut s = lock(&self.state);
        s.0 = true;
        self.changed.notify_all();
        // Longer than any test's own waits; the guard below releases long before.
        let _ = self
            .changed
            .wait_timeout_while(s, WAIT * 4, |s| !s.1)
            .unwrap_or_else(PoisonError::into_inner);
    }

    fn release(&self) {
        lock(&self.state).1 = true;
        self.changed.notify_all();
    }
}

/// The test's side of a [`Gate`]. Dropping it releases the lister, so a failed assertion
/// leaves no thread blocked.
struct Held(Arc<Gate>);

impl Held {
    fn new() -> Held {
        Held(Arc::default())
    }

    fn wait_entered(&self) {
        let (s, _) = self
            .0
            .changed
            .wait_timeout_while(lock(&self.0.state), WAIT, |s| !s.0)
            .unwrap_or_else(PoisonError::into_inner);
        assert!(s.0, "the lister was not called on the held folder in 5 s");
    }

    fn release(&self) {
        self.0.release();
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// One `list` call: the folder, and the name of the thread it ran on.
type Call = (PathBuf, Option<String>);

/// An overlay rooted at a temp folder `p`, with what its worker did.
struct Tree {
    o: FileTreeOverlay,
    h: DockHandle,
    wakes: Arc<AtomicUsize>,
    calls: Arc<Mutex<Vec<Call>>>,
    root: PathBuf,
}

impl Tree {
    /// Open `{tmp}/p` with the chord and settle. Home is `tmp`, so `p` is the root. `held`
    /// blocks the lister inside the named folder of `p`.
    fn open(tmp: &TempDir, held: Option<(&str, &Held)>) -> Tree {
        let root = tmp.0.join("p");
        let wakes = Arc::new(AtomicUsize::new(0));
        let calls: Arc<Mutex<Vec<Call>>> = Arc::default();
        let h = DockHandle::new();
        let counted = Arc::clone(&wakes);
        let log = Arc::clone(&calls);
        let gate = held.map(|(name, held)| (root.join(name), Arc::clone(&held.0)));
        let o = FileTreeOverlay::new(
            Arc::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            }),
            h.clone(),
        )
        .with_home(Some(tmp.0.clone()))
        .with_lister(move |dir: &Path| {
            let thread = std::thread::current().name().map(str::to_owned);
            lock(&log).push((dir.to_path_buf(), thread));
            if let Some((_, gate)) = gate.as_ref().filter(|(held, _)| held == dir) {
                gate.hold();
            }
            list_dir(dir)
        });
        let mut t = Tree {
            o,
            h,
            wakes,
            calls,
            root,
        };
        t.o.on_command(&OverlayCommand::DockGeometry(DOCK));
        t.key(Key::Character("E".into()), M::SUPER | M::SHIFT);
        assert!(
            t.o.visible() && t.h.model().visible,
            "the chord shows the tree"
        );
        t.settle();
        t
    }

    fn key(&mut self, key: Key, mods: M) {
        let input = KeyInput {
            key,
            text: None,
            mods,
            physical: PhysicalKey::Code(KeyCode::KeyA),
        };
        let mut pty: Vec<u8> = Vec::new();
        let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
        ctx.active_cwd = Some(self.root.clone());
        let handled = self.o.on_key(&input, &mut ctx);
        assert_eq!(handled, Handled::Consumed, "{input:?} is the tree's");
    }

    fn press(&mut self, key: NamedKey) {
        self.key(Key::Named(key), M::empty());
    }

    fn expand(&mut self) {
        self.press(NamedKey::ArrowRight);
    }

    fn collapse(&mut self) {
        self.press(NamedKey::ArrowLeft);
    }

    fn refresh(&mut self) {
        self.key(Key::Character("r".into()), M::SUPER);
    }

    /// Poll until `done` holds of the published model, for at most [`WAIT`].
    fn poll_until(&mut self, what: &str, done: impl Fn(&DockModel) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            self.o.poll();
            let m = self.h.model();
            if done(&m) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {m:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Poll until no row and no message reads `Loading…`.
    fn settle(&mut self) {
        self.poll_until("the tree to settle", |m| !loading(m));
    }

    fn texts(&self) -> Vec<String> {
        self.h.model().rows.iter().map(row_text).collect()
    }

    /// The selected row's text.
    fn selected(&self) -> Vec<String> {
        let m = self.h.model();
        m.rows.iter().filter(|r| r.selected).map(row_text).collect()
    }

    /// How many times `dir` was listed.
    fn times_listed(&self, dir: &Path) -> usize {
        lock(&self.calls).iter().filter(|c| c.0 == dir).count()
    }
}

/// Whether a row or the message reads `Loading…`.
fn loading(m: &DockModel) -> bool {
    m.message.as_deref() == Some("Loading…") || any_row_loading(m)
}

fn any_row_loading(m: &DockModel) -> bool {
    m.rows.iter().any(|r| row_text(r).trim() == "Loading…")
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

#[test]
fn r3_1_only_expanded_folders_are_listed_and_only_on_the_file_tree_thread() {
    let tmp = TempDir::with(&["p/a/x.rs", "p/b/y.rs"]);
    let mut t = Tree::open(&tmp, None);
    assert_eq!(t.texts(), ["▸ a/", "▸ b/"]);
    t.expand();
    t.settle();
    assert_eq!(t.texts(), ["▾ a/", "    x.rs", "▸ b/"]);

    let thread = || Some("file-tree".to_owned());
    assert_eq!(
        *lock(&t.calls),
        [(t.root.clone(), thread()), (t.root.join("a"), thread())],
        "the root, then a"
    );
}

/// Expand `a` and then its subfolder `n`, leaving `n` selected. `a` holds `n/deep.txt` and
/// whatever `rest` names.
fn expand_a_and_n(t: &mut Tree, rest: &[&str]) {
    assert_eq!(t.texts(), ["▸ a/"]);
    t.expand();
    t.settle();
    t.press(NamedKey::ArrowDown);
    assert_eq!(t.selected(), ["  ▸ n/"]);
    t.expand();
    t.settle();
    let mut want = vec!["▾ a/", "  ▾ n/", "      deep.txt"];
    want.extend(rest);
    assert_eq!(t.texts(), want, "the Given: a and n expanded");
}

#[test]
fn r3_2_re_expanding_reads_the_folder_again_with_nested_folders_collapsed() {
    let tmp = TempDir::with(&["p/a/n/deep.txt"]);
    let mut t = Tree::open(&tmp, None);
    expand_a_and_n(&mut t, &[]);

    t.press(NamedKey::ArrowUp);
    t.collapse();
    assert_eq!(t.texts(), ["▸ a/"]);
    std::fs::write(t.root.join("a/new.txt"), "x").expect("write new.txt");
    t.expand();
    t.settle();
    assert_eq!(t.texts(), ["▾ a/", "  ▸ n/", "    new.txt"]);
}

#[test]
fn r3_3_a_listing_that_lands_after_its_folder_was_collapsed_changes_nothing() {
    let tmp = TempDir::with(&["p/a/x.rs", "p/b/y.rs"]);
    let held = Held::new();
    let mut t = Tree::open(&tmp, Some(("a", &held)));
    assert_eq!(t.texts(), ["▸ a/", "▸ b/"]);
    let before = t.h.model().rows;

    t.expand();
    held.wait_entered();
    assert_eq!(t.texts(), ["▾ a/", "    Loading…", "▸ b/"]);
    t.collapse();
    held.release();
    let until = Instant::now() + QUIET;
    while Instant::now() < until {
        t.o.poll();
        assert_eq!(t.h.model().rows, before);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn r3_4_the_queue_holds_at_most_one_waiting_job_per_folder() {
    let tmp = TempDir::with(&["p/a/x.rs", "p/b/y.rs"]);
    let held = Held::new();
    let mut t = Tree::open(&tmp, Some(("b", &held)));
    assert_eq!(t.texts(), ["▸ a/", "▸ b/"]);
    t.press(NamedKey::ArrowDown);
    t.expand();
    held.wait_entered();

    t.press(NamedKey::ArrowUp);
    for _ in 0..4 {
        t.expand();
        t.collapse();
    }
    t.expand();
    assert_eq!(
        t.texts(),
        ["▾ a/", "    Loading…", "▾ b/", "    Loading…"],
        "the Given: a waits behind b"
    );
    held.release();
    t.settle();
    assert_eq!(t.texts(), ["▾ a/", "    x.rs", "▾ b/", "    y.rs"]);
    assert_eq!(t.times_listed(&t.root.join("a")), 1);
}

#[test]
fn r3_5_cmd_r_merges_fresh_listings_into_the_tree() {
    let tmp = TempDir::with(&["p/a/n/deep.txt", "p/a/old.txt"]);
    let mut t = Tree::open(&tmp, None);
    expand_a_and_n(&mut t, &["    old.txt"]);
    t.press(NamedKey::End);
    assert_eq!(t.selected(), ["    old.txt"]);

    std::fs::remove_file(t.root.join("a/old.txt")).expect("delete old.txt");
    std::fs::write(t.root.join("a/new.txt"), "x").expect("write new.txt");
    t.refresh();
    assert!(
        !any_row_loading(&t.h.model()),
        "old rows stay: {:?}",
        t.texts()
    );
    t.poll_until("new.txt", |m| {
        assert!(!loading(m), "a refresh showed Loading…: {m:?}");
        m.rows.iter().any(|r| row_text(r) == "    new.txt")
    });
    assert_eq!(
        t.texts(),
        ["▾ a/", "  ▾ n/", "      deep.txt", "    new.txt"]
    );
    assert_eq!(t.selected(), ["▾ a/"]);
}

#[test]
fn r3_6_cmd_r_is_ignored_while_a_listing_is_awaited() {
    let tmp = TempDir::with(&["p/a/x.rs", "p/b/y.rs"]);
    let held = Held::new();
    let mut t = Tree::open(&tmp, Some(("a", &held)));
    assert_eq!(t.texts(), ["▸ a/", "▸ b/"]);
    t.expand();
    held.wait_entered();
    for _ in 0..5 {
        t.refresh();
    }
    held.release();
    t.settle();
    assert_eq!(t.texts(), ["▾ a/", "    x.rs", "▸ b/"]);

    // The queue is first-in, first-out, so once b has landed a queued refresh would have run.
    t.press(NamedKey::End);
    t.expand();
    t.settle();
    assert_eq!(t.texts(), ["▾ a/", "    x.rs", "▾ b/", "    y.rs"]);
    assert_eq!(t.times_listed(&t.root), 1, "the root");
    assert_eq!(t.times_listed(&t.root.join("a")), 1, "a");
}

#[test]
fn r3_7_nothing_is_listed_or_sent_after_a_close() {
    let tmp = TempDir::with(&["p/a/x.rs", "p/b/y.rs"]);
    let held = Held::new();
    let mut t = Tree::open(&tmp, Some(("a", &held)));
    assert_eq!(t.texts(), ["▸ a/", "▸ b/"]);
    t.expand();
    held.wait_entered();
    t.press(NamedKey::End);
    t.expand();
    assert_eq!(
        t.texts(),
        ["▾ a/", "    Loading…", "▾ b/", "    Loading…"],
        "the Given: b waits behind a"
    );

    t.press(NamedKey::Escape);
    assert!(!t.o.visible(), "Esc closes the tree");
    let wakes = t.wakes.load(Ordering::SeqCst);
    held.release();
    std::thread::sleep(QUIET);
    assert_eq!(t.times_listed(&t.root.join("b")), 0, "b was listed");
    assert_eq!(
        t.wakes.load(Ordering::SeqCst),
        wakes,
        "the worker woke the app"
    );
}

#[test]
fn r3_8_a_refresh_whose_root_fails_replaces_the_tree_with_the_message() {
    let tmp = TempDir::with(&["p/a/x.rs"]);
    let mut t = Tree::open(&tmp, None);
    t.expand();
    t.settle();
    assert_eq!(t.texts(), ["▾ a/", "    x.rs"], "the Given: a expanded");

    std::fs::remove_dir_all(&t.root).expect("delete p");
    t.refresh();
    t.poll_until("the root's failure", |m| m.message.is_some());
    let m = t.h.model();
    assert_eq!(m.message.as_deref(), Some("Folder not found: p"));
    assert!(m.rows.is_empty(), "{:?}", m.rows);
}
