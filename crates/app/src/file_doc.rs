//! The file viewer's document (`file-viewer` D5, D6, D9, D11): reading a file within its
//! limits, laying it out into display rows, searching it, and the worker that does all of
//! that off the UI thread, one per open.
//!
//! Every bound D6 states is a named constant below, and each one is enforced by code a unit
//! test breaks (the Constraints' lesson L1): [`LIMIT`] at `stat` and through
//! `take(LIMIT + 1)`, [`SNIFF_BYTES`], [`CHUNK_LINES`], [`SEARCH_STRIDE_LINES`],
//! [`LAYOUT_CHECK_LINES`] / [`LAYOUT_CHECK_CHARS`] and [`MATCH_CAP`].
//!
//! The worker never joins and is never joined: [`Requests::close`] sets `closed` and wakes it,
//! and it leaves at its next check — after an open step, between highlight chunks, every
//! layout check, every search stride, and **immediately before every send**, which runs under
//! the same lock `close` takes, so nothing is sent once `close` has returned.

use std::convert::Infallible;
use std::fs::File;
use std::io::{self, Read};
use std::ops::{ControlFlow, Range};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use unicode_width::UnicodeWidthChar;

/// The largest file the viewer opens, in bytes (D6): 16 MiB.
pub const LIMIT: u64 = 16 * 1024 * 1024;
/// A NUL byte within this many leading bytes makes a file binary (D6): 8 KiB.
pub const SNIFF_BYTES: usize = 8 * 1024;
/// A search stops after this many matches (D6, D11).
pub const MATCH_CAP: usize = 10_000;
/// Lines per highlight chunk (D6). Relayout and search are served between chunks.
pub const CHUNK_LINES: usize = 1_000;
/// A search checks for `closed`, a newer search and a pending relayout every this many
/// lines (D6).
pub const SEARCH_STRIDE_LINES: usize = 4_096;
/// `layout` checks for `closed` every this many lines… (D6)
pub const LAYOUT_CHECK_LINES: usize = 4_096;
/// …or every this many chars, whichever comes first, so a one-line 16 MiB file is checked too.
pub const LAYOUT_CHECK_CHARS: usize = 1_048_576;
/// Tabs expand to the next multiple of this many columns (D5).
pub const TAB_STOP: usize = 4;
/// The language a document shows when its highlighter could not choose one (D7).
const PLAIN_TEXT: &str = "Plain Text";

/// One search match: `(line, start char, end char)`, in haystack chars (D11).
pub type Match = (usize, usize, usize);
/// One line's coloured spans: `(char range, RGB)` (D7, D11).
pub type Spans = Vec<(Range<usize>, [u8; 3])>;

/// Why a file is not shown (D9). Each maps to one centred message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// `File not found: {name}`.
    NotFound,
    /// A folder or another non-regular file: `Not a regular file: {name}`.
    NotRegular,
    /// Over the 16 MiB limit at `stat`: `{name} is {size} — too large to view (limit 16.0 MB)`.
    TooLarge { size: u64 },
    /// The `take(LIMIT + 1)` extra byte arrived — the file grew after its `stat`:
    /// `{name} is over 16.0 MB — too large to view`.
    GrewPastLimit,
    /// `Cannot read {name}`.
    Unreadable,
    /// A NUL in the first 8 KiB: `{name} looks like a binary file`.
    Binary,
    /// The worker thread could not start: `Cannot open {name}: no thread available`.
    NoThread,
}

impl LoadError {
    /// D9's centred message, where `name` is the file name (the last path component).
    pub fn message(&self, name: &str) -> String {
        let limit = format_size(LIMIT);
        match self {
            LoadError::NotFound => format!("File not found: {name}"),
            LoadError::NotRegular => format!("Not a regular file: {name}"),
            LoadError::TooLarge { size } => format!(
                "{name} is {} — too large to view (limit {limit})",
                format_size(*size)
            ),
            LoadError::GrewPastLimit => format!("{name} is over {limit} — too large to view"),
            LoadError::Unreadable => format!("Cannot read {name}"),
            LoadError::Binary => format!("{name} looks like a binary file"),
            LoadError::NoThread => format!("Cannot open {name}: no thread available"),
        }
    }

    /// [`LoadError::message`] for `path`'s file name.
    pub fn message_for(&self, path: &Path) -> String {
        self.message(&file_name(path))
    }
}

/// The last component of `path`, or the whole path when it has none (`/`).
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// A byte count in base 1024 with one decimal (D9): `16.0 MB`. Under 1 KiB it is `{n} B`.
/// A value that would round to `1024.0` of a unit moves up to the next one.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let value = bytes as f64;
    let mut unit = 0;
    let mut div = 1024.0_f64;
    while unit + 1 < UNITS.len() && (value / div * 10.0).round() >= 10_240.0 {
        unit += 1;
        div *= 1024.0;
    }
    format!("{:.1} {}", value / div, UNITS[unit])
}

/// Display rows ↔ text (D5, D11): row `i` starts at `rows[i] = (line, start char)`. A row
/// whose start char is 0 is its line's first row, the one that carries a line number.
///
/// Each row's start is also kept as a **byte** offset into its line ([`RowMap::byte_start`]),
/// found by the worker while it lays the rows out. With it the UI thread slices straight to a
/// row's text, so drawing or hit-testing the rows on screen costs only their own chars, not
/// the walk from the line's start to them, which on a 16 MiB one-line file is millions of
/// chars (the Constraints: no layout of its own beyond `RowMap` lookups).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowMap {
    pub rows: Vec<(usize, usize)>,
    /// `bytes[i]` is row `i`'s start char as a byte offset into its line.
    pub(crate) bytes: Vec<usize>,
}

impl RowMap {
    /// The gutter's width in columns for a file of `line_count` lines (D5):
    /// `digits(line_count) + 2`.
    pub fn gutter_width(line_count: usize) -> u16 {
        let mut digits: u16 = 1;
        let mut n = line_count / 10;
        while n > 0 {
            digits += 1;
            n /= 10;
        }
        digits + 2
    }

    /// The text width in columns for `cols` **window** columns (D5):
    /// `max(cols − gutter_width, 2)`.
    pub fn text_width(cols: u16, line_count: usize) -> u16 {
        cols.saturating_sub(RowMap::gutter_width(line_count)).max(2)
    }

    /// The number of display rows.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether there are no display rows.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Whether row `row` is its line's first row (the one with a line number).
    pub fn is_line_start(&self, row: usize) -> bool {
        self.rows.get(row).is_some_and(|&(_, start)| start == 0)
    }

    /// The row holding `(line, ch)`: the last row starting at or before it (D5's anchor),
    /// by binary search. 0 for an empty map.
    pub fn row_of(&self, line: usize, ch: usize) -> usize {
        self.rows
            .partition_point(|&start| start <= (line, ch))
            .saturating_sub(1)
    }

    /// Row `row`'s start as a byte offset into its line: a char boundary of that line, so
    /// `&line[byte..]` begins with the row's first char. `None` past the end.
    pub fn byte_start(&self, row: usize) -> Option<usize> {
        self.bytes.get(row).copied()
    }

    /// Row `row`'s line and char range in `lines`. `None` past the end.
    pub fn row_range(&self, row: usize, lines: &[String]) -> Option<(usize, Range<usize>)> {
        let &(line, start) = self.rows.get(row)?;
        let end = match self.rows.get(row + 1) {
            Some(&(next_line, next_start)) if next_line == line => next_start,
            _ => lines.get(line).map_or(start, |l| l.chars().count()),
        };
        Some((line, start..end))
    }
}

/// An opened file, as the worker sends it (D6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub path: PathBuf,
    pub lines: Arc<[String]>,
    /// The syntax name, e.g. `Rust` or `Plain Text`.
    pub language: String,
    pub rows: RowMap,
    /// The **window** columns `rows` was built for.
    pub cols: u16,
}

impl Document {
    /// The read half of an open (D6), with the `stat` size and the reader injected (R5.4):
    /// refuses `stat_len` over [`LIMIT`], reads at most `LIMIT + 1` bytes and refuses the
    /// file if the extra byte arrives, sniffs for binary, decodes and splits.
    pub fn read_lines<R: Read>(stat_len: u64, reader: R) -> Result<Vec<String>, LoadError> {
        check_size(stat_len).map_err(|f| f.error)?;
        let bytes = read_step(reader, stat_len).map_err(|f| f.error)?;
        Ok(split_step(&decode_step(bytes)))
    }
}

/// Read `path` within D6's limits and split it into lines, in D6's order: `stat` (missing,
/// not regular, over 16 MiB), the bounded read (`take(LIMIT + 1)`), the 8 KiB binary sniff,
/// a lossy UTF-8 decode, and a split on `\n` that strips one trailing `\r` per line.
pub fn read_document(path: &Path) -> Result<Vec<String>, LoadError> {
    let size = stat_step(path).map_err(|f| f.error)?;
    let file = open_step(path).map_err(|f| f.error)?;
    let bytes = read_step(file, size).map_err(|f| f.error)?;
    Ok(split_step(&decode_step(bytes)))
}

/// A load failure with the I/O error behind it, kept for the one log line (D9).
#[derive(Debug)]
struct Failure {
    error: LoadError,
    cause: Option<io::Error>,
}

impl Failure {
    fn new(error: LoadError) -> Failure {
        Failure { error, cause: None }
    }

    fn io(error: LoadError, cause: io::Error) -> Failure {
        Failure {
            error,
            cause: Some(cause),
        }
    }

    fn from_io(cause: io::Error) -> Failure {
        let error = if cause.kind() == io::ErrorKind::NotFound {
            LoadError::NotFound
        } else {
            LoadError::Unreadable
        };
        Failure::io(error, cause)
    }
}

fn check_size(size: u64) -> Result<u64, Failure> {
    if size > LIMIT {
        Err(Failure::new(LoadError::TooLarge { size }))
    } else {
        Ok(size)
    }
}

/// Step 1: `stat` (follows symlinks). Missing, not a regular file, or over [`LIMIT`].
fn stat_step(path: &Path) -> Result<u64, Failure> {
    let meta = std::fs::metadata(path).map_err(Failure::from_io)?;
    if !meta.is_file() {
        return Err(Failure::new(LoadError::NotRegular));
    }
    check_size(meta.len())
}

fn open_step(path: &Path) -> Result<File, Failure> {
    File::open(path).map_err(Failure::from_io)
}

/// Step 2: the bounded read. At most `LIMIT + 1` bytes are ever pulled from `reader`; the
/// extra one means the file grew past the limit after its `stat`. Then the binary sniff.
fn read_step<R: Read>(reader: R, size_hint: u64) -> Result<Vec<u8>, Failure> {
    let capacity = usize::try_from(size_hint.min(LIMIT) + 1).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    reader
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Failure::io(LoadError::Unreadable, e))?;
    if bytes.len() as u64 > LIMIT {
        return Err(Failure::new(LoadError::GrewPastLimit));
    }
    if is_binary(&bytes) {
        return Err(Failure::new(LoadError::Binary));
    }
    Ok(bytes)
}

/// A NUL byte within the first [`SNIFF_BYTES`].
fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(SNIFF_BYTES).any(|&b| b == 0)
}

/// Step 3: lossy UTF-8 (an invalid sequence becomes U+FFFD). Valid input is not copied.
fn decode_step(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

/// Step 4: split on `\n`, stripping one trailing `\r`. An empty text is one empty line, and
/// a final `\n` leaves an empty last line (R5.5).
fn split_step(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect()
}

/// The columns char `c` takes at column `col` of a row `width` columns wide (D5, D11): a tab
/// runs to the next multiple of [`TAB_STOP`] (cut at the row's end when it would pass it);
/// any other char is 1 or 2 columns by `unicode-width`, the grid's rule, with a zero-width
/// char taking 0 and a control char 1. The one rule both `layout` and the drawn runs follow.
pub fn char_cols(c: char, col: usize, width: usize) -> usize {
    if c == '\t' {
        let stop = TAB_STOP - col % TAB_STOP;
        if col < width {
            stop.min(width - col)
        } else {
            stop
        }
    } else {
        c.width().unwrap_or(1)
    }
}

/// Lay `lines` out at `width_cols` **text** columns (D5, D11). A row is cut before the char
/// that would pass the width; a char that cannot fit even on an empty row (a wide char at
/// width 0 or 1) takes that row anyway, so this always finishes. Every line has at least one
/// row, starting at char 0. See [`RowMap::text_width`] for window columns → text columns.
pub fn layout(lines: &[String], width_cols: u16) -> RowMap {
    layout_checked(lines, width_cols, &mut || true).unwrap_or_default()
}

/// [`layout`], calling `keep_going` every [`LAYOUT_CHECK_LINES`] lines or
/// [`LAYOUT_CHECK_CHARS`] chars, whichever comes first, and giving up (`None`) when it
/// returns false (D6's closed check inside layout).
pub(crate) fn layout_checked(
    lines: &[String],
    width_cols: u16,
    keep_going: &mut dyn FnMut() -> bool,
) -> Option<RowMap> {
    let width = usize::from(width_cols);
    let mut rows = Vec::with_capacity(lines.len());
    let mut bytes = Vec::with_capacity(lines.len());
    let mut lines_since = 0usize;
    let mut chars_since = 0usize;
    for (line_idx, line) in lines.iter().enumerate() {
        rows.push((line_idx, 0));
        bytes.push(0);
        let mut col = 0usize;
        for (char_idx, (byte_idx, c)) in line.char_indices().enumerate() {
            let mut w = char_cols(c, col, width);
            if col > 0 && col + w > width {
                rows.push((line_idx, char_idx));
                bytes.push(byte_idx);
                col = 0;
                w = char_cols(c, 0, width);
            }
            col += w;
            chars_since += 1;
            if chars_since >= LAYOUT_CHECK_CHARS {
                if !keep_going() {
                    return None;
                }
                chars_since = 0;
                lines_since = 0;
            }
        }
        lines_since += 1;
        if lines_since >= LAYOUT_CHECK_LINES {
            if !keep_going() {
                return None;
            }
            chars_since = 0;
            lines_since = 0;
        }
    }
    Some(RowMap { rows, bytes })
}

/// Smart-case search (D11): up to `cap` matches as `(line, start char, end char)` in
/// haystack chars, and whether more than `cap` exist. Case-sensitive iff the query has an
/// uppercase char; otherwise each haystack and query char is folded with `to_lowercase()`
/// and the folded sequences are compared char by char. A match that starts or ends inside
/// one char's fold is dropped. Matches do not overlap; an empty query matches nothing.
pub fn find_matches(lines: &[String], query: &str, cap: usize) -> (Vec<Match>, bool) {
    match find_matches_with(lines, query, cap, |_| {
        ControlFlow::<Infallible>::Continue(())
    }) {
        Ok(found) => found,
        Err(never) => match never {},
    }
}

/// [`find_matches`], calling `stride(line)` before line 0 and every
/// [`SEARCH_STRIDE_LINES`] lines after, and abandoning the scan with its `Break` value.
pub(crate) fn find_matches_with<B>(
    lines: &[String],
    query: &str,
    cap: usize,
    mut stride: impl FnMut(usize) -> ControlFlow<B>,
) -> Result<(Vec<Match>, bool), B> {
    let mut found = Vec::new();
    let sensitive = query.chars().any(char::is_uppercase);
    let needle: Vec<char> = if sensitive {
        query.chars().collect()
    } else {
        query.chars().flat_map(char::to_lowercase).collect()
    };
    if needle.is_empty() {
        return Ok((found, false));
    }
    let fail = kmp_table(&needle);
    let mut hay = Folded::default();
    for (line_idx, line) in lines.iter().enumerate() {
        if line_idx % SEARCH_STRIDE_LINES == 0 {
            if let ControlFlow::Break(stop) = stride(line_idx) {
                return Err(stop);
            }
        }
        hay.fill(line, sensitive);
        let mut k = 0usize;
        let mut last_end = 0usize;
        for (i, &c) in hay.chars.iter().enumerate() {
            while k > 0 && needle[k] != c {
                k = fail[k - 1];
            }
            if needle[k] == c {
                k += 1;
            }
            if k == needle.len() {
                let end = i + 1;
                let start = end - k;
                k = fail[k - 1];
                if start >= last_end && hay.starts[start] && hay.starts[end] {
                    if found.len() == cap {
                        return Ok((found, true));
                    }
                    found.push((line_idx, hay.owner[start], hay.owner[end - 1] + 1));
                    last_end = end;
                }
            }
        }
    }
    Ok((found, false))
}

/// The KMP failure table: `t[i]` is the longest proper border of `needle[..=i]`.
fn kmp_table(needle: &[char]) -> Vec<usize> {
    let mut table = vec![0usize; needle.len()];
    let mut k = 0usize;
    for i in 1..needle.len() {
        while k > 0 && needle[i] != needle[k] {
            k = table[k - 1];
        }
        if needle[i] == needle[k] {
            k += 1;
        }
        table[i] = k;
    }
    table
}

/// One line, folded: each folded char, the haystack char it came from, and whether a
/// haystack char's fold starts at each position (`starts` has one extra, true, at the end).
#[derive(Default)]
struct Folded {
    chars: Vec<char>,
    owner: Vec<usize>,
    starts: Vec<bool>,
}

impl Folded {
    fn fill(&mut self, line: &str, sensitive: bool) {
        self.chars.clear();
        self.owner.clear();
        self.starts.clear();
        for (idx, c) in line.chars().enumerate() {
            if sensitive {
                self.chars.push(c);
                self.owner.push(idx);
                self.starts.push(true);
            } else {
                for (j, f) in c.to_lowercase().enumerate() {
                    self.chars.push(f);
                    self.owner.push(idx);
                    self.starts.push(j == 0);
                }
            }
        }
        self.starts.push(true);
    }
}

// ---------------------------------------------------------------------------------------
// The worker (D6)
// ---------------------------------------------------------------------------------------

/// Called by the worker after every result it sends, as the overview's `flow_wake` is.
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

/// Colours a document in order, chunk by chunk (D7). The worker calls [`Highlighter::start`]
/// once, after the split, and then [`Highlighter::chunk`] on consecutive [`CHUNK_LINES`]
/// slices, so an implementation carries its parse state across chunks.
pub(crate) trait Highlighter: Send {
    /// Choose the language for `path` (its first line given for a shebang) and return its
    /// name, which goes into [`Document::language`].
    fn start(&mut self, path: &Path, first_line: Option<&str>) -> String;
    /// One entry of spans per line of `lines`, continuing from the previous chunk.
    fn chunk(&mut self, lines: &[String]) -> Vec<Spans>;
}

/// The highlighter an [`Open`] gets unless one is given: syntect over two-face's
/// syntaxes (D7). Tests swap in a gate with [`Open::with_highlighter`].
fn default_highlighter() -> Box<dyn Highlighter> {
    Box::new(crate::highlight::SyntectHighlighter::default())
}

/// What the worker sends (D6, D9). T7's `poll` consumes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WorkerResult {
    /// The text, laid out for [`Document::cols`]. Always the first success result.
    Document(Document),
    /// Spans for lines `from..from + spans.len()`. Chunks arrive in order, after the
    /// document.
    Highlighted { from: usize, spans: Vec<Spans> },
    /// The answer to the search put with `seq`; `capped` when more than [`MATCH_CAP`]
    /// matches exist and only the first [`MATCH_CAP`] are in `list`.
    Matches {
        seq: u64,
        list: Vec<Match>,
        capped: bool,
    },
    /// The answer to the relayout put with `seq`, laid out for `cols` window columns.
    Relayout { seq: u64, rows: RowMap, cols: u16 },
    /// The open failed. The worker has logged it once and exited.
    Failed(LoadError),
}

/// Where the worker's results go. `false` means the receiver is gone, which the worker
/// treats as a close.
pub(crate) trait ResultSink: Send {
    fn send(&self, result: WorkerResult) -> bool;
}

impl ResultSink for mpsc::Sender<WorkerResult> {
    fn send(&self, result: WorkerResult) -> bool {
        mpsc::Sender::send(self, result).is_ok()
    }
}

#[derive(Default)]
struct Slots {
    /// `(seq, window cols)`.
    layout: Option<(u64, u16)>,
    /// `(seq, query)`.
    search: Option<(u64, String)>,
    closed: bool,
}

/// The requests a worker serves (D6): a relayout slot and a search slot, each overwritten by
/// a newer `put` (the latest request wins), and the `closed` flag, under one Mutex + Condvar.
#[derive(Default)]
pub(crate) struct Requests {
    slots: Mutex<Slots>,
    signal: Condvar,
}

impl Requests {
    fn lock(&self) -> MutexGuard<'_, Slots> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ask for a relayout at `cols` **window** columns, replacing an untaken one.
    pub(crate) fn put_layout(&self, seq: u64, cols: u16) {
        self.lock().layout = Some((seq, cols));
        self.signal.notify_all();
    }

    /// Ask for a search, replacing an untaken one and superseding a running one.
    pub(crate) fn put_search(&self, seq: u64, query: String) {
        self.lock().search = Some((seq, query));
        self.signal.notify_all();
    }

    /// Close: set `closed` and wake a parked worker. Once this returns, the worker sends
    /// nothing more.
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.signal.notify_all();
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.lock().closed
    }
}

/// Per-stride search hook, called with the search's `seq` before each stride (test gate).
#[cfg(test)]
pub(crate) type StrideHook = Arc<dyn Fn(u64) + Send + Sync>;
/// Called after each open step, before its closed check (test gate).
#[cfg(test)]
pub(crate) type StepHook = Arc<dyn Fn(Step) + Send + Sync>;

/// D6's open steps, each followed by a closed check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Stat,
    Read,
    Decode,
    Split,
    Layout,
}

/// One open: what to read, the window columns to lay it out for, and how to colour it.
pub(crate) struct Open {
    path: PathBuf,
    cols: u16,
    highlighter: Box<dyn Highlighter>,
    #[cfg(test)]
    stride_hook: Option<StrideHook>,
    #[cfg(test)]
    step_hook: Option<StepHook>,
}

#[allow(dead_code)] // `with_highlighter` is called only by tests
impl Open {
    pub(crate) fn new(path: PathBuf, cols: u16) -> Open {
        Open {
            path,
            cols,
            highlighter: default_highlighter(),
            #[cfg(test)]
            stride_hook: None,
            #[cfg(test)]
            step_hook: None,
        }
    }

    pub(crate) fn with_highlighter(mut self, highlighter: Box<dyn Highlighter>) -> Open {
        self.highlighter = highlighter;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_stride_hook(mut self, hook: StrideHook) -> Open {
        self.stride_hook = Some(hook);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_step_hook(mut self, hook: StepHook) -> Open {
        self.step_hook = Some(hook);
        self
    }
}

/// Start one open's worker (D6) on its own thread. A spawn failure is returned, for the
/// caller to show as [`LoadError::NoThread`]. The handle is never joined.
pub(crate) fn spawn_worker<S: ResultSink + 'static>(
    open: Open,
    requests: Arc<Requests>,
    tx: S,
    wake: Wake,
) -> io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("file-viewer".to_owned())
        .spawn(move || {
            let Open {
                path,
                cols,
                highlighter,
                #[cfg(test)]
                stride_hook,
                #[cfg(test)]
                step_hook,
            } = open;
            let worker = Worker {
                requests,
                sink: tx,
                wake,
                #[cfg(test)]
                stride_hook,
                #[cfg(test)]
                step_hook,
            };
            // `Err(Closed)` is the normal way out; there is nothing to report.
            let _ = worker.run(path, cols, highlighter);
        })
}

/// Run one highlighter call. A panic inside it (syntect, fancy-regex or two-face on input
/// they choke on) is logged once and becomes `None`, so the caller drops the highlighter and
/// the document stays plain text, with relayout and search still served, instead of the
/// panic killing the worker.
fn guarded<T>(path: &Path, call: impl FnOnce() -> T) -> Option<T> {
    match panic::catch_unwind(AssertUnwindSafe(call)) {
        Ok(value) => Some(value),
        Err(_) => {
            tracing::warn!(
                path = %path.display(),
                "file viewer: the highlighter panicked; the rest of the file stays plain"
            );
            None
        }
    }
}

/// The worker was closed (or its receiver dropped): leave.
struct Closed;

/// Why a search stride stopped the scan.
enum Stop {
    Closed,
    Superseded,
    Relayout,
}

struct Worker<S> {
    requests: Arc<Requests>,
    sink: S,
    wake: Wake,
    #[cfg(test)]
    stride_hook: Option<StrideHook>,
    #[cfg(test)]
    step_hook: Option<StepHook>,
}

impl<S: ResultSink> Worker<S> {
    fn run(
        &self,
        path: PathBuf,
        cols: u16,
        mut highlighter: Box<dyn Highlighter>,
    ) -> Result<(), Closed> {
        let lines = match self.open_steps(&path)? {
            Ok(lines) => lines,
            Err(failure) => {
                tracing::warn!(
                    path = %path.display(),
                    error = ?failure.error,
                    cause = ?failure.cause,
                    "file viewer: cannot show file"
                );
                return self.send(WorkerResult::Failed(failure.error));
            }
        };
        let lines: Arc<[String]> = Arc::from(lines);
        let first_line = lines.first().map(String::as_str);
        let language = guarded(&path, || highlighter.start(&path, first_line));
        let highlighting = language.is_some();
        let rows = self.layout_for(&lines, cols)?;
        self.after(Step::Layout)?;
        self.send(WorkerResult::Document(Document {
            path: path.clone(),
            lines: Arc::clone(&lines),
            language: language.unwrap_or_else(|| PLAIN_TEXT.to_owned()),
            rows,
            cols,
        }))?;

        // A highlighter that panicked is not called again: the lines it has not coloured
        // stay plain, and the worker goes on serving relayouts and searches.
        let mut from = if highlighting { 0 } else { lines.len() };
        while from < lines.len() {
            self.serve_pending(&lines)?;
            let to = (from + CHUNK_LINES).min(lines.len());
            let Some(spans) = guarded(&path, || highlighter.chunk(&lines[from..to])) else {
                break;
            };
            self.check()?;
            self.send(WorkerResult::Highlighted { from, spans })?;
            from = to;
        }
        loop {
            self.serve_pending(&lines)?;
            self.park()?;
        }
    }

    /// stat → bounded read → decode → split, with a closed check after each.
    fn open_steps(&self, path: &Path) -> Result<Result<Vec<String>, Failure>, Closed> {
        let size = match stat_step(path) {
            Ok(size) => size,
            Err(failure) => return Ok(Err(failure)),
        };
        self.after(Step::Stat)?;
        let bytes = match open_step(path).and_then(|file| read_step(file, size)) {
            Ok(bytes) => bytes,
            Err(failure) => return Ok(Err(failure)),
        };
        self.after(Step::Read)?;
        let text = decode_step(bytes);
        self.after(Step::Decode)?;
        let lines = split_step(&text);
        drop(text);
        self.after(Step::Split)?;
        Ok(Ok(lines))
    }

    fn after(&self, step: Step) -> Result<(), Closed> {
        #[cfg(test)]
        if let Some(hook) = &self.step_hook {
            hook(step);
        }
        #[cfg(not(test))]
        let _ = step;
        self.check()
    }

    fn check(&self) -> Result<(), Closed> {
        if self.requests.is_closed() {
            Err(Closed)
        } else {
            Ok(())
        }
    }

    /// Send under the requests lock, so a `close` either precedes the check (nothing is
    /// sent) or follows the send. Then wake the UI.
    fn send(&self, result: WorkerResult) -> Result<(), Closed> {
        {
            let slots = self.requests.lock();
            if slots.closed || !self.sink.send(result) {
                return Err(Closed);
            }
        }
        (self.wake)();
        Ok(())
    }

    fn layout_for(&self, lines: &[String], cols: u16) -> Result<RowMap, Closed> {
        let width = RowMap::text_width(cols, lines.len());
        layout_checked(lines, width, &mut || !self.requests.is_closed()).ok_or(Closed)
    }

    fn take_layout(&self) -> Result<Option<(u64, u16)>, Closed> {
        let mut slots = self.requests.lock();
        if slots.closed {
            return Err(Closed);
        }
        Ok(slots.layout.take())
    }

    fn take_search(&self) -> Result<Option<(u64, String)>, Closed> {
        let mut slots = self.requests.lock();
        if slots.closed {
            return Err(Closed);
        }
        Ok(slots.search.take())
    }

    /// Every pending relayout first, then a pending search, until both slots are empty.
    fn serve_pending(&self, lines: &[String]) -> Result<(), Closed> {
        loop {
            if let Some((seq, cols)) = self.take_layout()? {
                self.relayout(lines, seq, cols)?;
            } else if let Some((seq, query)) = self.take_search()? {
                self.search(lines, seq, &query)?;
            } else {
                return Ok(());
            }
        }
    }

    fn relayout(&self, lines: &[String], seq: u64, cols: u16) -> Result<(), Closed> {
        let rows = self.layout_for(lines, cols)?;
        self.send(WorkerResult::Relayout { seq, rows, cols })
    }

    /// Run one search. A newer search abandons it (the caller then serves that one); a
    /// pending relayout is served and the search restarts.
    fn search(&self, lines: &[String], seq: u64, query: &str) -> Result<(), Closed> {
        loop {
            let outcome = find_matches_with(lines, query, MATCH_CAP, |_| {
                #[cfg(test)]
                if let Some(hook) = &self.stride_hook {
                    hook(seq);
                }
                let slots = self.requests.lock();
                if slots.closed {
                    ControlFlow::Break(Stop::Closed)
                } else if slots.search.is_some() {
                    ControlFlow::Break(Stop::Superseded)
                } else if slots.layout.is_some() {
                    ControlFlow::Break(Stop::Relayout)
                } else {
                    ControlFlow::Continue(())
                }
            });
            match outcome {
                Ok((list, capped)) => {
                    return self.send(WorkerResult::Matches { seq, list, capped });
                }
                Err(Stop::Closed) => return Err(Closed),
                Err(Stop::Superseded) => return Ok(()),
                Err(Stop::Relayout) => {
                    while let Some((layout_seq, cols)) = self.take_layout()? {
                        self.relayout(lines, layout_seq, cols)?;
                    }
                }
            }
        }
    }

    /// Wait for a request or a close.
    fn park(&self) -> Result<(), Closed> {
        let mut slots = self.requests.lock();
        while !slots.closed && slots.layout.is_none() && slots.search.is_none() {
            slots = self
                .requests
                .signal
                .wait(slots)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if slots.closed {
            Err(Closed)
        } else {
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------------------
// Test gates (R5.6, R8.6, R10.4), shared with `viewer.rs`'s unit tests
// ---------------------------------------------------------------------------------------

/// A [`Highlighter`] that, inside every chunk, reports the chunk's first line on `entered`
/// and then blocks until the test sends on (or drops) the release sender.
#[cfg(test)]
pub(crate) struct BlockingHighlighter {
    entered: mpsc::Sender<usize>,
    release: mpsc::Receiver<()>,
    next_from: usize,
}

#[cfg(test)]
impl BlockingHighlighter {
    /// The highlighter, the receiver of each entered chunk's `from`, and its release.
    pub(crate) fn gate() -> (
        Box<dyn Highlighter>,
        mpsc::Receiver<usize>,
        mpsc::Sender<()>,
    ) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let highlighter = BlockingHighlighter {
            entered: entered_tx,
            release: release_rx,
            next_from: 0,
        };
        (Box::new(highlighter), entered_rx, release_tx)
    }
}

#[cfg(test)]
impl Highlighter for BlockingHighlighter {
    fn start(&mut self, _path: &Path, _first_line: Option<&str>) -> String {
        "Plain Text".to_owned()
    }

    fn chunk(&mut self, lines: &[String]) -> Vec<Spans> {
        let _ = self.entered.send(self.next_from);
        let _ = self.release.recv();
        self.next_from += lines.len();
        vec![vec![(0..1, [1, 2, 3])]; lines.len()]
    }
}

/// A [`Highlighter`] that panics in [`Highlighter::start`] or in its first
/// [`Highlighter::chunk`], standing in for syntect choking on a file.
#[cfg(test)]
pub(crate) struct PanickingHighlighter {
    pub(crate) in_start: bool,
}

#[cfg(test)]
impl Highlighter for PanickingHighlighter {
    fn start(&mut self, _path: &Path, _first_line: Option<&str>) -> String {
        assert!(!self.in_start, "the test highlighter panics in start");
        "Rust".to_owned()
    }

    fn chunk(&mut self, _lines: &[String]) -> Vec<Spans> {
        panic!("the test highlighter panics in chunk");
    }
}

/// A per-stride search hook that reports each stride's `seq` on the returned receiver and
/// then blocks until the test sends on (or drops) the returned release sender.
#[cfg(test)]
pub(crate) fn stride_gate() -> (StrideHook, mpsc::Receiver<u64>, mpsc::Sender<()>) {
    let (entered_tx, entered_rx) = mpsc::channel::<u64>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    let hook: StrideHook = Arc::new(move |seq| {
        let _ = entered_tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(seq);
        let _ = release_rx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv();
    });
    (hook, entered_rx, release_tx)
}

/// A [`ResultSink`] that forwards to an `mpsc::Sender` and counts every send.
#[cfg(test)]
pub(crate) struct CountingSender {
    inner: mpsc::Sender<WorkerResult>,
    count: Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(test)]
impl CountingSender {
    /// The sink, the receiver its results reach, and the shared send count.
    pub(crate) fn new() -> (
        CountingSender,
        mpsc::Receiver<WorkerResult>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let (tx, rx) = mpsc::channel();
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sink = CountingSender {
            inner: tx,
            count: Arc::clone(&count),
        };
        (sink, rx, count)
    }
}

#[cfg(test)]
impl ResultSink for CountingSender {
    fn send(&self, result: WorkerResult) -> bool {
        self.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.send(result).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    const RECV: Duration = Duration::from_secs(20);
    /// R5.6: a closed worker's `JoinHandle::is_finished()` within 2 s.
    const EXIT: Duration = Duration::from_secs(2);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "crewterm-file-doc-{}-{tag}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            TempDir(dir)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).expect("write temp file");
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn numbered(n: usize) -> Vec<u8> {
        (0..n)
            .map(|i| format!("line {i} a b"))
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    }

    fn strings(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| (*l).to_owned()).collect()
    }

    fn no_wake() -> Wake {
        Arc::new(|| {})
    }

    struct Run {
        requests: Arc<Requests>,
        rx: mpsc::Receiver<WorkerResult>,
        sent: Arc<AtomicUsize>,
        handle: JoinHandle<()>,
    }

    fn start(open: Open) -> Run {
        let requests = Arc::new(Requests::default());
        start_with(open, requests)
    }

    fn start_with(open: Open, requests: Arc<Requests>) -> Run {
        let (sink, rx, sent) = CountingSender::new();
        let handle =
            spawn_worker(open, Arc::clone(&requests), sink, no_wake()).expect("spawn worker");
        Run {
            requests,
            rx,
            sent,
            handle,
        }
    }

    fn recv(rx: &mpsc::Receiver<WorkerResult>) -> WorkerResult {
        rx.recv_timeout(RECV).expect("a worker result")
    }

    fn finished_within(handle: &JoinHandle<()>, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if handle.is_finished() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        handle.is_finished()
    }

    fn expect_document(rx: &mpsc::Receiver<WorkerResult>) -> Document {
        match recv(rx) {
            WorkerResult::Document(doc) => doc,
            other => panic!("expected Document, got {other:?}"),
        }
    }

    fn expect_highlighted(rx: &mpsc::Receiver<WorkerResult>) -> (usize, usize) {
        match recv(rx) {
            WorkerResult::Highlighted { from, spans } => (from, spans.len()),
            other => panic!("expected Highlighted, got {other:?}"),
        }
    }

    // ---- reading: the 16 MiB limit, take(LIMIT + 1), the 8 KiB sniff ----

    #[test]
    fn stat_accepts_exactly_the_limit_and_refuses_one_byte_more() {
        let dir = TempDir::new("limit");
        let exact = dir.file("exact.txt", &[b'a'; SNIFF_BYTES]);
        File::options()
            .write(true)
            .open(&exact)
            .and_then(|f| f.set_len(LIMIT))
            .expect("extend to 16 MiB");
        let lines = read_document(&exact).expect("exactly 16 MiB opens");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].chars().count() as u64, LIMIT);

        let over = dir.file("over.txt", b"");
        File::options()
            .write(true)
            .open(&over)
            .and_then(|f| f.set_len(LIMIT + 1))
            .expect("extend to 16 MiB + 1");
        assert_eq!(
            read_document(&over),
            Err(LoadError::TooLarge { size: LIMIT + 1 })
        );
        assert_eq!(LIMIT, 16_777_216);
    }

    #[test]
    fn read_lines_refuses_a_stat_over_the_limit_before_reading() {
        assert_eq!(
            Document::read_lines(LIMIT + 1, io::empty()),
            Err(LoadError::TooLarge { size: LIMIT + 1 })
        );
        assert_eq!(
            Document::read_lines(LIMIT, io::empty()),
            Ok(vec![String::new()])
        );
    }

    #[test]
    fn the_read_accepts_exactly_the_limit_and_refuses_the_extra_byte() {
        let exact = Document::read_lines(10, io::repeat(b'a').take(LIMIT)).expect("16 MiB");
        assert_eq!(exact[0].len() as u64, LIMIT);
        assert_eq!(
            Document::read_lines(10, io::repeat(b'a').take(LIMIT + 1)),
            Err(LoadError::GrewPastLimit)
        );
    }

    /// An endless reader that fails once far more than `LIMIT + 1` bytes were pulled, so a
    /// read without `take(LIMIT + 1)` reports `Unreadable` instead of hanging.
    struct Endless {
        pulled: u64,
    }

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pulled > LIMIT + 1 + 1024 * 1024 {
                return Err(io::Error::other("read far past the limit"));
            }
            buf.fill(b'a');
            self.pulled += buf.len() as u64;
            Ok(buf.len())
        }
    }

    #[test]
    fn the_read_pulls_at_most_limit_plus_one_bytes() {
        let mut reader = Endless { pulled: 0 };
        let result = read_step(&mut reader, 10).map_err(|f| f.error);
        assert_eq!(result, Err(LoadError::GrewPastLimit));
        assert_eq!(reader.pulled, LIMIT + 1);
    }

    #[test]
    fn a_nul_inside_the_first_8_kib_is_binary_and_one_after_is_not() {
        let mut inside = vec![b'a'; SNIFF_BYTES + 10];
        inside[SNIFF_BYTES - 1] = 0;
        assert_eq!(
            Document::read_lines(inside.len() as u64, inside.as_slice()),
            Err(LoadError::Binary)
        );
        let mut after = vec![b'a'; SNIFF_BYTES + 10];
        after[SNIFF_BYTES] = 0;
        assert!(Document::read_lines(after.len() as u64, after.as_slice()).is_ok());
        assert_eq!(SNIFF_BYTES, 8192);
    }

    #[test]
    fn decode_and_split_keep_invalid_utf8_crlf_and_empty_text() {
        assert_eq!(
            split_step(&decode_step(b"a\xffb\r\nc".to_vec())),
            strings(&["a\u{FFFD}b", "c"])
        );
        assert_eq!(split_step(&decode_step(Vec::new())), strings(&[""]));
        assert_eq!(
            split_step(&decode_step(b"x\n".to_vec())),
            strings(&["x", ""])
        );
        // Only one trailing `\r` is stripped, and an inner one is kept.
        assert_eq!(split_step("a\r\r\nb\rc"), strings(&["a\r", "b\rc"]));
    }

    #[test]
    fn read_document_maps_missing_folder_and_unreadable() {
        let dir = TempDir::new("errors");
        assert_eq!(
            read_document(&dir.0.join("gone.rs")),
            Err(LoadError::NotFound)
        );
        assert_eq!(read_document(&dir.0), Err(LoadError::NotRegular));
        let secret = dir.file("secret.txt", b"hidden");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000))
            .expect("chmod 000");
        assert_eq!(read_document(&secret), Err(LoadError::Unreadable));
        let ok = dir.file("a.rs", b"fn main() {}\n");
        assert_eq!(read_document(&ok), Ok(strings(&["fn main() {}", ""])));
    }

    // ---- messages ----

    #[test]
    fn each_error_has_d9s_message() {
        let cases = [
            (LoadError::NotFound, "File not found: a.rs"),
            (LoadError::NotRegular, "Not a regular file: a.rs"),
            (
                LoadError::TooLarge { size: LIMIT + 1 },
                "a.rs is 16.0 MB — too large to view (limit 16.0 MB)",
            ),
            (
                LoadError::TooLarge {
                    size: 20 * 1024 * 1024 + 512 * 1024,
                },
                "a.rs is 20.5 MB — too large to view (limit 16.0 MB)",
            ),
            (
                LoadError::GrewPastLimit,
                "a.rs is over 16.0 MB — too large to view",
            ),
            (LoadError::Unreadable, "Cannot read a.rs"),
            (LoadError::Binary, "a.rs looks like a binary file"),
            (LoadError::NoThread, "Cannot open a.rs: no thread available"),
        ];
        for (error, message) in cases {
            assert_eq!(error.message("a.rs"), message);
        }
        assert_eq!(
            LoadError::NotFound.message_for(Path::new("/x/y/gone.rs")),
            "File not found: gone.rs"
        );
        assert_eq!(file_name(Path::new("/")), "/");
    }

    #[test]
    fn format_size_is_base_1024_with_one_decimal() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(1024 * 1024 - 1), "1.0 MB");
        assert_eq!(format_size(LIMIT), "16.0 MB");
        assert_eq!(format_size(LIMIT + 1), "16.0 MB");
        assert_eq!(format_size(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
    }

    // ---- layout ----

    #[test]
    fn char_cols_follows_tab_stops_and_the_width_rule() {
        assert_eq!(char_cols('\t', 0, 80), 4);
        assert_eq!(char_cols('\t', 1, 80), 3);
        assert_eq!(char_cols('\t', 3, 80), 1);
        assert_eq!(char_cols('\t', 4, 80), 4);
        // Cut at the row's end rather than overflowing it.
        assert_eq!(char_cols('\t', 0, 2), 2);
        assert_eq!(char_cols('\t', 72, 74), 2);
        assert_eq!(char_cols('a', 0, 80), 1);
        assert_eq!(char_cols('가', 0, 80), 2);
        assert_eq!(char_cols('\u{301}', 0, 80), 0);
    }

    #[test]
    fn layout_wraps_tabs_at_the_row_and_keeps_wide_chars_whole() {
        // A tab that reaches the next stop exactly fits; the next char wraps.
        let rows = layout(&strings(&["ab\tc\td"]), 6);
        assert_eq!(rows.rows, vec![(0, 0), (0, 5)]);
        // A wide char at width 1 takes its own row, and so does each one after it.
        let rows = layout(&strings(&["가나a"]), 1);
        assert_eq!(rows.rows, vec![(0, 0), (0, 1), (0, 2)]);
        // An empty line is one row.
        assert_eq!(layout(&strings(&[""]), 0).rows, vec![(0, 0)]);
    }

    #[test]
    fn layout_checks_every_4096_lines() {
        let lines = vec!["a".to_owned(); 3 * LAYOUT_CHECK_LINES + 5];
        let mut checks = 0;
        let rows = layout_checked(&lines, 10, &mut || {
            checks += 1;
            true
        });
        assert_eq!(rows.map(|r| r.len()), Some(lines.len()));
        assert_eq!(checks, 3);
        assert_eq!(LAYOUT_CHECK_LINES, 4096);
        let mut checks = 0;
        assert_eq!(
            layout_checked(&lines, 10, &mut || {
                checks += 1;
                false
            }),
            None
        );
        assert_eq!(checks, 1);
    }

    #[test]
    fn layout_checks_every_1_mib_chars_inside_one_line() {
        let lines = vec!["a".repeat(2 * LAYOUT_CHECK_CHARS + 10)];
        let mut checks = 0;
        let rows = layout_checked(&lines, 1000, &mut || {
            checks += 1;
            true
        });
        assert!(rows.is_some());
        assert_eq!(checks, 2);
        assert_eq!(LAYOUT_CHECK_CHARS, 1_048_576);
        assert_eq!(layout_checked(&lines, 1000, &mut || false), None);
    }

    #[test]
    fn row_map_lookups() {
        let lines = strings(&["abcdefghij", "xy", ""]);
        let map = layout(&lines, 4);
        assert_eq!(map.rows, vec![(0, 0), (0, 4), (0, 8), (1, 0), (2, 0)]);
        assert_eq!(map.row_of(0, 0), 0);
        assert_eq!(map.row_of(0, 5), 1);
        assert_eq!(map.row_of(0, 9), 2);
        assert_eq!(map.row_of(1, 1), 3);
        assert_eq!(map.row_of(9, 0), 4);
        assert_eq!(RowMap::default().row_of(3, 3), 0);
        assert!(map.is_line_start(0));
        assert!(!map.is_line_start(1));
        assert!(!map.is_line_start(99));
        assert_eq!(map.row_range(1, &lines), Some((0, 4..8)));
        assert_eq!(map.row_range(2, &lines), Some((0, 8..10)));
        assert_eq!(map.row_range(4, &lines), Some((2, 0..0)));
        assert_eq!(map.row_range(5, &lines), None);
        assert_eq!(map.len(), 5);
        assert!(!map.is_empty());
    }

    /// Each row's byte start is the byte offset of its start char, so a row slices out of
    /// its line without a walk from the line's start.
    #[test]
    fn each_row_keeps_its_start_as_a_byte_offset() {
        let lines = strings(&["가나다라", "ab\tc", ""]);
        let map = layout(&lines, 4);
        assert_eq!(map.rows, vec![(0, 0), (0, 2), (1, 0), (1, 3), (2, 0)]);
        let bytes: Vec<_> = (0..map.len()).map(|r| map.byte_start(r)).collect();
        assert_eq!(bytes, vec![Some(0), Some(6), Some(0), Some(3), Some(0)]);
        assert_eq!(map.byte_start(5), None);
        for (r, &(line, ch)) in map.rows.iter().enumerate() {
            let byte = map.byte_start(r).expect("a byte start");
            let by_chars: String = lines[line].chars().skip(ch).collect();
            assert_eq!(&lines[line][byte..], by_chars, "row {r}");
        }
    }

    #[test]
    fn gutter_and_text_width() {
        assert_eq!(RowMap::gutter_width(1), 3);
        assert_eq!(RowMap::gutter_width(9), 3);
        assert_eq!(RowMap::gutter_width(10), 4);
        assert_eq!(RowMap::gutter_width(1234), 6);
        assert_eq!(RowMap::text_width(80, 1234), 74);
        assert_eq!(RowMap::text_width(5, 1234), 2);
        assert_eq!(RowMap::text_width(0, 1), 2);
    }

    // ---- search ----

    #[test]
    fn search_strides_every_4096_lines() {
        for (n, want) in [
            (2 * SEARCH_STRIDE_LINES, vec![0, 4096]),
            (2 * SEARCH_STRIDE_LINES + 1, vec![0, 4096, 8192]),
        ] {
            let lines = vec!["x".to_owned(); n];
            let mut seen = Vec::new();
            let found = find_matches_with(&lines, "x", usize::MAX, |line| {
                seen.push(line);
                ControlFlow::<()>::Continue(())
            });
            assert_eq!(found.map(|(list, _)| list.len()), Ok(n));
            assert_eq!(seen, want);
        }
        let lines = vec!["x".to_owned(); 10];
        assert_eq!(
            find_matches_with(&lines, "x", 100, |_| ControlFlow::Break(7)),
            Err(7)
        );
    }

    #[test]
    fn the_cap_reports_capped_only_when_more_exist() {
        let exact = vec!["x".repeat(5)];
        assert!(!find_matches(&exact, "x", 5).1);
        let over = vec!["x".repeat(6)];
        let (list, capped) = find_matches(&over, "x", 5);
        assert_eq!((list.len(), capped), (5, true));
        assert_eq!(list[4], (0, 4, 5));
        assert_eq!(find_matches(&over, "x", 0), (Vec::new(), true));
    }

    #[test]
    fn smart_case_folds_per_char_and_drops_fold_inner_matches() {
        let lines = strings(&["Error error ERROR", "İstanbul", "aaaa", "straße STRASSE"]);
        assert_eq!(
            find_matches(&lines, "error", 100).0,
            vec![(0, 0, 5), (0, 6, 11), (0, 12, 17)]
        );
        assert_eq!(find_matches(&lines, "Error", 100).0, vec![(0, 0, 5)]);
        assert!(find_matches(&lines, "i", 100)
            .0
            .iter()
            .all(|&(line, _, _)| line != 1));
        // `i̇` (i + U+0307) covers all of `İ`'s fold, so `i̇st` is haystack chars 0..3.
        assert_eq!(find_matches(&lines, "i\u{307}st", 100).0, vec![(1, 0, 3)]);
        // Non-overlapping, leftmost first.
        assert_eq!(
            find_matches(&lines, "aa", 100).0,
            vec![(2, 0, 2), (2, 2, 4)]
        );
        assert_eq!(find_matches(&lines, "", 100), (Vec::new(), false));
        // Later matches on a line report haystack chars after a multi-char fold.
        assert_eq!(find_matches(&lines, "e", 100).0.len(), 5);
        let l = strings(&["İxİx"]);
        assert_eq!(find_matches(&l, "x", 100).0, vec![(0, 1, 2), (0, 3, 4)]);
    }

    // ---- the worker ----

    #[test]
    fn the_worker_sends_the_document_then_1000_line_chunks() {
        let dir = TempDir::new("chunks");
        let path = dir.file("a.txt", &numbered(5_000));
        let run = start(Open::new(path.clone(), 80));
        let doc = expect_document(&run.rx);
        assert_eq!(doc.path, path);
        assert_eq!(doc.lines.len(), 5_000);
        assert_eq!(doc.language, "Plain Text");
        assert_eq!(doc.cols, 80);
        // 4 digits + 2 → 74 text columns.
        assert_eq!(doc.rows, layout(&doc.lines, 74));
        let chunks: Vec<_> = (0..5).map(|_| expect_highlighted(&run.rx)).collect();
        assert_eq!(
            chunks,
            vec![
                (0, 1000),
                (1000, 1000),
                (2000, 1000),
                (3000, 1000),
                (4000, 1000)
            ]
        );
        assert_eq!(CHUNK_LINES, 1000);
        run.requests.close();
        assert!(finished_within(&run.handle, EXIT));
    }

    #[test]
    fn a_failed_open_sends_the_error_and_exits() {
        let dir = TempDir::new("fail");
        let run = start(Open::new(dir.0.join("gone.rs"), 80));
        assert_eq!(recv(&run.rx), WorkerResult::Failed(LoadError::NotFound));
        assert!(finished_within(&run.handle, EXIT));
        let bin = dir.file("bin.dat", b"ab\0cd");
        let run = start(Open::new(bin, 80));
        assert_eq!(recv(&run.rx), WorkerResult::Failed(LoadError::Binary));
        assert!(finished_within(&run.handle, EXIT));
    }

    /// The check immediately before a send is the only one between a failed `stat` and its
    /// `Failed`, so a worker closed before it starts sends nothing.
    #[test]
    fn a_closed_worker_sends_no_failure() {
        let dir = TempDir::new("closed-fail");
        let requests = Arc::new(Requests::default());
        requests.close();
        let run = start_with(Open::new(dir.0.join("gone.rs"), 80), requests);
        assert!(finished_within(&run.handle, EXIT));
        assert_eq!(run.sent.load(Ordering::SeqCst), 0);
    }

    /// R5.6: a close after each open step stops the worker before the next step, and
    /// nothing is sent.
    #[test]
    fn the_worker_exits_after_each_open_step() {
        let dir = TempDir::new("steps");
        let path = dir.file("a.txt", &numbered(10));
        let order = [
            Step::Stat,
            Step::Read,
            Step::Decode,
            Step::Split,
            Step::Layout,
        ];
        for (at, &target) in order.iter().enumerate() {
            let requests = Arc::new(Requests::default());
            let seen = Arc::new(Mutex::new(Vec::new()));
            let hook: StepHook = {
                let requests = Arc::clone(&requests);
                let seen = Arc::clone(&seen);
                Arc::new(move |step| {
                    seen.lock().expect("steps").push(step);
                    if step == target {
                        requests.close();
                    }
                })
            };
            let run = start_with(Open::new(path.clone(), 80).with_step_hook(hook), requests);
            assert!(finished_within(&run.handle, EXIT), "{target:?}");
            assert_eq!(run.sent.load(Ordering::SeqCst), 0, "{target:?}");
            assert_eq!(*seen.lock().expect("steps"), order[..=at].to_vec());
        }
    }

    /// R5.6: parked after highlighting.
    #[test]
    fn a_parked_worker_exits_at_once_on_close() {
        let dir = TempDir::new("parked");
        let run = start(Open::new(dir.file("a.txt", &numbered(10)), 80));
        expect_document(&run.rx);
        expect_highlighted(&run.rx);
        thread::sleep(Duration::from_millis(50));
        assert!(!run.handle.is_finished(), "parks until close");
        let sent = run.sent.load(Ordering::SeqCst);
        run.requests.close();
        assert!(finished_within(&run.handle, EXIT));
        assert_eq!(run.sent.load(Ordering::SeqCst), sent);
    }

    /// R5.6: inside a highlight chunk, held by the blocking highlighter.
    #[test]
    fn a_worker_inside_a_chunk_exits_after_it_and_sends_nothing() {
        let dir = TempDir::new("chunk-exit");
        let (highlighter, entered, release) = BlockingHighlighter::gate();
        let open = Open::new(dir.file("a.txt", &numbered(3_000)), 80).with_highlighter(highlighter);
        let run = start(open);
        expect_document(&run.rx);
        assert_eq!(entered.recv_timeout(RECV), Ok(0));
        let sent = run.sent.load(Ordering::SeqCst);
        run.requests.close();
        drop(release);
        assert!(finished_within(&run.handle, EXIT));
        assert_eq!(run.sent.load(Ordering::SeqCst), sent);
        assert!(entered.try_recv().is_err(), "no second chunk after close");
    }

    /// R5.6: inside a search stride, held by the stride hook.
    #[test]
    fn a_worker_inside_a_search_stride_exits_and_sends_nothing() {
        let dir = TempDir::new("stride-exit");
        let (hook, entered, release) = stride_gate();
        let run = start(Open::new(dir.file("a.txt", &numbered(10)), 80).with_stride_hook(hook));
        expect_document(&run.rx);
        expect_highlighted(&run.rx);
        run.requests.put_search(1, "line".to_owned());
        assert_eq!(entered.recv_timeout(RECV), Ok(1));
        let sent = run.sent.load(Ordering::SeqCst);
        run.requests.close();
        drop(release);
        assert!(finished_within(&run.handle, EXIT));
        assert_eq!(run.sent.load(Ordering::SeqCst), sent);
    }

    #[test]
    fn a_dropped_receiver_ends_the_worker() {
        let dir = TempDir::new("dropped");
        let (highlighter, entered, release) = BlockingHighlighter::gate();
        let open = Open::new(dir.file("a.txt", &numbered(10)), 80).with_highlighter(highlighter);
        let run = start(open);
        expect_document(&run.rx);
        assert_eq!(entered.recv_timeout(RECV), Ok(0));
        drop(run.rx);
        drop(release);
        assert!(finished_within(&run.handle, EXIT));
    }

    /// R8.6 (worker half): a newer query abandons the running scan at its next stride.
    #[test]
    fn a_newer_search_supersedes_a_running_one() {
        let dir = TempDir::new("supersede");
        let (hook, entered, release) = stride_gate();
        let run = start(Open::new(dir.file("a.txt", &numbered(10_000)), 80).with_stride_hook(hook));
        expect_document(&run.rx);
        for _ in 0..10 {
            expect_highlighted(&run.rx);
        }
        run.requests.put_search(1, "a".to_owned());
        assert_eq!(entered.recv_timeout(RECV), Ok(1));
        run.requests.put_search(2, "b".to_owned());
        drop(release);
        match recv(&run.rx) {
            WorkerResult::Matches { seq, list, capped } => {
                assert_eq!(seq, 2);
                assert_eq!((list.len(), capped), (10_000, false));
            }
            other => panic!("expected Matches, got {other:?}"),
        }
        let strides: Vec<u64> = entered.try_iter().collect();
        assert_eq!(strides, vec![2, 2, 2], "no further stride for `a`");
        thread::sleep(Duration::from_millis(50));
        assert!(run.rx.try_recv().is_err(), "nothing for the abandoned `a`");
        run.requests.close();
        assert!(finished_within(&run.handle, EXIT));
    }

    /// R10.4 (worker half): the search put during chunk 1 is answered between chunks 1 and 2.
    #[test]
    fn r10_4_search_is_served_between_highlight_chunks() {
        let dir = TempDir::new("between");
        let (highlighter, entered, release) = BlockingHighlighter::gate();
        let open = Open::new(dir.file("a.txt", &numbered(5_000)), 80).with_highlighter(highlighter);
        let run = start(open);
        expect_document(&run.rx);
        assert_eq!(entered.recv_timeout(RECV), Ok(0));
        run.requests.put_search(1, "line 4999 ".to_owned());
        release.send(()).expect("release chunk 1");
        assert_eq!(expect_highlighted(&run.rx), (0, 1000));
        assert_eq!(
            recv(&run.rx),
            WorkerResult::Matches {
                seq: 1,
                list: vec![(4999, 0, 10)],
                capped: false
            }
        );
        drop(release);
        let rest: Vec<usize> = (0..4).map(|_| expect_highlighted(&run.rx).0).collect();
        assert_eq!(rest, vec![1000, 2000, 3000, 4000]);
        run.requests.close();
        assert!(finished_within(&run.handle, EXIT));
    }

    #[test]
    fn a_relayout_is_served_before_a_search_between_chunks() {
        let dir = TempDir::new("relayout-first");
        let (highlighter, entered, release) = BlockingHighlighter::gate();
        let open = Open::new(dir.file("a.txt", &numbered(2_000)), 80).with_highlighter(highlighter);
        let run = start(open);
        let doc = expect_document(&run.rx);
        assert_eq!(entered.recv_timeout(RECV), Ok(0));
        run.requests.put_search(1, "line 1 ".to_owned());
        run.requests.put_layout(5, 30);
        run.requests.put_layout(6, 12);
        release.send(()).expect("release chunk 1");
        assert_eq!(expect_highlighted(&run.rx), (0, 1000));
        assert_eq!(
            recv(&run.rx),
            WorkerResult::Relayout {
                seq: 6,
                rows: layout(&doc.lines, 6),
                cols: 12
            },
            "the newer relayout replaced the untaken one; 12 − 6 gutter columns"
        );
        assert!(matches!(
            recv(&run.rx),
            WorkerResult::Matches { seq: 1, .. }
        ));
        drop(release);
        assert_eq!(expect_highlighted(&run.rx), (1000, 1000));
        run.requests.close();
        assert!(finished_within(&run.handle, EXIT));
    }

    #[test]
    fn a_relayout_during_a_search_is_served_and_the_search_restarts() {
        let dir = TempDir::new("restart");
        let (hook, entered, release) = stride_gate();
        let run = start(Open::new(dir.file("a.txt", &numbered(10)), 80).with_stride_hook(hook));
        let doc = expect_document(&run.rx);
        expect_highlighted(&run.rx);
        run.requests.put_search(1, "line".to_owned());
        assert_eq!(entered.recv_timeout(RECV), Ok(1));
        run.requests.put_layout(2, 40);
        release.send(()).expect("release the first stride");
        assert_eq!(
            recv(&run.rx),
            WorkerResult::Relayout {
                seq: 2,
                rows: layout(&doc.lines, 36),
                cols: 40
            }
        );
        assert_eq!(entered.recv_timeout(RECV), Ok(1), "the search restarts");
        drop(release);
        match recv(&run.rx) {
            WorkerResult::Matches { seq, list, .. } => assert_eq!((seq, list.len()), (1, 10)),
            other => panic!("expected Matches, got {other:?}"),
        }
        run.requests.close();
        assert!(finished_within(&run.handle, EXIT));
    }

    /// A highlighter that panics does not kill the worker: the document arrives (plain text
    /// when `start` panicked), no chunk is sent, and search and relayout are still served.
    #[test]
    fn a_panicking_highlighter_leaves_a_plain_document_and_a_live_worker() {
        let dir = TempDir::new("panic");
        let path = dir.file("a.rs", &numbered(2_500));
        for (in_start, language) in [(true, "Plain Text"), (false, "Rust")] {
            let open = Open::new(path.clone(), 80)
                .with_highlighter(Box::new(PanickingHighlighter { in_start }));
            let run = start(open);
            let doc = expect_document(&run.rx);
            assert_eq!(doc.language, language, "in_start {in_start}");
            run.requests.put_search(1, "line 2499 ".to_owned());
            assert_eq!(
                recv(&run.rx),
                WorkerResult::Matches {
                    seq: 1,
                    list: vec![(2499, 0, 10)],
                    capped: false
                },
                "in_start {in_start}: no Highlighted, and the search is answered"
            );
            run.requests.put_layout(2, 40);
            assert!(matches!(
                recv(&run.rx),
                WorkerResult::Relayout { seq: 2, .. }
            ));
            assert!(!run.handle.is_finished(), "parked, not dead");
            run.requests.close();
            assert!(finished_within(&run.handle, EXIT));
        }
    }

    /// R8.2 (worker half): the worker caps a search at 10,000 matches.
    #[test]
    fn the_worker_caps_a_search_at_10000_matches() {
        let dir = TempDir::new("cap");
        let text = vec!["x".repeat(100); 120].join("\n");
        let run = start(Open::new(dir.file("x.txt", text.as_bytes()), 80));
        expect_document(&run.rx);
        expect_highlighted(&run.rx);
        run.requests.put_search(3, "x".to_owned());
        match recv(&run.rx) {
            WorkerResult::Matches { seq, list, capped } => {
                assert_eq!((seq, list.len(), capped), (3, 10_000, true));
            }
            other => panic!("expected Matches, got {other:?}"),
        }
        run.requests.close();
        assert!(finished_within(&run.handle, EXIT));
    }

    #[test]
    fn the_worker_wakes_after_every_send() {
        let dir = TempDir::new("wake");
        let wakes = Arc::new(AtomicUsize::new(0));
        let wake: Wake = {
            let wakes = Arc::clone(&wakes);
            Arc::new(move || {
                wakes.fetch_add(1, Ordering::SeqCst);
            })
        };
        let requests = Arc::new(Requests::default());
        let (tx, rx) = mpsc::channel();
        let handle = spawn_worker(
            Open::new(dir.file("a.txt", &numbered(1_500)), 80),
            Arc::clone(&requests),
            tx,
            wake,
        )
        .expect("spawn");
        expect_document(&rx);
        expect_highlighted(&rx);
        expect_highlighted(&rx);
        thread::sleep(Duration::from_millis(20));
        assert_eq!(wakes.load(Ordering::SeqCst), 3);
        requests.close();
        assert!(finished_within(&handle, EXIT));
    }
}
