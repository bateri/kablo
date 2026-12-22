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

use std::collections::{HashMap, HashSet};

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

/// What the writer of a kept screen remembers between two looks at it: how each block ended
/// (the marks that say so are kept only for a while) and the number each saved block has,
/// which does not change when the lines above it leave the history.
#[derive(Debug, Default)]
pub struct Keeper {
    roles: HashMap<String, Stripe>,
    numbers: HashMap<String, u32>,
    last: u32,
}

impl Keeper {
    /// Takes how the blocks ended from the OSC 133 marks, oldest first: a block that starts
    /// (`A`) has not ended, one that ends (`D` with a code) has its role from the code.
    pub(crate) fn learn<'a>(&mut self, marks: impl Iterator<Item = &'a [u8]>) {
        for payload in marks {
            let Some(uri) = anchor_of(payload) else {
                continue;
            };
            match letter(payload) {
                Some(b'A') => {
                    self.roles.remove(&uri);
                }
                Some(b'D') => {
                    let code = payload
                        .split(|&byte| byte == b';')
                        .nth(2)
                        .and_then(|code| std::str::from_utf8(code).ok())
                        .and_then(|code| code.parse::<i32>().ok());
                    match code {
                        Some(0) => self.roles.insert(uri, Stripe::Success),
                        Some(_) => self.roles.insert(uri, Stripe::Error),
                        None => self.roles.remove(&uri),
                    };
                }
                _ => {}
            }
        }
    }

    /// The role of the block this link marks, when it is one that has finished.
    fn stripe(&self, uri: &str) -> Option<Stripe> {
        Stripe::of_saved(uri).or_else(|| self.roles.get(uri).copied())
    }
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
pub(crate) fn end_of(grid: &Grid<Cell>, cut: &Cut) -> i32 {
    let cursor = grid.cursor.point.line.0;
    match cut {
        Cut::Anchor(uri) => {
            anchor_top(grid, cursor, uri).unwrap_or_else(|| wrapped_top(grid, cursor))
        }
        Cut::BeforeCursor => wrapped_top(grid, cursor),
        Cut::ThroughCursor => cursor + 1,
    }
}

/// The top row of the run of rows that carry this link, the lowest such run at or above
/// `row`.
fn anchor_top(grid: &Grid<Cell>, row: i32, uri: &str) -> Option<i32> {
    let top = grid.topmost_line().0;
    let carries = |line: i32| {
        grid[Line(line)]
            .into_iter()
            .any(|cell| cell.hyperlink().is_some_and(|link| link.uri() == uri))
    };
    let found = (top..=row).rev().find(|&line| carries(line))?;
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

/// The rows from `top` down to `end` (exclusive; line 0 is the screen's top row) as logical
/// lines, each as its own VT bytes. Trailing empty rows are left out, so the last line ends
/// with the break the new shell's first prompt starts after.
///
/// `skip_first` leaves out the first logical line: in a full history it may be the rest of one
/// whose first rows are gone.
pub(crate) fn lines(
    grid: &Grid<Cell>,
    top: i32,
    end: i32,
    skip_first: bool,
    keeper: &mut Keeper,
) -> Vec<Vec<u8>> {
    let end = end.min(grid.bottommost_line().0 + 1);
    let mut rows: Vec<Vec<&Cell>> = (top.max(grid.topmost_line().0)..end)
        .map(|line| grid[Line(line)].into_iter().collect())
        .collect();
    let Some(last) = rows
        .iter()
        .rposition(|cells| wrapped(cells) || content_end(cells) > 0)
    else {
        return Vec::new();
    };
    rows.truncate(last + 1);
    // A link of the screen to the link it is kept with, for this look: the numbers of the
    // blocks that are still here stay, those of the blocks that left are dropped.
    let mut seen: HashSet<String> = HashSet::new();
    let mut lines = Vec::new();
    let mut start = 0;
    for index in 0..rows.len() {
        if index + 1 < rows.len() && rows.get(index).is_some_and(|cells| wrapped(cells)) {
            continue;
        }
        let line = rows.get(start..=index).unwrap_or_default();
        start = index + 1;
        lines.push(write_line(line, &mut |cell| {
            let link = cell.hyperlink()?;
            let uri = link.uri();
            let stripe = keeper.stripe(uri)?;
            let number = match keeper.numbers.get(uri) {
                Some(&number) => number,
                None => {
                    keeper.last = keeper.last.saturating_add(1);
                    keeper.numbers.insert(uri.to_owned(), keeper.last);
                    keeper.last
                }
            };
            seen.insert(uri.to_owned());
            // No parameters: the saved anchor carries no `id`.
            Some(format!(";{SAVED_ANCHOR}{number}.{}", stripe.name()))
        }));
    }
    keeper.numbers.retain(|uri, _| seen.contains(uri));
    // A role that is still among the marks is learnt again at the next look.
    keeper.roles.retain(|uri, _| seen.contains(uri));
    if skip_first && !lines.is_empty() {
        lines.remove(0);
    }
    lines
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

/// Whether the row continues on the next one (alacritty puts the flag on the row's last cell).
fn wrapped(cells: &[&Cell]) -> bool {
    cells
        .last()
        .is_some_and(|cell| cell.flags.contains(Flags::WRAPLINE))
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
