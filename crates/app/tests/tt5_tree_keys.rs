//! file-tree-browser TT5 (R5.1-R5.8): the keyboard in the open tree, and where the
//! selection and the scroll go when a listing lands. Drives a real `FileTreeOverlay` with
//! its real worker over real temp folders and reads the published model.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use app::{
    AppCtx, AppRequest, FileTreeOverlay, Handled, KeyInput, Overlay, OverlayCommand, WheelDelta,
};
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
            "crewterm-tt5-tree-{}-{tag}-{}",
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
    /// `{prefix}00`, `{prefix}01`, … in number order.
    fn files(&self, prefix: &str, n: usize) {
        for i in 0..n {
            self.file(&format!("{prefix}{i:02}"));
        }
    }
}

/// A tree, its model, and how many times its worker woke the app.
fn tree(home: &Path) -> (FileTreeOverlay, DockHandle, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    let handle = DockHandle::new();
    let wake = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let o = FileTreeOverlay::new(wake, handle.clone()).with_home(Some(home.to_path_buf()));
    (o, handle, wakes)
}

/// Holds the lister inside one folder until released.
#[derive(Default)]
struct Gate {
    /// (the lister is inside, it may go on)
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl Gate {
    /// The lister's side: say it is inside, then wait.
    fn pass(&self) {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        s.0 = true;
        self.changed.notify_all();
        while !s.1 {
            s = self.changed.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn wait_entered(&self) {
        let s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (s, _) = self
            .changed
            .wait_timeout_while(s, WAIT, |s| !s.0)
            .unwrap_or_else(PoisonError::into_inner);
        assert!(s.0, "the folder was never listed");
    }

    fn release(&self) {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        s.1 = true;
        self.changed.notify_all();
    }
}

/// Opens the gate when the test ends, passed or failed.
struct ReleaseOnDrop(Arc<Gate>);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// `o` with a lister that stops at `gate` inside the folder `a`.
fn blocked_in_a(o: FileTreeOverlay, gate: &Arc<Gate>) -> FileTreeOverlay {
    let gate = Arc::clone(gate);
    o.with_lister(move |dir: &Path| {
        if dir.ends_with("a") {
            gate.pass();
        }
        app::list_dir(dir)
    })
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

/// Send one key to the open tree and return the requests it queued. The open tree takes
/// every key and writes nothing to the shell.
fn send(o: &mut FileTreeOverlay, k: &KeyInput) -> Vec<AppRequest> {
    let mut pty: Vec<u8> = Vec::new();
    let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
    assert_eq!(o.on_key(k, &mut ctx), Handled::Consumed, "{k:?}");
    let requests = ctx.take_requests();
    assert!(pty.is_empty(), "{k:?} wrote {pty:?} to the shell");
    requests
}

fn press(o: &mut FileTreeOverlay, k: NamedKey) -> Vec<AppRequest> {
    send(o, &named(k))
}

/// The texts of the first `n` rows on screen.
fn top(h: &DockHandle, n: usize) -> Vec<String> {
    texts(h).into_iter().take(n).collect()
}

/// The texts of the rows on screen that carry the selection tint.
fn selected(h: &DockHandle) -> Vec<String> {
    h.model()
        .rows
        .iter()
        .filter(|r| r.selected)
        .map(row_text)
        .collect()
}

/// A settled tree over 100 files, `f00` to `f99`, with the first selected.
fn hundred_files(tag: &str) -> (Temp, FileTreeOverlay, DockHandle) {
    let t = Temp::new(tag);
    t.files("f", 100);
    let (mut o, h, _) = tree(&t.home);
    open(&mut o, &h, &t.root);
    let first_screen: Vec<_> = (0..30).map(|i| format!("  f{i:02}")).collect();
    assert_eq!(texts(&h), first_screen);
    assert_eq!(selected(&h), ["  f00"]);
    (t, o, h)
}

/// R5.1
#[test]
fn r5_1_movement_keys_move_the_selection_and_clamp() {
    let (_t, mut o, h) = hundred_files("r5-1");
    for (k, want) in [
        (NamedKey::ArrowUp, "  f00"),
        (NamedKey::ArrowDown, "  f01"),
        (NamedKey::PageDown, "  f30"),
        (NamedKey::End, "  f99"),
        (NamedKey::ArrowDown, "  f99"),
        (NamedKey::PageUp, "  f70"),
        (NamedKey::Home, "  f00"),
    ] {
        press(&mut o, k);
        // Only rows on screen are published, so this is "on screen" too.
        assert_eq!(selected(&h), [want], "after {k:?}");
    }
}

/// R5.2
#[test]
fn r5_2_the_view_scrolls_by_the_least_amount() {
    let (_t, mut o, h) = hundred_files("r5-2");
    for _ in 0..29 {
        press(&mut o, NamedKey::ArrowDown);
    }
    assert_eq!(selected(&h), ["  f29"]);
    assert_eq!(texts(&h)[0], "  f00");
    assert_eq!(texts(&h)[29], "  f29", "on the last text row");

    press(&mut o, NamedKey::ArrowDown);
    assert_eq!(texts(&h)[0], "  f01");
    assert_eq!(selected(&h), ["  f30"]);
    press(&mut o, NamedKey::ArrowUp);
    assert_eq!(texts(&h)[0], "  f01");
    assert_eq!(selected(&h), ["  f29"]);
}

/// R5.3
#[test]
fn r5_3_right_and_left_fold_unfold_and_step_between_levels() {
    let t = Temp::new("r5-3");
    t.dir("a");
    t.file("a/x.rs");
    let (mut o, h, _) = tree(&t.home);
    open(&mut o, &h, &t.root);
    assert_eq!(texts(&h), ["▸ a/"]);
    assert_eq!(selected(&h), ["▸ a/"]);

    press(&mut o, NamedKey::ArrowRight);
    settle(&mut o, &h);
    assert_eq!(texts(&h), ["▾ a/", "    x.rs"]);
    assert_eq!(selected(&h), ["▾ a/"]);

    press(&mut o, NamedKey::ArrowRight);
    assert_eq!(selected(&h), ["    x.rs"]);

    let before = h.model();
    press(&mut o, NamedKey::ArrowRight);
    assert_eq!(h.model(), before, "→ on a file");

    press(&mut o, NamedKey::ArrowLeft);
    assert_eq!(texts(&h), ["▾ a/", "    x.rs"]);
    assert_eq!(selected(&h), ["▾ a/"]);

    press(&mut o, NamedKey::ArrowLeft);
    assert_eq!(texts(&h), ["▸ a/"]);

    let before = h.model();
    press(&mut o, NamedKey::ArrowLeft);
    assert_eq!(h.model(), before, "← on a collapsed folder at depth 0");
}

/// R5.4
#[test]
fn r5_4_enter_toggles_a_folder_and_does_nothing_on_a_status_row() {
    let t = Temp::new("r5-4");
    t.dir("e");
    let (mut o, h, _) = tree(&t.home);
    open(&mut o, &h, &t.root);
    assert_eq!(selected(&h), ["▸ e/"]);

    press(&mut o, NamedKey::Enter);
    settle(&mut o, &h);
    assert_eq!(texts(&h), ["▾ e/", "    (empty)"]);

    press(&mut o, NamedKey::ArrowDown);
    assert_eq!(selected(&h), ["    (empty)"]);
    let before = h.model();
    assert_eq!(press(&mut o, NamedKey::Enter), []);
    assert_eq!(h.model(), before, "Enter on a status row");

    press(&mut o, NamedKey::ArrowUp);
    assert_eq!(selected(&h), ["▾ e/"]);
    press(&mut o, NamedKey::Enter);
    assert_eq!(texts(&h), ["▸ e/"]);
}

/// R5.5
#[test]
fn r5_5_cmd_c_copies_the_selected_entrys_absolute_path() {
    let t = Temp::new("r5-5");
    t.dir("e");
    t.file("x.rs");
    let (mut o, h, _) = tree(&t.home);
    open(&mut o, &h, &t.root);
    press(&mut o, NamedKey::ArrowRight);
    settle(&mut o, &h);
    assert_eq!(texts(&h), ["▾ e/", "    (empty)", "  x.rs"]);
    let copy = input(Key::Character("c".into()), None, M::SUPER);

    press(&mut o, NamedKey::End);
    assert_eq!(selected(&h), ["  x.rs"]);
    let path = t.root.join("x.rs").display().to_string();
    assert_eq!(send(&mut o, &copy), [AppRequest::CopyToClipboard(path)]);

    press(&mut o, NamedKey::ArrowUp);
    assert_eq!(selected(&h), ["    (empty)"]);
    assert_eq!(send(&mut o, &copy), []);
}

/// R5.6
#[test]
fn r5_6_every_other_key_and_ime_text_is_taken_while_focused() {
    let t = Temp::new("r5-6");
    t.dir("a");
    t.file("f.txt");
    let (mut o, h, _) = tree(&t.home);
    open(&mut o, &h, &t.root);
    assert_eq!(texts(&h), ["▸ a/", "  f.txt"]);
    let before = h.model();

    // A Cmd chord the tree does not use is not here: it gives the keyboard back and passes
    // through to the app, so Cmd+T and Cmd+W still work beside the dock (R12.4).
    let ch = |s: &str, text, mods| input(Key::Character(s.into()), text, mods);
    for k in [
        ch("j", Some("j"), M::empty()),
        ch("c", Some("\u{3}"), M::CONTROL),
        input(Key::Named(NamedKey::Tab), Some("\t"), M::empty()),
        input(Key::Named(NamedKey::ArrowDown), None, M::ALT),
    ] {
        // `send` checks `Consumed` and that nothing reached the shell.
        assert_eq!(send(&mut o, &k), [], "{k:?}");
        assert_eq!(h.model(), before, "{k:?}");
    }
    for c in [
        OverlayCommand::ImeCommit("한".into()),
        OverlayCommand::ImePreedit("ㅎ".into()),
    ] {
        assert_eq!(o.on_command(&c), Handled::Consumed, "{c:?}");
        assert_eq!(h.model(), before, "{c:?}");
    }
}

/// R5.7's Given: `a` expanded with its 20 files still being read, and `b` selected.
struct Landing {
    _t: Temp,
    o: FileTreeOverlay,
    h: DockHandle,
    wakes: Arc<AtomicUsize>,
    gate: Arc<Gate>,
    _release: ReleaseOnDrop,
}

fn landing(tag: &str) -> Landing {
    let t = Temp::new(tag);
    t.dir("a");
    t.dir("b");
    t.files("a/g", 20);
    t.files("f", 60);
    let gate = Arc::new(Gate::default());
    let release = ReleaseOnDrop(Arc::clone(&gate));
    let (o, h, wakes) = tree(&t.home);
    let mut o = blocked_in_a(o, &gate);
    open(&mut o, &h, &t.root);
    assert_eq!(top(&h, 3), ["▸ a/", "▸ b/", "  f00"]);

    press(&mut o, NamedKey::ArrowRight);
    gate.wait_entered();
    press(&mut o, NamedKey::ArrowDown);
    press(&mut o, NamedKey::ArrowDown);
    assert_eq!(top(&h, 3), ["▾ a/", "    Loading…", "▸ b/"]);
    assert_eq!(selected(&h), ["▸ b/"]);
    Landing {
        _t: t,
        o,
        h,
        wakes,
        gate,
        _release: release,
    }
}

/// R5.7, the selection on screen.
#[test]
fn r5_7_a_landing_listing_keeps_the_selection_on_its_screen_row() {
    let mut l = landing("r5-7-on");
    l.gate.release();
    settle(&mut l.o, &l.h);
    // `b` was on the third text row and still is, now under the last of the 20 files.
    assert_eq!(top(&l.h, 3), ["    g18", "    g19", "▸ b/"]);
    assert_eq!(selected(&l.h), ["▸ b/"]);
}

/// R5.7, the selection scrolled off the top.
#[test]
fn r5_7_a_landing_listing_keeps_the_top_row_when_the_selection_is_off_screen() {
    let mut l = landing("r5-7-off");
    l.o.on_wheel(WheelDelta::Lines(-1.0), 20.0);
    assert_eq!(texts(&l.h)[0], "  f00");
    assert!(selected(&l.h).is_empty(), "b is off the top");

    // `Loading…` is off screen too, so the worker's wake says that the files were sent. It
    // is inside `a`, so every earlier wake is already counted.
    let before = l.wakes.load(Ordering::SeqCst);
    l.gate.release();
    let deadline = Instant::now() + WAIT;
    while l.wakes.load(Ordering::SeqCst) == before {
        assert!(Instant::now() < deadline, "a's files never landed");
        std::thread::sleep(Duration::from_millis(5));
    }
    l.o.poll();
    assert_eq!(texts(&l.h)[0], "  f00", "the top row moved");

    // One notch back up shows the landed files and `b`, still selected.
    l.o.on_wheel(WheelDelta::Lines(1.0), 20.0);
    assert_eq!(top(&l.h, 3), ["    g18", "    g19", "▸ b/"]);
    assert_eq!(selected(&l.h), ["▸ b/"]);
}

/// R5.8
#[test]
fn r5_8_replacing_a_selected_loading_row_selects_its_folder_without_a_jump() {
    let t = Temp::new("r5-8");
    t.dir("a");
    t.files("a/g", 20);
    // `a` and these are the 40 rows.
    t.files("f", 39);
    let gate = Arc::new(Gate::default());
    let _release = ReleaseOnDrop(Arc::clone(&gate));
    let (o, h, _) = tree(&t.home);
    let mut o = blocked_in_a(o, &gate);
    open(&mut o, &h, &t.root);
    assert_eq!(top(&h, 2), ["▸ a/", "  f00"]);

    press(&mut o, NamedKey::ArrowRight);
    gate.wait_entered();
    press(&mut o, NamedKey::ArrowDown);
    assert_eq!(selected(&h), ["    Loading…"]);

    gate.release();
    settle(&mut o, &h);
    assert_eq!(top(&h, 2), ["▾ a/", "    g00"]);
    assert_eq!(selected(&h), ["▾ a/"]);
}
