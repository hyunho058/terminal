//! The file tree's file-system half (`file-tree-browser` D3, D4, D5): which folder a tree
//! opens on, what one folder holds, and the worker that reads folders off the UI thread.
//!
//! Nothing here knows about rows, keys or pixels; `tree_view` is the overlay.
//!
//! Each open starts one `file-tree` thread with a FIFO queue ([`Jobs`]) and a result
//! channel. It is told to stop with [`Jobs::close`] and never joined.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use crate::hyperlink::{path_exists, MAX_PARENT_LEVELS};

/// The most entries read from one folder (D5). One more marks the listing truncated.
pub const READ_CAP: usize = 10_000;

/// What an entry is (D5). A symlink has its **target's** kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Dir,
    File,
    /// A fifo, a socket or a device.
    Other,
    /// A symlink whose target cannot be reached, or an entry whose type cannot be read.
    Broken,
}

impl From<std::fs::FileType> for EntryKind {
    fn from(t: std::fs::FileType) -> EntryKind {
        if t.is_dir() {
            EntryKind::Dir
        } else if t.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        }
    }
}

/// One entry of a folder (D5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// For display only: made safe by [`display_name`].
    pub name: String,
    /// The real path, used for every operation.
    pub path: PathBuf,
    pub kind: EntryKind,
    /// A symlink's target text, made safe by [`display_name`].
    pub link: Option<String>,
    /// A dotfile.
    pub hidden: bool,
}

/// One folder's entries, sorted (D5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// The folder holds more entries than the cap.
    pub truncated: bool,
}

/// The folder the chord opens (D3): the nearest one holding `.git`, starting at `cwd` and
/// walking up until `home` or [`MAX_PARENT_LEVELS`] parents have been tried. Without one it
/// is `cwd`, and without a `cwd` it is `home`.
pub fn project_root(
    cwd: Option<&Path>,
    home: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let Some(cwd) = cwd else {
        return home.map(Path::to_path_buf);
    };
    for dir in cwd.ancestors().take(MAX_PARENT_LEVELS + 1) {
        if exists(&dir.join(".git")) {
            return Some(dir.to_path_buf());
        }
        if Some(dir) == home {
            break;
        }
    }
    Some(cwd.to_path_buf())
}

/// [`list_dir_with_cap`] at [`READ_CAP`].
pub fn list_dir(dir: &Path) -> io::Result<Listing> {
    list_dir_with_cap(dir, READ_CAP)
}

/// Read one folder (D5). Which `cap` entries are kept is the file system's choice, because
/// sorting happens after.
pub fn list_dir_with_cap(dir: &Path, cap: usize) -> io::Result<Listing> {
    let mut entries = Vec::new();
    let mut truncated = false;
    for item in std::fs::read_dir(dir)? {
        let item = item?;
        if entries.len() == cap {
            truncated = true;
            break;
        }
        entries.push(entry_of(&item));
    }
    sort_entries(&mut entries);
    Ok(Listing { entries, truncated })
}

/// Classify one entry. Only a symlink costs calls beyond the directory read.
fn entry_of(item: &std::fs::DirEntry) -> Entry {
    let path = item.path();
    let name = item.file_name();
    let (kind, link) = match item.file_type() {
        Ok(t) if t.is_symlink() => match std::fs::read_link(&path) {
            Ok(target) => {
                let kind = std::fs::metadata(&path)
                    .map_or(EntryKind::Broken, |m| EntryKind::from(m.file_type()));
                (kind, Some(display_name(target.as_os_str())))
            }
            Err(_) => (EntryKind::Broken, None),
        },
        Ok(t) => (EntryKind::from(t), None),
        Err(_) => (EntryKind::Broken, None),
    };
    Entry {
        hidden: name.as_encoded_bytes().starts_with(b"."),
        name: display_name(&name),
        path,
        kind,
        link,
    }
}

/// Folders first, then names without regard to case, then by exact name (D5).
pub fn sort_entries(entries: &mut [Entry]) {
    entries.sort_by_cached_key(|e| {
        (
            e.kind != EntryKind::Dir,
            e.name.to_lowercase(),
            e.name.clone(),
        )
    });
}

/// A file name as the tree shows it (D5): decoded lossily, control characters replaced, and
/// loose Hangul jamo, which macOS file names may hold, composed into syllables.
pub fn display_name(name: &OsStr) -> String {
    let mut out = String::new();
    for c in name.to_string_lossy().chars() {
        let last = out.chars().next_back();
        if let Some(syllable) = last.and_then(|last| compose(last, c)) {
            out.pop();
            out.push(syllable);
        } else if c.is_control() {
            out.push(char::REPLACEMENT_CHARACTER);
        } else {
            out.push(c);
        }
    }
    out
}

/// The Unicode Hangul composition rule: a leading consonant and a vowel, or a syllable with
/// no final and a final consonant.
fn compose(a: char, b: char) -> Option<char> {
    let syllable = match (a, b) {
        ('\u{1100}'..='\u{1112}', '\u{1161}'..='\u{1175}') => {
            let (lead, vowel) = (a as u32 - 0x1100, b as u32 - 0x1161);
            0xAC00 + (lead * 21 + vowel) * 28
        }
        ('\u{AC00}'..='\u{D7A3}', '\u{11A8}'..='\u{11C2}')
            if (a as u32 - 0xAC00).is_multiple_of(28) =>
        {
            a as u32 + (b as u32 - 0x11A7)
        }
        _ => return None,
    };
    char::from_u32(syllable)
}

// ---------------------------------------------------------------------------------------
// The worker (D4)
// ---------------------------------------------------------------------------------------

/// Called after each result, and once if the worker panics.
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;
/// Reads one folder; [`list_dir`] outside tests.
pub(crate) type Lister = Arc<dyn Fn(&Path) -> io::Result<Listing> + Send + Sync>;
/// A listing, or why there is none.
pub(crate) type Listed = Result<Listing, io::ErrorKind>;

/// What an open starts from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OpenAt {
    /// The chord: the project root of `cwd`, with `cwd` revealed (D3).
    Project {
        cwd: Option<PathBuf>,
        home: Option<PathBuf>,
    },
    /// A ⌘-clicked folder (D11).
    Folder(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Job {
    Open(OpenAt),
    List { id: u64, dir: PathBuf },
}

#[derive(Debug)]
pub(crate) enum WorkerResult {
    /// The whole opened tree at once: the root's listing, then each folder on the way down
    /// to the tab's. Only the last of these can have failed.
    Opened {
        root: PathBuf,
        listing: Listing,
        way: Vec<(PathBuf, Listed)>,
    },
    /// The root could not be listed.
    Failed { root: PathBuf, kind: io::ErrorKind },
    /// No working directory and no home.
    NoRoot,
    /// The answer to one [`Job::List`].
    Listed {
        id: u64,
        dir: PathBuf,
        listed: Listed,
    },
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<Job>,
    closed: bool,
}

/// The job queue the overlay and its worker share (D4).
#[derive(Default)]
pub(crate) struct Jobs {
    queue: Mutex<Queue>,
    signal: Condvar,
}

impl Jobs {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ask for `dir`, replacing a job still waiting for it.
    pub(crate) fn list(&self, id: u64, dir: &Path) {
        let mut queue = self.lock();
        queue
            .waiting
            .retain(|job| !matches!(job, Job::List { dir: d, .. } if d == dir));
        queue.waiting.push_back(Job::List {
            id,
            dir: dir.to_path_buf(),
        });
        self.signal.notify_one();
    }

    /// `dir` was collapsed: drop the jobs waiting for it and for anything under it.
    pub(crate) fn cancel(&self, dir: &Path) {
        self.lock()
            .waiting
            .retain(|job| !matches!(job, Job::List { dir: d, .. } if d.starts_with(dir)));
    }

    /// Stop the worker. Once this returns it lists at most the folder it is in, and sends
    /// nothing.
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.signal.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn is_waiting(&self, dir: &Path) -> bool {
        let of = |job: &Job| matches!(job, Job::List { dir: d, .. } if d == dir);
        self.lock().waiting.iter().any(of)
    }

    fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// The next job, waiting for one; `None` once closed.
    fn take(&self) -> Option<Job> {
        let mut queue = self.lock();
        loop {
            if queue.closed {
                return None;
            }
            if let Some(job) = queue.waiting.pop_front() {
                return Some(job);
            }
            queue = self
                .signal
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Start one open's worker. Its handle is dropped: the thread is never joined.
pub(crate) fn spawn_worker(
    at: OpenAt,
    jobs: Arc<Jobs>,
    results: Sender<WorkerResult>,
    wake: Wake,
    lister: Lister,
) -> io::Result<()> {
    jobs.lock().waiting.push_back(Job::Open(at));
    thread::Builder::new()
        .name("file-tree".to_owned())
        .spawn(move || {
            // Declared first so it is dropped last: by the time it wakes the app, the
            // `Sender` is gone and `poll` sees the disconnect.
            let _wake_on_panic = WakeOnPanic(Arc::clone(&wake));
            let worker = Worker {
                jobs,
                results,
                wake,
                lister,
            };
            worker.run();
        })?;
    Ok(())
}

/// `poll` runs only when something wakes the loop, and a dead worker sends nothing, so a
/// panic has to wake it (D4).
struct WakeOnPanic(Wake);

impl Drop for WakeOnPanic {
    fn drop(&mut self) {
        if thread::panicking() {
            (self.0)();
        }
    }
}

struct Worker {
    jobs: Arc<Jobs>,
    results: Sender<WorkerResult>,
    wake: Wake,
    lister: Lister,
}

impl Worker {
    fn run(&self) {
        while let Some(job) = self.jobs.take() {
            let result = match job {
                Job::Open(at) => self.open(at),
                Job::List { id, dir } => {
                    self.list(&dir)
                        .map(|listed| WorkerResult::Listed { id, dir, listed })
                }
            };
            if !result.is_some_and(|result| self.send(result)) {
                return;
            }
        }
    }

    /// `None` once closed, which is checked before every listing.
    fn list(&self, dir: &Path) -> Option<Listed> {
        if self.jobs.is_closed() {
            return None;
        }
        Some((self.lister)(dir).map_err(|e| {
            tracing::debug!(dir = %dir.display(), error = %e, "file tree: cannot list folder");
            e.kind()
        }))
    }

    /// Resolve the root, list it, and list the way down to the tab's folder (D3). The way
    /// stops at a folder that is missing from its parent's listing or cannot be read.
    fn open(&self, at: OpenAt) -> Option<WorkerResult> {
        let (root, target) = match at {
            OpenAt::Folder(dir) => (dir.clone(), dir),
            OpenAt::Project { cwd, home } => {
                let Some(root) = project_root(cwd.as_deref(), home.as_deref(), path_exists) else {
                    return Some(WorkerResult::NoRoot);
                };
                let target = cwd.unwrap_or_else(|| root.clone());
                (root, target)
            }
        };
        let listing = match self.list(&root)? {
            Ok(listing) => listing,
            Err(kind) => return Some(WorkerResult::Failed { root, kind }),
        };
        let mut way: Vec<(PathBuf, Listed)> = Vec::new();
        let mut dir = root.clone();
        for part in target.strip_prefix(&root).into_iter().flatten() {
            dir.push(part);
            let parent = match way.last() {
                Some((_, Ok(listing))) => listing,
                Some((_, Err(_))) => break,
                None => &listing,
            };
            let shown = |e: &Entry| e.path == dir && e.kind == EntryKind::Dir;
            if !parent.entries.iter().any(shown) {
                break;
            }
            let listed = self.list(&dir)?;
            way.push((dir.clone(), listed));
        }
        Some(WorkerResult::Opened { root, listing, way })
    }

    /// Send under the queue's lock, so a `close` either comes first (nothing is sent) or
    /// follows the send. Then wake the app.
    fn send(&self, result: WorkerResult) -> bool {
        {
            let queue = self.jobs.lock();
            if queue.closed || self.results.send(result).is_err() {
                return false;
            }
        }
        (self.wake)();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(5);

    fn waiting(jobs: &Jobs) -> Vec<(u64, PathBuf)> {
        let list = |job: &Job| match job {
            Job::List { id, dir } => Some((*id, dir.clone())),
            Job::Open(_) => None,
        };
        jobs.lock().waiting.iter().filter_map(list).collect()
    }

    fn dir_entry(path: PathBuf) -> Entry {
        Entry {
            name: display_name(path.file_name().unwrap_or_default()),
            path,
            kind: EntryKind::Dir,
            link: None,
            hidden: false,
        }
    }

    #[test]
    fn a_newer_request_for_a_folder_replaces_the_waiting_one() {
        let jobs = Jobs::default();
        jobs.list(1, Path::new("/a"));
        jobs.list(2, Path::new("/b"));
        jobs.list(3, Path::new("/a"));
        assert_eq!(waiting(&jobs), [(2, "/b".into()), (3, "/a".into())]);
    }

    #[test]
    fn collapsing_a_folder_drops_the_jobs_waiting_under_it() {
        let jobs = Jobs::default();
        jobs.list(1, Path::new("/a"));
        jobs.list(2, Path::new("/a/n"));
        jobs.list(3, Path::new("/ab"));
        jobs.cancel(Path::new("/a"));
        assert_eq!(waiting(&jobs), [(3, "/ab".into())]);
    }

    /// A job must not be handed out after `close`, even one already waiting.
    #[test]
    fn a_closed_queue_hands_out_nothing() {
        let jobs = Jobs::default();
        jobs.list(1, Path::new("/a"));
        jobs.close();
        assert_eq!(jobs.take(), None);
    }

    /// Both edges of the jamo ranges, and the neighbours that must not compose.
    #[test]
    fn jamo_compose_only_inside_the_modern_ranges() {
        assert_eq!(compose('\u{1100}', '\u{1161}'), Some('가'));
        assert_eq!(compose('\u{1112}', '\u{1175}'), Some('히'));
        assert_eq!(compose('가', '\u{11A8}'), Some('각'));
        assert_eq!(compose('히', '\u{11C2}'), Some('힣'));
        assert_eq!(compose('각', '\u{11A8}'), None, "it already has a final");
        assert_eq!(compose('\u{1113}', '\u{1161}'), None);
        assert_eq!(compose('\u{1100}', '\u{1176}'), None);
        assert_eq!(compose('가', '\u{11C3}'), None);
        assert_eq!(compose('a', '\u{1161}'), None);
    }

    /// Run one worker over a fake lister; it is closed before returning.
    fn open_with(at: OpenAt, lister: Lister) -> WorkerResult {
        let jobs = Arc::new(Jobs::default());
        let (tx, rx) = mpsc::channel();
        spawn_worker(at, Arc::clone(&jobs), tx, Arc::new(|| {}), lister).expect("spawn");
        let result = rx.recv_timeout(WAIT).expect("a result");
        jobs.close();
        assert!(rx.recv_timeout(WAIT).is_err(), "the worker left");
        result
    }

    #[test]
    fn an_open_with_no_cwd_and_no_home_has_no_root() {
        let at = OpenAt::Project {
            cwd: None,
            home: None,
        };
        let result = open_with(at, Arc::new(|_: &Path| Err(io::ErrorKind::Other.into())));
        assert!(matches!(result, WorkerResult::NoRoot), "{result:?}");
    }

    /// A file where the next folder should be ends the way down, as a missing one does.
    #[test]
    fn the_way_down_stops_at_an_entry_that_is_not_a_folder() {
        let lister = |dir: &Path| {
            let mut entry = dir_entry(dir.join("at"));
            entry.kind = EntryKind::File;
            Ok(Listing {
                entries: vec![entry],
                truncated: false,
            })
        };
        let root = std::env::temp_dir().join(format!("crewterm-way-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".git")).expect("a repository");
        let at = OpenAt::Project {
            cwd: Some(root.join("at/all")),
            home: None,
        };
        let result = open_with(at, Arc::new(lister));
        let _ = std::fs::remove_dir_all(&root);
        match result {
            WorkerResult::Opened { root: got, way, .. } => {
                assert_eq!(got, root);
                assert!(way.is_empty(), "{way:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// D4: a panic wakes the app once, after the channel has disconnected; a close does not.
    #[test]
    fn a_panic_wakes_after_the_disconnect_and_a_close_wakes_nobody() {
        let (tx, rx) = mpsc::channel();
        let (woke_tx, woke_rx) = mpsc::channel();
        let wake: Wake = Arc::new(move || {
            let _ = woke_tx.send(());
        });
        let jobs = Arc::new(Jobs::default());
        let at = OpenAt::Folder("/x".into());
        let lister: Lister = Arc::new(|_: &Path| panic!("the lister died (expected)"));
        spawn_worker(at, jobs, tx, wake, lister).expect("spawn");
        woke_rx.recv_timeout(WAIT).expect("the panic woke the app");
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        assert!(woke_rx.recv_timeout(WAIT).is_err(), "and only once");

        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&wakes);
        let (tx, rx) = mpsc::channel();
        let jobs = Arc::new(Jobs::default());
        let lister: Lister = Arc::new(|_: &Path| {
            Ok(Listing {
                entries: Vec::new(),
                truncated: false,
            })
        });
        let wake: Wake = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let at = OpenAt::Folder("/x".into());
        spawn_worker(at, Arc::clone(&jobs), tx, wake, lister).expect("spawn");
        rx.recv_timeout(WAIT).expect("the open");
        jobs.close();
        assert!(rx.recv_timeout(WAIT).is_err(), "the worker left");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(wakes.load(Ordering::SeqCst), 1, "only the result woke");
    }

    /// D4: a close during the root's listing stops the way down to the tab's folder.
    #[test]
    fn a_close_stops_the_way_down() {
        let root = std::env::temp_dir().join(format!("crewterm-close-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".git")).expect("a repository");
        let jobs = Arc::new(Jobs::default());
        let (listed_tx, listed_rx) = mpsc::channel();
        let closing = Arc::clone(&jobs);
        let lister: Lister = Arc::new(move |dir: &Path| {
            closing.close();
            let _ = listed_tx.send(dir.to_path_buf());
            Ok(Listing {
                entries: vec![dir_entry(dir.join("a"))],
                truncated: false,
            })
        });
        let (tx, rx) = mpsc::channel();
        let at = OpenAt::Project {
            cwd: Some(root.join("a")),
            home: None,
        };
        spawn_worker(at, jobs, tx, Arc::new(|| {}), lister).expect("spawn");
        assert!(rx.recv_timeout(WAIT).is_err(), "nothing is sent");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(listed_rx.iter().collect::<Vec<_>>(), [root]);
    }
}
