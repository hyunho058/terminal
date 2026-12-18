//! Acceptance tests for the docked tree's keyboard focus, its close button and the
//! sidebar's folder button (file-tree-browser, 2026-12-17 revision, R12).
//!
//! The tree takes the keyboard when it opens and when it is pressed; a press anywhere else
//! gives the keyboard back to the terminal, and while it does not have it every key but
//! its chord passes through.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{
    AppCtx, AppRequest, FileTreeOverlay, Handled, KeyInput, Overlay, OverlayCommand, OverlayHost,
};
use renderer::file_dock::{layout, DockGeom, DockHandle, DockModel};
use winit::keyboard::{Key, KeyCode, ModifiersState as M, NamedKey, PhysicalKey};

const WAIT: Duration = Duration::from_secs(5);
/// A band of 30 entry rows: the strip, the title row, then 30 rows of 30 px.
const DOCK: DockGeom = DockGeom {
    x: 0.0,
    w: 300.0,
    h: 990.0,
    scale: 1.0,
};

/// RAII temporary directory: a root holding `a/` and `b/`, with its parent as home.
struct Temp {
    home: PathBuf,
    root: PathBuf,
}

impl Temp {
    fn new(tag: &str) -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let home = std::env::temp_dir().join(format!(
            "crewterm-tt12-tree-{}-{tag}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let root = home.join("proj");
        for d in ["a", "b"] {
            std::fs::create_dir_all(root.join(d)).expect("create a folder");
        }
        Temp { home, root }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn key(key: Key, text: Option<&str>, mods: M, code: KeyCode) -> KeyInput {
    KeyInput {
        key,
        text: text.map(str::to_owned),
        mods,
        physical: PhysicalKey::Code(code),
    }
}

fn named(k: NamedKey, code: KeyCode) -> KeyInput {
    key(Key::Named(k), None, M::empty(), code)
}

fn chord() -> KeyInput {
    key(
        Key::Character("E".into()),
        None,
        M::SUPER | M::SHIFT,
        KeyCode::KeyE,
    )
}

struct Tree {
    o: FileTreeOverlay,
    h: DockHandle,
    t: Temp,
}

impl Tree {
    /// A hidden tree that knows its band.
    fn hidden(tag: &str) -> Tree {
        let t = Temp::new(tag);
        let h = DockHandle::new();
        let mut o =
            FileTreeOverlay::new(Arc::new(|| {}), h.clone()).with_home(Some(t.home.clone()));
        o.on_command(&OverlayCommand::DockGeometry(DOCK));
        Tree { o, h, t }
    }

    /// A settled tree opened by the chord.
    fn opened(tag: &str) -> Tree {
        let mut tree = Tree::hidden(tag);
        let root = tree.t.root.clone();
        assert_eq!(tree.key_from(&chord(), Some(&root)).0, Handled::Consumed);
        tree.settle();
        tree
    }

    fn key_from(&mut self, input: &KeyInput, cwd: Option<&Path>) -> (Handled, Vec<u8>) {
        let mut pty: Vec<u8> = Vec::new();
        let handled = {
            let mut ctx = AppCtx::new(&mut pty, 1, 0, cwd.map(Path::to_path_buf));
            self.o.on_key(input, &mut ctx)
        };
        (handled, pty)
    }

    fn key(&mut self, input: &KeyInput) -> Handled {
        self.key_from(input, None).0
    }

    fn press(&mut self, p: [f32; 2]) -> (Handled, Vec<AppRequest>) {
        let mut pty: Vec<u8> = Vec::new();
        let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
        let handled = self.o.on_press(p, &mut ctx);
        (handled, ctx.take_requests())
    }

    fn settle(&mut self) {
        let deadline = Instant::now() + WAIT;
        loop {
            self.o.poll();
            let m = self.h.model();
            let loading = m.message.as_deref() == Some("Loading…")
                || m.rows.iter().any(|r| r.name == "Loading…");
            if !loading {
                return;
            }
            assert!(Instant::now() < deadline, "never settled: {m:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn model(&self) -> DockModel {
        self.h.model()
    }

    fn selected(&self) -> Vec<String> {
        self.model()
            .rows
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.name.clone())
            .collect()
    }
}

/// R12.1
#[test]
fn r12_1_opening_gives_the_tree_the_keyboard() {
    let mut tree = Tree::opened("r12-1");
    assert!(tree.model().focused);
    assert_eq!(tree.selected(), ["a"]);
    assert_eq!(
        tree.key(&named(NamedKey::ArrowDown, KeyCode::ArrowDown)),
        Handled::Consumed
    );
    assert_eq!(tree.selected(), ["b"]);
    // A plain letter is taken and goes nowhere.
    let (handled, pty) = tree.key_from(
        &key(
            Key::Character("x".into()),
            Some("x"),
            M::empty(),
            KeyCode::KeyX,
        ),
        None,
    );
    assert_eq!(handled, Handled::Consumed);
    assert!(pty.is_empty(), "the letter reached the shell");
}

/// R12.2
#[test]
fn r12_2_a_press_elsewhere_gives_the_keyboard_back() {
    let mut tree = Tree::opened("r12-2");
    tree.o.on_press_elsewhere();
    let m = tree.model();
    assert!(m.visible, "the press closed the tree");
    assert!(!m.focused);
    assert_eq!(tree.selected(), ["a"], "the selection is kept");

    for k in [
        named(NamedKey::ArrowDown, KeyCode::ArrowDown),
        named(NamedKey::Enter, KeyCode::Enter),
        named(NamedKey::Escape, KeyCode::Escape),
        key(
            Key::Character("x".into()),
            Some("x"),
            M::empty(),
            KeyCode::KeyX,
        ),
        key(Key::Character("c".into()), None, M::SUPER, KeyCode::KeyC),
    ] {
        assert_eq!(tree.key(&k), Handled::Passthrough, "{:?}", k.key);
    }
    assert!(tree.o.visible(), "Esc closed an unfocused tree");
    assert_eq!(tree.selected(), ["a"], "an unfocused tree moved");
    assert_eq!(
        tree.o
            .on_command(&OverlayCommand::ImeCommit("\u{d55c}".into())),
        Handled::Passthrough,
        "IME text went to an unfocused tree"
    );
    // The chord still closes it.
    assert_eq!(tree.key(&chord()), Handled::Consumed);
    assert!(!tree.o.visible());
}

/// R12.3
#[test]
fn r12_3_a_press_in_the_band_takes_the_keyboard_again() {
    let l = layout(DOCK);
    for (name, p) in [
        ("the title row", [50.0, l.title[1] + 5.0]),
        ("a row", [50.0, l.list_top + l.row_h * 1.5]),
    ] {
        let mut tree = Tree::opened("r12-3");
        tree.o.on_press_elsewhere();
        assert!(!tree.model().focused);
        assert_eq!(tree.press(p).0, Handled::Consumed, "{name}");
        assert!(tree.model().focused, "{name} did not focus the tree");
        assert_eq!(
            tree.key(&named(NamedKey::Escape, KeyCode::Escape)),
            Handled::Consumed,
            "{name}"
        );
        assert!(!tree.o.visible(), "Esc after {name} did not close");
    }
}

/// R12.4
#[test]
fn r12_4_an_unknown_cmd_chord_gives_the_keyboard_back_and_passes() {
    let mut tree = Tree::opened("r12-4");
    let cmd_t = key(Key::Character("t".into()), None, M::SUPER, KeyCode::KeyT);
    assert_eq!(tree.key(&cmd_t), Handled::Passthrough);
    assert!(tree.o.visible());
    assert!(!tree.model().focused);
}

/// R12.5
#[test]
fn r12_5_the_close_button_closes_and_a_press_outside_the_band_is_not_taken() {
    let l = layout(DOCK);
    let mut tree = Tree::opened("r12-5");
    let outside = [DOCK.w + 10.0, 200.0];
    assert_eq!(tree.press(outside).0, Handled::Passthrough);
    assert!(tree.o.visible());

    let close = [l.close[0] + l.close[2] / 2.0, l.close[1] + l.close[3] / 2.0];
    let (handled, requests) = tree.press(close);
    assert_eq!(handled, Handled::Consumed);
    assert_eq!(requests, []);
    assert!(!tree.o.visible() && !tree.model().visible);
}

/// R12.6
#[test]
fn r12_6_the_sidebar_button_toggles_the_tree_at_the_tabs_folder() {
    let mut tree = Tree::hidden("r12-6");
    std::fs::create_dir_all(tree.t.root.join(".git")).expect("create .git");
    let cwd = tree.t.root.join("b");
    assert_eq!(
        tree.o.on_command(&OverlayCommand::ToggleFileTree {
            cwd: Some(cwd.clone())
        }),
        Handled::Consumed
    );
    tree.settle();
    let m = tree.model();
    assert!(m.visible && m.focused);
    assert_eq!(m.root, "proj");
    assert_eq!(tree.selected(), ["b"], "the tab's folder is selected");

    assert_eq!(
        tree.o
            .on_command(&OverlayCommand::ToggleFileTree { cwd: Some(cwd) }),
        Handled::Consumed
    );
    assert!(!tree.o.visible() && !tree.model().visible);
}

/// R12.7: the host routes the band's presses to the dock alone, and every other press
/// takes its keyboard away.
#[test]
fn r12_7_the_host_routes_band_presses_to_the_dock() {
    let t = Temp::new("r12-7");
    let h = DockHandle::new();
    let o = FileTreeOverlay::new(Arc::new(|| {}), h.clone()).with_home(Some(t.home.clone()));
    let mut host = OverlayHost::default();
    host.register(Box::new(o));
    host.command(&OverlayCommand::DockGeometry(DOCK));
    assert!(!host.left_dock_visible());

    let mut pty: Vec<u8> = Vec::new();
    let mut ctx = AppCtx::new(&mut pty, 1, 0, Some(t.root.clone()));
    host.dispatch(&chord(), &mut ctx);
    assert!(host.left_dock_visible());
    assert!(!host.covering_visible(), "the dock covers nothing");

    // The ordinary press route does not reach the dock.
    let l = layout(DOCK);
    let row = [50.0, l.list_top + l.row_h * 0.5];
    assert_eq!(host.press(row, &mut ctx), Handled::Passthrough);
    host.press_elsewhere();
    assert!(!h.model().focused);
    assert_eq!(host.press_dock(row, &mut ctx), Handled::Consumed);
    assert!(h.model().focused);
}

/// R12.8: an open tree follows the tab's folder — a `cd` or a tab switch — and keeps the
/// keyboard where it was; a hidden tree ignores it.
#[test]
fn r12_8_an_open_tree_follows_the_tabs_folder() {
    let mut tree = Tree::hidden("r12-8");
    let other = tree.t.home.join("other");
    std::fs::create_dir_all(other.join("deep/er")).expect("create other/deep/er");
    std::fs::create_dir_all(other.join(".git")).expect("create other/.git");
    std::fs::create_dir_all(tree.t.root.join(".git")).expect("create proj/.git");

    // Hidden: passed through, and it stays hidden.
    assert_eq!(
        tree.o.on_command(&OverlayCommand::FollowCwd(other.clone())),
        Handled::Passthrough
    );
    assert!(!tree.o.visible());

    let root = tree.t.root.clone();
    tree.key_from(&chord(), Some(&root.join("b")));
    tree.settle();
    assert_eq!(tree.model().root, "proj");
    tree.o.on_press_elsewhere();
    assert!(!tree.model().focused, "the Given: typing in the terminal");

    // `cd ../other/deep/er`: the tree opens on `other`, with `er` revealed and selected.
    assert_eq!(
        tree.o
            .on_command(&OverlayCommand::FollowCwd(other.join("deep/er"))),
        Handled::Consumed
    );
    // The old tree stays up until the new one lands: no `Loading…` flash.
    let between = tree.model();
    assert!(between.visible);
    assert_ne!(between.message.as_deref(), Some("Loading…"));
    tree.settle();
    let deadline = Instant::now() + WAIT;
    while tree.model().root != "other" {
        assert!(
            Instant::now() < deadline,
            "never followed: {:?}",
            tree.model()
        );
        tree.o.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    let m = tree.model();
    assert!(!m.focused, "following a cd took the keyboard");
    assert_eq!(tree.selected(), ["er"]);

    // Back to `proj/a`, the other project.
    tree.o
        .on_command(&OverlayCommand::FollowCwd(root.join("a")));
    let deadline = Instant::now() + WAIT;
    while tree.model().root != "proj" || tree.selected() != ["a"] {
        assert!(
            Instant::now() < deadline,
            "never came back: {:?}",
            tree.model()
        );
        tree.o.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
}
