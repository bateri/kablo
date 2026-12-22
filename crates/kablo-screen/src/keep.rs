//! What is kept on disk of a screen: the rows of the primary screen and its history as VT
//! bytes, one logical line at a time, so that a terminal started again shows them above its
//! new shell.
//!
//! What is written: text, the pen (foreground and background, named, 256 and truecolour kept
//! apart, bold, dim, italic, inverse, hidden, the five underline styles with their colour,
//! strikeout), a cell's zero-width characters behind its base character, and the link of a
//! **finished** block, rewritten as a saved one ([`SAVED_ANCHOR`]) that carries the block's
//! role. What is never written, by construction: the alternate screen, the modes, the cursor,
//! the shell's marks, a sequence the stream stopped in, pictures, the clipboard, the title and,
//! while the shell waits for input, the row of its prompt with what is typed on it.
//!
//! A line here is a run of rows that wrap into one another. Every line is written from the
//! default pen with no link open and ends with both closed and a line break, so each one reads
//! alone and dropping lines from either end leaves the others as they were.

use std::collections::{HashMap, HashSet, VecDeque};

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use kablo_bateri::paths::{BLOCK_ANCHOR, REMOTE_BLOCK_ANCHOR, SAVED_ANCHOR};

/// The colour a finished block is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stripe {
    Success,
    Error,
}

impl Stripe {
    fn name(self) -> &'static str {
        match self {
            Stripe::Success => "success",
            Stripe::Error => "error",
        }
    }

    /// The role of a saved anchor, `None` for any other link.
    pub(crate) fn of_saved(uri: &str) -> Option<Stripe> {
        let (number, role) = uri.strip_prefix(SAVED_ANCHOR)?.split_once('.')?;
        number.parse::<u32>().ok()?;
        match role {
            "success" => Some(Stripe::Success),
            "error" => Some(Stripe::Error),
            _ => None,
        }
    }
}

/// What a line takes in a kept file besides its bytes.
const FRAMING: usize = 4;

/// What the writer of a kept screen remembers between two looks at it: the lines it read, so
/// that the next look reads only what came since, how each block ended (the marks that say so
/// are kept only for a while) and the number each saved block has, which does not change when
/// the lines above it leave the history.
#[derive(Clone, Debug, Default)]
pub struct Keeper {
    names: Names,
    held: Held,
}

#[derive(Clone, Debug, Default)]
struct Names {
    roles: HashMap<String, Stripe>,
    numbers: HashMap<String, u32>,
    last: u32,
    /// The links whose role the marks say differently since the last look.
    changed: HashSet<String>,
}

impl Names {
    /// The role of the block this link marks, when it is one that has finished.
    fn stripe(&self, uri: &str) -> Option<Stripe> {
        Stripe::of_saved(uri).or_else(|| self.roles.get(uri).copied())
    }

    fn number(&mut self, uri: &str) -> u32 {
        if let Some(&number) = self.numbers.get(uri) {
            return number;
        }
        self.last = self.last.saturating_add(1);
        self.numbers.insert(uri.to_owned(), self.last);
        self.last
    }
}

/// One logical line as it is kept.
#[derive(Clone, Debug)]
struct Logical {
    /// The row it starts on, counted from the first that ever went into the history.
    start: i64,
    rows: i32,
    bytes: Vec<u8>,
    /// The block links of its cells.
    blocks: Vec<String>,
}

/// What a search for the rows of a waiting prompt found, so that the next one for it need not
/// go through the history again.
#[derive(Clone, Debug)]
struct Anchor {
    uri: String,
    /// The top row of the run found. `None`: no row of the history at `pushed` carries it.
    top: Option<i64>,
    /// The grid's `history_pushed` when it was searched for.
    pushed: i64,
}

/// What the rows of the last look were read from: while it is the same, the history holds the
/// rows it held, and those that came since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    /// Which terminal ([`Screen`](crate::Screen) may build a new one).
    pub(crate) terminal: u64,
    /// The grid's `history_epoch`.
    pub(crate) epoch: u64,
    /// The history is being forgotten and is not looked at.
    pub(crate) hidden: bool,
}

/// The lines of the last look, oldest first: `older`, `history`, `screen`.
#[derive(Clone, Debug, Default)]
struct Held {
    of: Option<Stamp>,
    /// The grid's `history_pushed` at the last look.
    pushed: i64,
    /// Lines from before what the terminal has, given by [`Keeper::hold`].
    older: VecDeque<Vec<u8>>,
    /// The lines that are whole in the history: their rows do not change.
    history: VecDeque<Logical>,
    /// The lines that reach the screen, read at every look.
    screen: Vec<Logical>,
    /// What `older` and `history` take.
    bytes: usize,
    /// How many lines of `history` carry each block link.
    uses: HashMap<String, u32>,
    /// The rows of history the terminal is set to keep.
    rows_kept: usize,
    /// The rows of the history under the last one with something on it, `from..to`.
    blank: Option<(i64, i64)>,
    /// The last search for a waiting prompt's rows.
    anchor: Option<Anchor>,
    rows_read: usize,
}

/// What became of the kept lines since the look before: `front` of them left from the start and
/// `back` from the end, the last `added` of what there is now are new, and the lines at
/// `patched` are not what they were. With `whole` none of this is told: take them all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub whole: bool,
    pub front: usize,
    pub back: usize,
    pub added: usize,
    pub patched: Vec<usize>,
}

impl Keeper {
    /// Takes how the blocks ended from the OSC 133 marks, oldest first: a block that starts
    /// (`A`) has not ended, one that ends (`D` with a code) has its role from the code.
    pub(crate) fn learn<'a>(&mut self, marks: impl Iterator<Item = &'a [u8]>) {
        let roles = &mut self.names.roles;
        // What each link the marks name had before them.
        let mut before: HashMap<String, Option<Stripe>> = HashMap::new();
        for payload in marks {
            let Some(uri) = anchor_of(payload) else {
                continue;
            };
            before
                .entry(uri.clone())
                .or_insert_with(|| roles.get(&uri).copied());
            match letter(payload) {
                Some(b'A') => {
                    roles.remove(&uri);
                }
                Some(b'D') => {
                    let code = payload
                        .split(|&byte| byte == b';')
                        .nth(2)
                        .and_then(|code| std::str::from_utf8(code).ok())
                        .and_then(|code| code.parse::<i32>().ok());
                    match code {
                        Some(0) => roles.insert(uri, Stripe::Success),
                        Some(_) => roles.insert(uri, Stripe::Error),
                        None => roles.remove(&uri),
                    };
                }
                _ => {}
            }
        }
        let differs =
            |(uri, had): (String, Option<Stripe>)| (roles.get(&uri).copied() != had).then_some(uri);
        self.names
            .changed
            .extend(before.into_iter().filter_map(differs));
    }

    /// How many lines the last look left.
    pub fn len(&self) -> usize {
        self.held.older.len() + self.held.history.len() + self.held.screen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The line at `at`, the oldest being at 0.
    pub fn line(&self, at: usize) -> Option<&[u8]> {
        let held = &self.held;
        if let Some(line) = held.older.get(at) {
            return Some(line);
        }
        let at = at - held.older.len();
        match held.history.get(at) {
            Some(line) => Some(&line.bytes),
            None => held
                .screen
                .get(at - held.history.len())
                .map(|line| line.bytes.as_slice()),
        }
    }

    /// The lines of the last look, oldest first.
    pub fn lines(&self) -> impl Iterator<Item = &[u8]> {
        let older = self.held.older.iter().map(Vec::as_slice);
        older.chain(self.terminal_lines())
    }

    /// Those of them that were read from the terminal, not given by [`Keeper::hold`].
    pub fn terminal_lines(&self) -> impl Iterator<Item = &[u8]> {
        let held = &self.held;
        let history = held.history.iter();
        history
            .chain(&held.screen)
            .map(|line| line.bytes.as_slice())
    }

    /// What the lines take in a kept file.
    pub fn bytes(&self) -> usize {
        self.held.bytes + taken(&self.held.screen)
    }

    /// Puts `older` before what is read from the terminal, in the place of what was given
    /// before. They go from the oldest on, once there are as many lines after them as the
    /// terminal keeps rows of history. The next [`Change`] does not tell of this: whoever
    /// follows the changes takes the lines anew.
    pub fn hold(&mut self, older: Vec<Vec<u8>>) {
        let held = &mut self.held;
        let size = |lines: &VecDeque<Vec<u8>>| -> usize {
            lines.iter().map(|line| line.len() + FRAMING).sum()
        };
        held.bytes -= size(&held.older);
        held.older = older.into();
        held.bytes += size(&held.older);
    }

    /// Forgets every line that was read or given: the next look reads them all.
    pub fn clear(&mut self) {
        self.held = Held::default();
    }

    /// Drops the oldest lines until what there is takes `limit` at most, telling `change` of
    /// it. The screen's own lines stay.
    pub fn trim(&mut self, change: &mut Change, limit: usize) {
        self.held.trim(change, limit);
    }

    /// The next look reads every row again.
    pub fn read_again(&mut self) {
        self.held.of = None;
    }

    /// How many rows the last look read.
    pub fn rows_read(&self) -> usize {
        self.held.rows_read
    }
}

fn taken(lines: &[Logical]) -> usize {
    lines.iter().map(|line| line.bytes.len() + FRAMING).sum()
}

/// The letter of an OSC 133 mark's payload.
fn letter(payload: &[u8]) -> Option<u8> {
    match payload.split(|&byte| byte == b';').nth(1)? {
        [letter] => Some(*letter),
        _ => None,
    }
}

/// The link the cells of this mark's block carry, when the mark names its block.
fn anchor_of(payload: &[u8]) -> Option<String> {
    payload.split(|&byte| byte == b';').find_map(|field| {
        let (prefix, number) = if let Some(number) = field.strip_prefix(b"bt_block=") {
            (BLOCK_ANCHOR, number)
        } else {
            (REMOTE_BLOCK_ANCHOR, field.strip_prefix(b"bt_remote=")?)
        };
        let number = std::str::from_utf8(number).ok()?;
        Some(format!("{prefix}{number}"))
    })
}

/// Where the kept screen stops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cut {
    /// The shell waits for input: before the top row of this block's link.
    Anchor(String),
    /// No shell integration, or one that does not name its blocks, waiting: before the line
    /// the cursor is on.
    BeforeCursor,
    /// A command runs: through the cursor's row.
    ThroughCursor,
}

/// Where to stop, from the OSC 133 marks, oldest first: the newest of a prompt (`A`), its end
/// (`B`) and a command's start (`C`) says whether the shell waits.
pub(crate) fn cut<'a>(marks: impl DoubleEndedIterator<Item = &'a [u8]>) -> Cut {
    let mut any = false;
    let mut waiting = false;
    for payload in marks.rev() {
        any = true;
        match letter(payload) {
            Some(b'A') => {
                waiting = true;
                if let Some(uri) = anchor_of(payload) {
                    return Cut::Anchor(uri);
                }
            }
            Some(b'B') => waiting = true,
            Some(b'C') => break,
            _ => {}
        }
    }
    if waiting || !any {
        Cut::BeforeCursor
    } else {
        Cut::ThroughCursor
    }
}

/// The row (exclusive) the kept screen stops at, on a grid whose cursor is the primary
/// screen's.
fn end_of(grid: &Grid<Cell>, cut: &Cut) -> i32 {
    let cursor = grid.cursor.point.line.0;
    match cut {
        // A prompt that waits and is not there; `look` searches for it first.
        Cut::Anchor(_) | Cut::BeforeCursor => wrapped_top(grid, cursor),
        Cut::ThroughCursor => cursor + 1,
    }
}

/// The top row of the run of rows that carry this link, the lowest such run at or above
/// `row`, looked for down to `floor`: the run itself may go past it.
fn anchor_top(grid: &Grid<Cell>, row: i32, uri: &str, floor: i32) -> Option<i32> {
    let top = grid.topmost_line().0;
    let carries = |line: i32| {
        grid[Line(line)]
            .into_iter()
            .any(|cell| cell.hyperlink().is_some_and(|link| link.uri() == uri))
    };
    let found = (top.max(floor)..=row).rev().find(|&line| carries(line))?;
    Some(
        (top..=found)
            .rev()
            .take_while(|&line| carries(line))
            .last()
            .unwrap_or(found),
    )
}

/// The top row of the logical line `row` is on: upward while the row above wraps into it.
fn wrapped_top(grid: &Grid<Cell>, row: i32) -> i32 {
    let top = grid.topmost_line().0;
    let last = grid.columns().saturating_sub(1);
    let mut line = row;
    while line > top
        && grid[Line(line - 1)][Column(last)]
            .flags
            .contains(Flags::WRAPLINE)
    {
        line -= 1;
    }
    line
}

/// The row's cells.
fn row(grid: &Grid<Cell>, line: i32) -> Vec<&Cell> {
    grid[Line(line)].into_iter().collect()
}

/// Alacritty puts the flag on the row's last cell.
fn wraps(grid: &Grid<Cell>, line: i32) -> bool {
    grid[Line(line)][Column(grid.columns().saturating_sub(1))]
        .flags
        .contains(Flags::WRAPLINE)
}

/// The rows from `from` to `to` of a grid, one logical line.
fn read(grid: &Grid<Cell>, names: &mut Names, from: i32, to: i32, pushed: i64) -> Logical {
    let rows: Vec<Vec<&Cell>> = (from..=to).map(|line| row(grid, line)).collect();
    let mut blocks: Vec<String> = Vec::new();
    let bytes = write_line(&rows, &mut |cell| {
        let link = cell.hyperlink()?;
        let uri = link.uri();
        let block = [BLOCK_ANCHOR, REMOTE_BLOCK_ANCHOR, SAVED_ANCHOR]
            .iter()
            .any(|prefix| uri.starts_with(prefix));
        if block && blocks.last().is_none_or(|last| last != uri) {
            blocks.push(uri.to_owned());
        }
        let stripe = names.stripe(uri)?;
        let number = names.number(uri);
        // No parameters: the saved anchor carries no `id`.
        Some(format!(";{SAVED_ANCHOR}{number}.{}", stripe.name()))
    });
    Logical {
        start: pushed + i64::from(from),
        rows: to - from + 1,
        bytes,
        blocks,
    }
}

/// The rows of the history and the screen down to where `cut` says, as logical lines, each as
/// its own VT bytes, left in `keeper`. Trailing empty rows are left out, so the last line ends
/// with the break the new shell's first prompt starts after. In a full history (one of
/// `rows_kept` rows) the first logical line is left out: it may be the rest of one whose first
/// rows are gone. Lines go past `limit` bytes from the oldest.
///
/// The rows of the history are read once: a look after another one of the same `of` reads
/// those that came since and the screen's, and tells what became of the lines.
pub(crate) fn look(
    grid: &Grid<Cell>,
    of: Stamp,
    cut: &Cut,
    rows_kept: usize,
    limit: usize,
    keeper: &mut Keeper,
) -> Change {
    let Keeper { names, held } = keeper;
    let pushed = i64::try_from(grid.history_pushed()).unwrap_or(i64::MAX);
    // A history that is being forgotten is not looked at.
    let top = if of.hidden { 0 } else { grid.topmost_line().0 };
    let full = !of.hidden && rows_kept > 0 && grid.history_size() >= rows_kept;
    let line = |row: i64| i32::try_from(row - pushed).unwrap_or(0).max(top);
    let again = held.of == Some(of);
    if !again {
        held.anchor = None;
    }
    let end = match cut {
        Cut::Anchor(uri) => {
            // Only the rows that came since the last search for it, or down to where it was
            // found: a prompt that is not there must not cost the whole history each time.
            let was = held.anchor.as_ref().filter(|anchor| &anchor.uri == uri);
            let floor = was.map_or(top, |was| {
                line(was.top.map_or(was.pushed, |top| top.min(was.pushed)))
            });
            let cursor = grid.cursor.point.line.0;
            let mut found = anchor_top(grid, cursor, uri, floor);
            if found.is_none() && was.is_some_and(|was| was.top.is_some()) {
                found = anchor_top(grid, cursor, uri, top);
            }
            held.anchor = Some(Anchor {
                uri: uri.clone(),
                top: found.map(|row| pushed + i64::from(row)),
                pushed,
            });
            found.unwrap_or_else(|| wrapped_top(grid, cursor))
        }
        _ => end_of(grid, cut),
    };
    let end = end.min(grid.bottommost_line().0 + 1);
    held.rows_read = 0;
    let blank = held.blank.filter(|_| again);
    let mut last = end - 1;
    while last >= top {
        if let Some((from, to)) = blank
            && (from..to).contains(&(pushed + i64::from(last)))
        {
            // Read empty before, and a row of the history does not change.
            last = i32::try_from(from - pushed)
                .unwrap_or(top)
                .saturating_sub(1);
            continue;
        }
        if wraps(grid, last) || content_end(&row(grid, last)) != 0 {
            break;
        }
        last -= 1;
        held.rows_read += 1;
    }
    let from = pushed + i64::from(last.saturating_add(1).max(top));
    let to = pushed + i64::from(end.min(0));
    held.blank = (from < to).then_some((from, to));
    held.rows_kept = rows_kept;
    let at = At {
        grid,
        pushed,
        top,
        last,
        full,
    };
    // Every row that came since must still be there.
    let since = again && (0..=i64::from(-top)).contains(&(pushed - held.pushed));
    // When more came than the history holds, whatever was from before is beyond it too.
    if again && !since {
        held.drop_older();
    }
    let change = since.then(|| held.advance(&at, names)).flatten();
    let mut change = change.unwrap_or_else(|| held.reread(&at, names, limit));
    held.of = Some(of);
    held.pushed = pushed;
    held.trim(&mut change, limit);
    let shown: HashSet<&str> = held
        .screen
        .iter()
        .flat_map(|line| line.blocks.iter().map(String::as_str))
        .collect();
    let kept = |uri: &String| held.uses.contains_key(uri) || shown.contains(uri.as_str());
    names.numbers.retain(|uri, _| kept(uri));
    // A role that is still among the marks is learnt again at the next look.
    names.roles.retain(|uri, _| kept(uri));
    change
}

/// What one look reads: the rows `top..=last` of a grid that has `pushed` rows into its
/// history.
struct At<'a> {
    grid: &'a Grid<Cell>,
    pushed: i64,
    top: i32,
    last: i32,
    full: bool,
}

impl At<'_> {
    /// The line of the grid that the row counted `start` is on.
    fn line(&self, start: i64) -> i32 {
        i32::try_from(start - self.pushed).unwrap_or(0)
    }
}

impl Held {
    /// Reads what came since the last look. `None` when what is held no longer says where it
    /// stands.
    fn advance(&mut self, at: &At<'_>, names: &mut Names) -> Option<Change> {
        let last = at.pushed + i64::from(at.last);
        let mut tail: VecDeque<Vec<u8>> = self.screen.drain(..).map(|line| line.bytes).collect();
        // A line that reaches below the last row is not one of the history any more.
        while self
            .history
            .back()
            .is_some_and(|line| line.start + i64::from(line.rows) - 1 > last)
        {
            if let Some(line) = self.history.pop_back() {
                self.release(&line.blocks);
                self.bytes -= line.bytes.len() + FRAMING;
                tail.push_front(line.bytes);
            }
        }
        let mut front = 0;
        if at.full {
            let top = at.pushed + i64::from(at.top);
            while self.history.front().is_some_and(|line| line.start <= top) {
                if self.older.is_empty() {
                    self.drop_oldest();
                    front += 1;
                } else if let Some(line) = self.history.pop_front() {
                    // Behind older lines nothing is taken out of the middle.
                    self.release(&line.blocks);
                    self.older.push_back(line.bytes);
                }
            }
            if self.history.is_empty() {
                return None;
            }
        }
        // The blocks that ended since: the lines that carry their links now say how.
        let mut patched = Vec::new();
        let changed = std::mem::take(&mut names.changed);
        if changed.iter().any(|uri| self.uses.contains_key(uri)) {
            for (index, line) in self.history.iter_mut().enumerate() {
                if !line.blocks.iter().any(|uri| changed.contains(uri)) {
                    continue;
                }
                let from = at.line(line.start);
                let new = read(at.grid, names, from, from + line.rows - 1, at.pushed);
                self.rows_read += usize::try_from(new.rows).unwrap_or(0);
                if new.bytes != line.bytes {
                    patched.push(self.older.len() + index);
                    self.bytes = self.bytes - line.bytes.len() + new.bytes.len();
                }
                *line = new;
            }
        }
        let before = self.history.len();
        let next = self
            .history
            .back()
            .map(|line| line.start + i64::from(line.rows));
        let first = next.map_or(at.top, |start| at.line(start));
        let mut from = first;
        for line in first..=at.last {
            if line < at.last && wraps(at.grid, line) {
                continue;
            }
            let new = read(at.grid, names, from, line, at.pushed);
            self.rows_read += usize::try_from(new.rows).unwrap_or(0);
            if line < 0 && !wraps(at.grid, line) {
                self.push(new);
            } else {
                self.screen.push(new);
            }
            from = line + 1;
        }
        let new = || {
            let pushed = self.history.range(before..);
            pushed.chain(&self.screen).map(|line| &line.bytes)
        };
        let same = tail.iter().zip(new()).take_while(|(a, b)| a == b).count();
        Some(Change {
            whole: false,
            front,
            back: tail.len() - same,
            added: new().count() - same,
            patched,
        })
    }

    /// Reads from the last row up, until the oldest or `limit`.
    fn reread(&mut self, at: &At<'_>, names: &mut Names, limit: usize) -> Change {
        self.history.clear();
        self.screen.clear();
        self.uses.clear();
        names.changed.clear();
        self.bytes = self.older.iter().map(|line| line.len() + FRAMING).sum();
        let numbered = names.last;
        // Newest first.
        let mut history: Vec<Logical> = Vec::new();
        let (mut of_history, mut of_screen) = (0, 0);
        let mut to = at.last;
        while to >= at.top {
            let mut from = to;
            while from > at.top && wraps(at.grid, from - 1) {
                from -= 1;
            }
            if at.full && from == at.top {
                break;
            }
            let new = read(at.grid, names, from, to, at.pushed);
            self.rows_read += usize::try_from(new.rows).unwrap_or(0);
            let takes = new.bytes.len() + FRAMING;
            if to < 0 && !wraps(at.grid, to) {
                if of_history + takes > room(limit, of_screen) {
                    self.drop_older();
                    break;
                }
                of_history += takes;
                history.push(new);
            } else {
                of_screen += takes;
                self.screen.push(new);
            }
            to = from - 1;
        }
        // Blocks are numbered from the oldest down.
        if names.last > numbered {
            names.numbers.retain(|_, number| *number <= numbered);
            names.last = numbered;
            let oldest_first = history.iter_mut().rev().chain(self.screen.iter_mut().rev());
            for line in oldest_first.filter(|line| !line.blocks.is_empty()) {
                let from = at.line(line.start);
                *line = read(at.grid, names, from, from + line.rows - 1, at.pushed);
            }
        }
        for line in history.into_iter().rev() {
            self.push(line);
        }
        self.screen.reverse();
        Change {
            whole: true,
            ..Change::default()
        }
    }

    fn push(&mut self, line: Logical) {
        for uri in &line.blocks {
            *self.uses.entry(uri.clone()).or_insert(0) += 1;
        }
        self.bytes += line.bytes.len() + FRAMING;
        self.history.push_back(line);
    }

    /// Takes the links of a line that left `history` out of the counts.
    fn release(&mut self, blocks: &[String]) {
        for uri in blocks {
            if let Some(count) = self.uses.get_mut(uri) {
                *count -= 1;
                if *count == 0 {
                    self.uses.remove(uri);
                }
            }
        }
    }

    /// Drops the oldest line of `history`.
    fn drop_oldest(&mut self) {
        if let Some(line) = self.history.pop_front() {
            self.release(&line.blocks);
            self.bytes -= line.bytes.len() + FRAMING;
        }
    }

    fn drop_older(&mut self) {
        for line in self.older.drain(..) {
            self.bytes -= line.len() + FRAMING;
        }
    }

    fn trim(&mut self, change: &mut Change, limit: usize) {
        let room = room(limit, taken(&self.screen));
        let mut dropped = 0;
        // Lines of before are kept while the history they were part of would hold them.
        let beyond = |held: &Held| {
            held.rows_kept > 0
                && !held.older.is_empty()
                && held.older.len() + held.history.len() > held.rows_kept
        };
        while self.bytes > room || beyond(self) {
            if let Some(line) = self.older.pop_front() {
                self.bytes -= line.len() + FRAMING;
            } else if self.history.is_empty() {
                break;
            } else {
                self.drop_oldest();
            }
            dropped += 1;
        }
        if dropped == 0 || change.whole {
            return;
        }
        // What was there before and is there still, ahead of what is new.
        let kept = self.older.len() + self.history.len() + self.screen.len() + dropped;
        if dropped > kept - change.added {
            change.whole = true;
            return;
        }
        change.front += dropped;
        change.patched.retain(|&at| at >= dropped);
        for at in &mut change.patched {
            *at -= dropped;
        }
    }
}

/// What the lines above the screen may take of `limit`. A part of it is set aside for the
/// screen, so that the oldest line kept does not move back and forth with what is shown.
fn room(limit: usize, of_screen: usize) -> usize {
    limit.saturating_sub(of_screen.max(limit / 16))
}

/// The flags the pen carries; the rest (wrap, wide, spacer) are geometry.
const STYLE: Flags = Flags::BOLD
    .union(Flags::DIM)
    .union(Flags::ITALIC)
    .union(Flags::INVERSE)
    .union(Flags::HIDDEN)
    .union(Flags::STRIKEOUT)
    .union(Flags::ALL_UNDERLINES);

/// The flags that make a blank cell visible; a trailing blank without them (and on the
/// default background) is dropped.
const VISIBLE_BLANK: Flags = Flags::INVERSE
    .union(Flags::STRIKEOUT)
    .union(Flags::ALL_UNDERLINES);

/// The cell attributes SGR can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pen {
    fg: Color,
    bg: Color,
    underline_color: Option<Color>,
    flags: Flags,
}

impl Pen {
    const DEFAULT: Self = Self {
        fg: Color::Named(NamedColor::Foreground),
        bg: Color::Named(NamedColor::Background),
        underline_color: None,
        flags: Flags::empty(),
    };

    fn of(cell: &Cell) -> Self {
        Self {
            fg: cell.fg,
            bg: cell.bg,
            underline_color: cell.underline_color(),
            flags: cell.flags & STYLE,
        }
    }
}

/// One logical line: `rows` wrap one into the next. The replay may be of any width, so nothing
/// names a column or leans on where a row ends: a tab comes back as a blank, and the rows
/// rewrap by themselves.
///
/// Only the difference of the pen is written between two cells, and at the end the link is
/// closed and the pen goes back to the default before the break, because the rows a line feed
/// opens are filled with the cursor's template.
///
/// Known limit: a row a wide character wrapped (it did not fit and left its spacer) whose
/// continuation was erased comes back joined to the row after it at the same width.
fn write_line(rows: &[Vec<&Cell>], link_of: &mut dyn FnMut(&Cell) -> Option<String>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pen = Pen::DEFAULT;
    let mut open: Option<String> = None;
    for (index, cells) in rows.iter().enumerate() {
        let mut end = if index + 1 < rows.len() {
            cells.len()
        } else {
            content_end(cells)
        };
        // The row before carried no break: its wrap happens when this row's first cell is
        // written. A continuation erased since (`ED 1`, `EL 2`) is blank and would write
        // nothing, and the two rows would come back as one.
        if index > 0 {
            end = end.max(1).min(cells.len());
        }
        for cell in cells.get(..end).unwrap_or_default() {
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let anchor = link_of(cell);
            if anchor != open {
                out.extend_from_slice(b"\x1b]8;");
                out.extend_from_slice(anchor.as_deref().unwrap_or(";").as_bytes());
                out.push(0x07);
                open = anchor;
            }
            let next = Pen::of(cell);
            transition(&mut out, pen, next);
            pen = next;
            if cell.c == '\t' {
                push_char(&mut out, ' ');
            } else {
                push_char(&mut out, cell.c);
                for &extra in cell.zerowidth().unwrap_or_default() {
                    push_char(&mut out, extra);
                }
            }
        }
    }
    if open.is_some() {
        out.extend_from_slice(b"\x1b]8;;\x07");
    }
    if pen != Pen::DEFAULT {
        out.extend_from_slice(b"\x1b[0m");
    }
    out.extend_from_slice(b"\r\n");
    out
}

/// The number of cells up to the last one that is not a default blank.
fn content_end(cells: &[&Cell]) -> usize {
    cells
        .iter()
        .rposition(|cell| !default_blank(cell))
        .map_or(0, |index| index + 1)
}

/// A blank a line break can stand in for: a space (or a spacer) on the default background,
/// with nothing drawn over it. The foreground is invisible on a space.
fn default_blank(cell: &Cell) -> bool {
    (cell.c == ' ' || cell.c == '\0')
        && cell.bg == Color::Named(NamedColor::Background)
        && !cell.flags.intersects(VISIBLE_BLANK)
        && cell.zerowidth().is_none_or(<[char]>::is_empty)
}

fn push_char(out: &mut Vec<u8>, ch: char) {
    // A NUL cell is an untouched cell; it reads as a space.
    let ch = if ch == '\0' { ' ' } else { ch };
    let mut buf = [0; 4];
    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
}

/// Writes the SGR that turns `from` into `to`; nothing if they are equal.
///
/// `22` cancels bold **and** dim, so when one of the two goes the survivor is set again. The
/// underline styles exclude one another (alacritty clears all five before setting one), so a
/// change is a single `4:n` or `24`.
fn transition(out: &mut Vec<u8>, from: Pen, to: Pen) {
    if from == to {
        return;
    }
    let mut codes: Vec<String> = Vec::new();
    let removed = from.flags - to.flags;
    let mut added = to.flags - from.flags;
    if removed.intersects(Flags::BOLD | Flags::DIM) {
        codes.push("22".to_owned());
        added |= to.flags & (Flags::BOLD | Flags::DIM);
    }
    for (flag, code) in [
        (Flags::ITALIC, "23"),
        (Flags::INVERSE, "27"),
        (Flags::HIDDEN, "28"),
        (Flags::STRIKEOUT, "29"),
    ] {
        if removed.contains(flag) {
            codes.push(code.to_owned());
        }
    }
    let underline = to.flags & Flags::ALL_UNDERLINES;
    if from.flags & Flags::ALL_UNDERLINES != underline {
        codes.push(underline_code(underline).to_owned());
    }
    for (flag, code) in [
        (Flags::BOLD, "1"),
        (Flags::DIM, "2"),
        (Flags::ITALIC, "3"),
        (Flags::INVERSE, "7"),
        (Flags::HIDDEN, "8"),
        (Flags::STRIKEOUT, "9"),
    ] {
        if added.contains(flag) {
            codes.push(code.to_owned());
        }
    }
    if from.fg != to.fg {
        codes.push(color_code(to.fg, Layer::Foreground));
    }
    if from.bg != to.bg {
        codes.push(color_code(to.bg, Layer::Background));
    }
    if from.underline_color != to.underline_color {
        codes.push(match to.underline_color {
            Some(color) => color_code(color, Layer::Underline),
            None => "59".to_owned(),
        });
    }
    out.extend_from_slice(b"\x1b[");
    out.extend_from_slice(codes.join(";").as_bytes());
    out.push(b'm');
}

fn underline_code(underline: Flags) -> &'static str {
    if underline.contains(Flags::DOUBLE_UNDERLINE) {
        "4:2"
    } else if underline.contains(Flags::UNDERCURL) {
        "4:3"
    } else if underline.contains(Flags::DOTTED_UNDERLINE) {
        "4:4"
    } else if underline.contains(Flags::DASHED_UNDERLINE) {
        "4:5"
    } else if underline.contains(Flags::UNDERLINE) {
        "4"
    } else {
        "24"
    }
}

/// Which colour an SGR sets.
#[derive(Clone, Copy)]
enum Layer {
    Foreground,
    Background,
    Underline,
}

/// The SGR of a colour. A named colour stays named (`31`, not `38;5;1`), because the parser
/// keeps the two apart and a theme draws them apart. The named colours SGR cannot produce (the
/// cursor's, the dim and bright foregrounds) fall to the default: they never come out of the
/// parser.
fn color_code(color: Color, layer: Layer) -> String {
    let (base, bright, default, extended) = match layer {
        Layer::Foreground => (30, 90, "39", "38"),
        Layer::Background => (40, 100, "49", "48"),
        Layer::Underline => (0, 0, "59", "58"),
    };
    match color {
        Color::Spec(rgb) => format!("{extended};2;{};{};{}", rgb.r, rgb.g, rgb.b),
        Color::Indexed(index) => format!("{extended};5;{index}"),
        Color::Named(named) => {
            let index = named as usize;
            match (layer, index) {
                // `58` has no named form; the palette slot is the same colour.
                (Layer::Underline, 0..=15) => format!("58;5;{index}"),
                (_, 0..=7) => (base + index).to_string(),
                (_, 8..=15) => (bright + index - 8).to_string(),
                _ => default.to_owned(),
            }
        }
    }
}

#[cfg(test)]
mod tests;
