//! Acceptance tests for file-tree-browser R9.1–R9.3: a path token resolves to a file first
//! and to a folder second, and a lit folder opens the tree there. R9.4 is a unit test in
//! `hyperlink.rs`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{
    click_target, resolve_target, ClickTarget, FileTreeOverlay, Handled, LitTarget, Overlay,
    OverlayCommand, PathTarget,
};
use renderer::file_dock::{DockHandle, DockModel, DockRow, DockRowKind};

/// The bounded wait for the worker.
const WAIT: Duration = Duration::from_secs(5);
/// RAII temporary directory under `std::env::temp_dir()`.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "crewterm-tt9-tree-{}-{tag}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A probe that is true only for `hits`.
fn probe<'a>(hits: &'a [&'a str]) -> impl Fn(&Path) -> bool + 'a {
    move |p: &Path| hits.iter().any(|h| Path::new(h) == p)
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

/// The indices of the rows carrying the selection tint.
fn selected(m: &DockModel) -> Vec<usize> {
    (0..m.rows.len()).filter(|i| m.rows[*i].selected).collect()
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

/// R9.1
#[test]
fn r9_1_a_file_wins_over_a_nearer_folder() {
    assert_eq!(
        resolve_target(
            "src/x",
            Some(Path::new("/w/a")),
            Some(Path::new("/Users/me")),
            probe(&["/w/src/x"]),
            probe(&["/w/a/src/x"]),
            probe(&["/w/.git"]),
        ),
        Some(PathTarget::File(PathBuf::from("/w/src/x")))
    );
}

/// R9.2
#[test]
fn r9_2_a_folder_token_resolves_and_a_lone_slash_does_not() {
    let resolve = |token: &str| {
        resolve_target(
            token,
            Some(Path::new("/w")),
            Some(Path::new("/Users/me")),
            probe(&[]),
            probe(&["/w/crates/app", "/Users/me/p", "/"]),
            probe(&[]),
        )
    };
    let folder = |p: &str| Some(PathTarget::Folder(PathBuf::from(p)));
    for (token, want) in [
        ("crates/app", folder("/w/crates/app")),
        ("crates/app/", folder("/w/crates/app")),
        ("~/p", folder("/Users/me/p")),
        ("/", None),
        ("//", None),
        ("nope/x", None),
    ] {
        assert_eq!(resolve(token), want, "{token:?}");
    }
}

/// R9.3, the classification.
#[test]
fn r9_3_a_lit_folder_is_classified_as_a_folder() {
    assert_eq!(
        click_target(&LitTarget::Folder(PathBuf::from("/w/crates"))),
        ClickTarget::Folder(PathBuf::from("/w/crates"))
    );
}

/// R9.3, the overlay: the root is the folder sent, not the repository around it.
#[test]
fn r9_3_open_folder_opens_the_tree_at_that_folder() {
    let dir = TempDir::new("r9-3");
    let repo = dir.0.join("repo");
    let p = repo.join("p");
    std::fs::create_dir_all(repo.join(".git")).expect("create .git");
    std::fs::create_dir_all(p.join("inner")).expect("create p/inner");
    std::fs::write(p.join("b.txt"), "b").expect("write p/b.txt");
    std::fs::write(repo.join("outside.txt"), "o").expect("write outside.txt");

    let h = DockHandle::new();
    let mut o = FileTreeOverlay::new(Arc::new(|| {}), h.clone()).with_home(Some(dir.0.clone()));
    assert!(!o.visible(), "the Given: a hidden overlay");

    assert_eq!(
        o.on_command(&OverlayCommand::OpenFolder { path: p }),
        Handled::Consumed
    );
    settle(&mut o, &h);

    let m = h.model();
    assert!(o.visible() && m.visible, "OpenFolder shows the tree");
    // The title row names the root: the folder sent, not the repository around it.
    assert_eq!(m.root, "p");
    assert_eq!(texts(&m), ["▸ inner/", "  b.txt"]);
    assert_eq!(selected(&m), [0], "the first row is the selection");
}
