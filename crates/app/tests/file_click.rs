//! Acceptance tests for file-viewer R2, R4.1 and R9.4: resolving a ⌘-clicked path token,
//! classifying the lit target, and routing a left release to a covering overlay.
//! Written from the spec's Thens; every app item is reached through the `app` crate root.
//!
//! Two halves of the T3 requirements live as unit tests beside their private items,
//! because the crate root does not export them (and `lib.rs` is outside T3's files):
//! - **R3.1–R3.3** (`HoverState`, `HoverInput`, `Update`): `crates/app/src/hyperlink.rs`,
//!   tests `r3_1_*`, `r3_2_*`, `r3_3_*`;
//! - **R9.4's `release_target` table**: `crates/app/src/input.rs`, test
//!   `r9_4_a_release_routes_to_a_visible_covering_overlay_only_when_nothing_is_armed`.
//!
//! What is here is R9.4's other half, `OverlayHost::release_covering`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use app::{
    click_target, resolve_path, AppCtx, ClickTarget, FlowOverlay, Handled, KeyInput, LitTarget,
    Overlay, OverlayHost,
};
use renderer::overview_panel::OverviewHandle;
use winit::keyboard::{Key, KeyCode, ModifiersState, PhysicalKey};

/// A probe that is true only for `hits`, counting every call in `calls`.
fn probe<'a>(hits: &'a [&'a str], calls: &'a Cell<u32>) -> impl Fn(&Path) -> bool + 'a {
    move |p: &Path| {
        calls.set(calls.get() + 1);
        hits.iter().any(|h| Path::new(h) == p)
    }
}

/// A probe that is never true and never counted — for the cases that do not walk.
fn never(_: &Path) -> bool {
    false
}

// R2.1
#[test]
fn r2_1_absolute_and_home_tokens_resolve_directly() {
    let calls = Cell::new(0);
    let files = ["/tmp/a.rs", "/Users/me/b/c.toml"];
    let is_file = probe(&files, &calls);
    let home = Some(Path::new("/Users/me"));
    // A cwd that holds neither file, so a hit cannot come from the parent walk.
    let cwd = Some(Path::new("/elsewhere"));

    assert_eq!(
        resolve_path("/tmp/a.rs", cwd, home, &is_file, never),
        Some(PathBuf::from("/tmp/a.rs"))
    );
    assert_eq!(
        resolve_path("~/b/c.toml", cwd, home, &is_file, never),
        Some(PathBuf::from("/Users/me/b/c.toml"))
    );
    assert_eq!(resolve_path("~/b/c.toml", cwd, None, &is_file, never), None);
    assert_eq!(
        calls.get(),
        2,
        "one probe each; no home means no probe at all"
    );
}

// R2.2
#[test]
fn r2_2_a_relative_token_walks_from_the_cwd_to_the_git_root() {
    let target = "/w/crates/app/src/lib.rs";
    let calls = Cell::new(0);
    let files = [target];
    let is_file = probe(&files, &calls);
    let git_calls = Cell::new(0);
    let gits = ["/w/.git"];
    let exists = probe(&gits, &git_calls);
    let cwd = Some(Path::new("/w/crates/app"));

    // Found at the parent `/w`, two levels up — the walk reaches the git root.
    assert_eq!(
        resolve_path("crates/app/src/lib.rs", cwd, None, &is_file, &exists),
        Some(PathBuf::from(target))
    );
    // Found at the cwd itself, with no walk.
    assert_eq!(
        resolve_path("src/lib.rs", cwd, None, is_file, exists),
        Some(PathBuf::from(target))
    );
}

/// `/d1/d2/…/d12`: a cwd twelve levels below the filesystem root.
fn deep_cwd() -> PathBuf {
    (1..=12).fold(PathBuf::from("/"), |p, i| p.join(format!("d{i}")))
}

// R2.3
#[test]
fn r2_3_walk_bounds() {
    let cwd = deep_cwd();
    // The file exists only at the filesystem root, beyond reach of an 8-level walk.
    let tried = RefCell::new(Vec::new());
    let is_file = |p: &Path| {
        tried.borrow_mut().push(p.to_path_buf());
        p == Path::new("/x.rs")
    };
    let exists_calls = Cell::new(0);
    let exists = |_: &Path| {
        exists_calls.set(exists_calls.get() + 1);
        false
    };

    assert_eq!(
        resolve_path("x.rs", Some(&cwd), None, is_file, exists),
        None
    );
    // The cwd and its 8 parents, in order — and nothing above.
    let expect: Vec<PathBuf> = cwd.ancestors().take(9).map(|d| d.join("x.rs")).collect();
    assert_eq!(*tried.borrow(), expect);
    let total = tried.borrow().len() as u32 + exists_calls.get();
    assert!(total <= 18, "{total} probes, over the 18-stat ceiling");

    // `$HOME` stops the walk after trying it, below the 8-level cap.
    let home = cwd.ancestors().nth(2).expect("deep enough");
    let tried = Cell::new(0);
    let counting = |_: &Path| {
        tried.set(tried.get() + 1);
        false
    };
    assert_eq!(
        resolve_path("x.rs", Some(&cwd), Some(home), counting, never),
        None
    );
    assert_eq!(tried.get(), 3, "the cwd, its parent and $HOME, then stop");
}

// R2.3, `.git` one level up, as a stub: the walk stops after that level.
#[test]
fn r2_3_walk_bounds_stops_at_a_git_one_level_up() {
    let cwd = deep_cwd();
    let up_one = cwd.parent().expect("has a parent").to_path_buf();
    let tried = RefCell::new(Vec::new());
    let is_file = |p: &Path| {
        tried.borrow_mut().push(p.to_path_buf());
        false
    };
    let exists_calls = Cell::new(0);
    let git = up_one.join(".git");
    let exists = |p: &Path| {
        exists_calls.set(exists_calls.get() + 1);
        p == git
    };
    assert_eq!(
        resolve_path("x.rs", Some(&cwd), None, is_file, exists),
        None
    );
    assert_eq!(
        *tried.borrow(),
        vec![cwd.join("x.rs"), up_one.join("x.rs")],
        "the cwd, then the level holding `.git`, and nothing above it"
    );
    assert_eq!(exists_calls.get(), 2);
}

/// A scratch tree under the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after 1970")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "crewterm-file-click-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        // Canonical, so `/var` vs `/private/var` cannot make a comparison lie.
        Scratch(dir.canonicalize().expect("canonical scratch dir"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// R2.3, `.git` one level up on a real disk, once as a directory (a clone) and once as a
// **file** (a git worktree, like this repo): either form stops the walk after that level.
#[test]
fn r2_3_walk_bounds_stops_at_a_git_dir_or_a_git_file() {
    for form in ["dir", "file"] {
        let scratch = Scratch::new(form);
        let root = scratch.0.join("repo");
        let cwd = root.join("sub");
        std::fs::create_dir_all(&cwd).expect("create cwd");
        let git = root.join(".git");
        if form == "dir" {
            std::fs::create_dir(&git).expect("create .git dir");
        } else {
            std::fs::write(&git, "gitdir: /elsewhere/.git/worktrees/x\n").expect("write .git");
        }
        // Bait above the git root: a walk that did not stop would find it.
        std::fs::write(scratch.0.join("bait.rs"), "").expect("write bait");
        // And a file at the root itself, which the walk must still reach.
        std::fs::write(root.join("Cargo.toml"), "").expect("write manifest");

        let is_file_calls = Cell::new(0);
        let is_file = |p: &Path| {
            is_file_calls.set(is_file_calls.get() + 1);
            std::fs::metadata(p).is_ok_and(|m| m.is_file())
        };
        let exists_calls = Cell::new(0);
        let exists = |p: &Path| {
            exists_calls.set(exists_calls.get() + 1);
            p.exists()
        };
        assert_eq!(
            resolve_path("bait.rs", Some(&cwd), None, is_file, exists),
            None,
            "`.git` as a {form} must stop the walk at the repo root"
        );
        assert_eq!(
            (is_file_calls.get(), exists_calls.get()),
            (2, 2),
            "`.git` as a {form}: the cwd and the root, then stop"
        );
        assert_eq!(
            resolve_path("Cargo.toml", Some(&cwd), None, is_file, exists),
            Some(root.join("Cargo.toml")),
            "`.git` as a {form}: the root itself is still tried"
        );
    }
}

// R2.4
#[test]
fn r2_4_directories_and_missing_paths_never_resolve() {
    // The stub: false for the directory `src` and the missing `nope.rs`.
    let cwd = Some(Path::new("/w"));
    let stop_at_cwd = |p: &Path| p == Path::new("/w/.git");
    assert_eq!(resolve_path("src", cwd, None, never, stop_at_cwd), None);
    assert_eq!(resolve_path("nope.rs", cwd, None, never, stop_at_cwd), None);

    // And with the app's real probe, a directory on disk stays dark.
    let scratch = Scratch::new("dir");
    std::fs::create_dir(scratch.0.join("src")).expect("create src");
    std::fs::create_dir(scratch.0.join(".git")).expect("create .git");
    let is_file = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file());
    let exists = |p: &Path| p.exists();
    assert_eq!(
        resolve_path("src", Some(&scratch.0), None, is_file, exists),
        None
    );
    assert_eq!(
        resolve_path("nope.rs", Some(&scratch.0), None, is_file, exists),
        None
    );
    let abs = scratch.0.join("src");
    let abs = abs.to_str().expect("utf-8 temp path");
    assert_eq!(resolve_path(abs, None, None, is_file, exists), None);
}

// R4.1
#[test]
fn r4_1_click_target_classifies_the_lit_target() {
    for url in ["https://a.com", "HTTPS://A.COM", "http://b.c"] {
        assert_eq!(
            click_target(&LitTarget::Url(url.into())),
            ClickTarget::Url(url.into()),
            "the URL's text is unchanged"
        );
    }
    assert_eq!(
        click_target(&LitTarget::File {
            path: "/tmp/a.rs".into(),
            line: Some(12),
            col: Some(5),
        }),
        ClickTarget::File {
            path: "/tmp/a.rs".into(),
            line: Some(12),
            col: Some(5),
        }
    );
}

/// Records every release it is handed.
struct Recorder {
    visible: bool,
    covers: bool,
    seen: Rc<RefCell<Vec<[f32; 2]>>>,
}

impl Overlay for Recorder {
    fn priority(&self) -> i32 {
        0
    }
    fn visible(&self) -> bool {
        self.visible
    }
    fn covers_window(&self) -> bool {
        self.covers
    }
    fn on_key(&mut self, _: &KeyInput, _: &mut AppCtx) -> Handled {
        Handled::Passthrough
    }
    fn on_release(&mut self, point: [f32; 2]) {
        self.seen.borrow_mut().push(point);
    }
}

// R9.4, the `release_covering` half (the `release_target` table is in `input.rs`).
#[test]
fn r9_4_a_release_reaches_only_the_visible_covering_overlay() {
    let log = || Rc::new(RefCell::new(Vec::new()));
    let (open, hidden, band) = (log(), log(), log());
    let mut host = OverlayHost::default();
    for (visible, covers, seen) in [
        (true, true, &open),
        (false, true, &hidden),
        (true, false, &band),
    ] {
        host.register(Box::new(Recorder {
            visible,
            covers,
            seen: seen.clone(),
        }));
    }

    // An open overview beside them: it keeps the default `on_release`.
    let handle = OverviewHandle::new();
    let mut flow = FlowOverlay::new(Arc::new(|| {}), None, handle.clone());
    let mut pty = Vec::new();
    let mut ctx = AppCtx::new(&mut pty, 1, 0, None);
    let chord = KeyInput {
        key: Key::Character("F".into()),
        text: Some("F".into()),
        mods: ModifiersState::SUPER | ModifiersState::SHIFT,
        physical: PhysicalKey::Code(KeyCode::KeyF),
    };
    flow.on_key(&chord, &mut ctx);
    assert!(
        flow.visible(),
        "precondition: the chord opened the overview"
    );
    ctx.take_requests();
    let before = (
        handle.rev(),
        handle.scroll(),
        handle.hover(),
        handle.visible(),
    );
    host.register(Box::new(flow));

    host.release_covering([3.0, 4.0]);

    assert_eq!(
        *open.borrow(),
        vec![[3.0, 4.0]],
        "the visible covering overlay"
    );
    assert!(
        hidden.borrow().is_empty(),
        "a hidden covering overlay heard it"
    );
    assert!(band.borrow().is_empty(), "a non-covering overlay heard it");
    assert_eq!(
        (
            handle.rev(),
            handle.scroll(),
            handle.hover(),
            handle.visible()
        ),
        before,
        "the overview's default release changes nothing"
    );
    assert!(host.covering_visible(), "and it stays open");
}
