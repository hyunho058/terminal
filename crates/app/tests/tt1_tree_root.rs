//! file-tree-browser R1: the chord opens the project root and reveals the tab's folder (D3).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{
    list_dir, project_root, AppCtx, FileTreeOverlay, Handled, KeyInput, Listing, Overlay,
    OverlayCommand,
};
use renderer::file_dock::{DockGeom, DockHandle, DockModel, DockRow, DockRowKind};
use winit::keyboard::{Key, KeyCode, ModifiersState as M, PhysicalKey};

/// The bounded wait for the worker.
const WAIT: Duration = Duration::from_secs(5);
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
    fn new(tag: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cw-tt1-{}-{tag}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir.canonicalize().expect("canonical temp dir"))
    }

    /// Create folder `rel`, parents included.
    fn dir(&self, rel: &str) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(&path).expect("create folder");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A tree overlay with `home`, and the handle its layer would read.
fn tree(home: &Path) -> (FileTreeOverlay, DockHandle) {
    let handle = DockHandle::new();
    let o =
        FileTreeOverlay::new(Arc::new(|| {}), handle.clone()).with_home(Some(home.to_path_buf()));
    (o, handle)
}

/// Send the window size, then Cmd+Shift+E from a tab in `cwd`, and settle.
fn open(o: &mut FileTreeOverlay, h: &DockHandle, cwd: &Path) {
    o.on_command(&OverlayCommand::DockGeometry(DOCK));
    let chord = KeyInput {
        key: Key::Character("E".into()),
        text: None,
        mods: M::SUPER | M::SHIFT,
        physical: PhysicalKey::Code(KeyCode::KeyE),
    };
    let mut pty: Vec<u8> = Vec::new();
    let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
    ctx.active_cwd = Some(cwd.to_path_buf());
    let handled = o.on_key(&chord, &mut ctx);
    assert_eq!(handled, Handled::Consumed, "the chord is the tree's");
    assert!(o.visible() && h.model().visible, "the chord shows the tree");

    let deadline = Instant::now() + WAIT;
    loop {
        o.poll();
        if !loading(&h.model()) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "still loading after 5 s: {:?}",
            h.model()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether a row or the message reads `Loading…`.
fn loading(m: &DockModel) -> bool {
    m.message.as_deref() == Some("Loading…")
        || m.rows.iter().any(|r| row_text(r).trim() == "Loading…")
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

/// The screen rows that carry the selection tint.
fn selected(m: &DockModel) -> Vec<usize> {
    (0..m.rows.len()).filter(|&i| m.rows[i].selected).collect()
}

/// The one selected row's index and its text without the indent.
fn selected_row(m: &DockModel) -> (usize, String) {
    let rows = selected(m);
    assert_eq!(rows.len(), 1, "one selected row in {:?}", texts(m));
    (rows[0], row_text(&m.rows[rows[0]]).trim_start().to_owned())
}

const HOME: &str = "/Users/me";

/// `project_root` with `.git` at exactly `git`.
fn root_with_git(git: &str, cwd: &str) -> Option<PathBuf> {
    project_root(Some(Path::new(cwd)), Some(Path::new(HOME)), |p| {
        p == Path::new(git)
    })
}

#[test]
fn r1_1_the_root_is_the_nearest_folder_holding_git() {
    for cwd in ["/w/crates/app", "/w"] {
        assert_eq!(
            root_with_git("/w/.git", cwd),
            Some(PathBuf::from("/w")),
            "cwd {cwd}"
        );
    }
}

#[test]
fn r1_2_the_walk_stops_at_home_and_after_8_parents_and_falls_back_to_the_cwd() {
    for (what, git, cwd, want) in [
        (
            ".git above home",
            "/Users/.git",
            "/Users/me/a",
            "/Users/me/a",
        ),
        (".git at home", "/Users/me/.git", "/Users/me/a", "/Users/me"),
        ("8 parents up", "/w/.git", "/w/1/2/3/4/5/6/7/8", "/w"),
        (
            "9 parents up",
            "/w/.git",
            "/w/1/2/3/4/5/6/7/8/9",
            "/w/1/2/3/4/5/6/7/8/9",
        ),
    ] {
        assert_eq!(root_with_git(git, cwd), Some(PathBuf::from(want)), "{what}");
    }
}

#[test]
fn r1_3_with_no_cwd_the_root_is_home_and_with_neither_there_is_none() {
    let home = Path::new(HOME);
    assert_eq!(
        project_root(None, Some(home), |_| false),
        Some(home.to_path_buf())
    );
    assert_eq!(project_root(None, None, |_| false), None);
}

#[test]
fn r1_4_opening_expands_down_to_the_tabs_folder_and_selects_it() {
    let tmp = TempDir::new("r1-4");
    tmp.dir("proj/.git");
    for i in 0..50 {
        tmp.dir(&format!("proj/d{i:02}"));
    }
    let (mut o, h) = tree(&tmp.0);
    open(&mut o, &h, &tmp.0.join("proj/d30"));

    let m = h.model();
    assert_eq!(m.root, "proj", "the title row names the root");
    assert_eq!(
        selected_row(&m),
        (10, "▾ d30/".to_owned()),
        "d30 is on the 11th text row, the only one selected: {:?}",
        texts(&m)
    );
    assert_eq!(row_text(&m.rows[11]).trim_start(), "(empty)");
}

#[test]
fn r1_5_with_the_root_as_the_tabs_folder_nothing_is_expanded() {
    let tmp = TempDir::new("r1-5");
    tmp.dir("a");
    std::fs::write(tmp.0.join("b.txt"), "b").expect("write b.txt");
    // Home is the folder itself, so the walk for `.git` ends there.
    let (mut o, h) = tree(&tmp.0);
    open(&mut o, &h, &tmp.0);

    let m = h.model();
    assert_eq!(texts(&m), ["▸ a/", "  b.txt"]);
    assert_eq!(selected(&m), [0], "the first row is selected");
}

/// Open a root holding `.git/` and `a/b/c` from `a/b/c`, listing through `lister`, which is
/// given the root too.
fn reveal_through(
    tag: &str,
    lister: impl Fn(&Path, &Path) -> io::Result<Listing> + Send + Sync + 'static,
) -> DockModel {
    let tmp = TempDir::new(tag);
    tmp.dir("proj/.git");
    let cwd = tmp.dir("proj/a/b/c");
    let root = tmp.0.join("proj");
    let (o, h) = tree(&tmp.0);
    let mut o = o.with_lister(move |dir: &Path| lister(&root, dir));
    open(&mut o, &h, &cwd);
    h.model()
}

#[test]
fn r1_6_a_reveal_that_meets_a_missing_folder_selects_its_parent() {
    let m = reveal_through("r1-6-missing", |root, dir| {
        let mut listing = list_dir(dir)?;
        if dir == root.join("a") {
            listing.entries.retain(|e| e.name != "b");
        }
        Ok(listing)
    });
    assert_eq!(selected_row(&m).1, "▾ a/", "{:?}", texts(&m));
}

#[test]
fn r1_6_a_reveal_that_meets_an_unreadable_folder_selects_it_over_its_reason() {
    let m = reveal_through("r1-6-unreadable", |root, dir| {
        if dir == root.join("a/b") {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        list_dir(dir)
    });
    let (at, text) = selected_row(&m);
    assert_eq!(text, "▾ b/", "{:?}", texts(&m));
    let below = m.rows.get(at + 1).map(row_text).unwrap_or_default();
    assert_eq!(below.trim_start(), "Cannot read: permission denied");
}
