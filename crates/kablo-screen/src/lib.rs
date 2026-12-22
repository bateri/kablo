//! A terminal's screen as VT bytes.
//!
//! [`Screen`] keeps a screen from the bytes a program writes, with the same parser
//! (`alacritty_terminal` and its `vte`, the fork this repository carries) bateri uses, and
//! [`Screen::image`] writes it back as VT bytes that build the same screen in any other
//! terminal: feed the image to a fresh terminal of the same size, then the bytes that
//! follow, and its screen is the one the stream would have made. A client that missed more
//! output than anyone kept gets the picture and carries on from live output.
//!
//! **What an image carries**: both screens and which one is active; the scrollback (as
//! much as the screen was made to keep); every cell's characters (a base character and
//! the zero-width ones behind it, so a cluster travels as its bytes and the receiving
//! terminal clusters it as it likes), its colours — named, 256 and truecolour kept apart,
//! the underline colour too — and bold, dim, italic, inverse, hidden, strikeout and the
//! five underline styles; wide characters; which rows wrap into the next; OSC 8 links with
//! their ids; both cursors of each screen (position, a wrap waiting to happen, pen, open
//! link, character sets) and the cursor's shape and blinking; the scrolling region; the
//! tab stops; the active character set; the modes (cursor keys and keypad, the mouse modes
//! and encodings, bracketed paste, focus reports, wrap, insert, origin, newline, alternate
//! scroll, cursor visibility); the kitty keyboard stacks of both screens; the title and
//! the title stack; the palette changes (OSC 4, 10, 11, 12).
//!
//! **Two modes the emulator has no bit for travel too**: SGR-pixel mouse (`?1016`) and
//! in-band size reports (`?2048`) are dropped by `alacritty_terminal`, so the screen
//! follows the stream for them itself (`kept`) and the image turns on the ones that are on
//! (`CSI ? 1016 h`, `CSI ? 2048 h`), after everything else; a full reset (`ESC c`) turns them
//! off. The screen only remembers them: it sends no report of the size when `?2048` is
//! turned on, which is the terminal's owner to do.
//!
//! **The shell's marks travel too** (`marks`): a shell integrated with its terminal says where
//! its prompts and commands start and end (OSC 133), its directory (OSC 7) and, to bateri, the
//! line it edits (OSC 8133), and the emulator drops all of it. The screen follows the stream
//! for the state they leave — every prompt mark (the newest 128 KiB of them), each host's last
//! directory, the last dock mark of each kind that says what is so — and the image ends with
//! them in the order they came, after the modes, so a terminal that builds its blocks and its
//! prompt from them has them back with the screen. Neither `ESC c` nor a forget of the history
//! takes them away.
//!
//! **What the program says of itself is kept apart** ([`Status`]): the records it keeps with
//! `OSC 7501` (read with the rules of `kablo_proto::program_status`), the bell, notifications
//! (`OSC 9`, `OSC 777`) and whether a command is running. The screen reads no clock; whoever
//! looks at it stamps the time of what it sees change. It is not in an image (a client fed
//! one would act on it again) and a rebuild of the screen from its image keeps it; a relay that
//! is replaced leaves it to the next with the marks ([`Screen::marks_left`]), and a screen that
//! did not get it says it does not know the records ([`Status::known`]).
//!
//! **What it does not**: kitty graphics (the parser drops those commands; an image is a
//! text screen); any other mode `alacritty_terminal` keeps no bit for; the selection and vi mode, which are the terminal's own; a title that was never set
//! after one that was comes back as the empty title; G2 or G3 as the active character set
//! comes back as G0 (no sequence invokes them). The order the image is written in, and the
//! limits that come from the writer driving the terminal, are in the header of `image.rs`.
//!
//! **A read can end inside a sequence** (or inside one character's UTF-8), and a client
//! that gets the image and then the bytes after that read would see the rest of a sequence
//! whose start it never had. The image therefore ends with the bytes of that open
//! sequence (the parser has acted on none of them yet) and the receiving parser picks the
//! sequence up where this one stands.
//!
//! **Synchronized updates are not held back**: a parser that buffers the bytes between
//! `?2026h` and `?2026l` would leave the screen behind the stream for up to a timeout, and
//! a screen that nothing wakes up cannot wait one out. The bytes are applied as they come;
//! the sequences themselves still go to a client in the live stream, where a terminal
//! that honours them does.
//!
//! **Reading a screen without writing it**: [`Screen::text`] is the text that is shown (the
//! scrollback above it when asked, wrapped rows joined when asked), [`Screen::modes`] the
//! modes the program set and [`Key::encode`] the bytes a key is in those modes; a key
//! is typed to a program the way a terminal would, whether or not one is attached.
//!
//! The terminal answers some questions by itself (device attributes, the cursor position,
//! mode reports); [`Screen::take_replies`] hands those bytes to whoever should write them
//! to the program. It says it is the terminal bateri is ([`PRIMARY_DEVICE_ATTRIBUTES`]).
//! Questions that need the terminal's owner (colours, the clipboard, the size in pixels,
//! pictures) get no answer.

mod image;
mod keep;
mod kept;
mod keys;
mod marks;
mod skim;
mod status;
mod tail;
mod text;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, Handler, Processor, Timeout};

pub use keep::{Change, Keeper};
pub use keys::{Key, Modes, Mods};
pub use status::{Notice, Status};

/// What a screen leaves for the one that takes its place when the relay that kept it is replaced
/// ([`Screen::leave`], [`Screen::after`]): the screen itself, which the stream the next relay can
/// still read may no longer say (a program that moved to the alternate screen, set a mode or
/// named the window long ago and has printed a lot since).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    /// The size the bytes were written for.
    pub columns: u16,
    /// The size the bytes were written for.
    pub rows: u16,
    /// A forget of the scrollback waits for the program to give the primary screen back
    /// ([`Screen::forget_history`]).
    pub forgetting: bool,
    /// The screen as [`Screen::image`] writes it, without the shell's marks.
    pub bytes: Vec<u8>,
}

use image::Size;
use tail::Tail;

/// How many bytes of the terminal's own answers wait to be taken; past that they are
/// dropped. A program that asks without reading the answers must not grow a screen that
/// nobody drains.
const REPLY_LIMIT: usize = 64 * 1024;

/// A parser timeout that never waits: synchronized updates are applied as they come (see
/// the crate header).
#[derive(Default)]
struct NoSync;

impl Timeout for NoSync {
    fn set_timeout(&mut self, _: Duration) {}

    fn clear_timeout(&mut self) {}

    fn pending_timeout(&self) -> bool {
        false
    }
}

/// What the screen answers a program that asks the terminal who it is (DA1, `CSI c`, and DECID):
/// bateri's own answer (`PRIMARY_DEVICE_ATTRIBUTES` in bateri's `bt-core`), a VT220 with ANSI
/// colour. kablo is bateri's: a program that asked while no bateri was attached takes the
/// terminal for the one it runs in, not for a VT102 that has less than bateri has.
pub const PRIMARY_DEVICE_ATTRIBUTES: &str = "\x1b[?62;22c";

/// What the terminal said through its listener: the title and the answers it gives.
#[derive(Default)]
struct Heard {
    title: Option<String>,
    /// How many times the program set or reset the title.
    titles: u64,
    replies: Vec<u8>,
}

/// The terminal's listener; the screen reads it back.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Heard>>);

impl Recorder {
    fn lock(&self) -> MutexGuard<'_, Heard> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn title(&self) -> Option<String> {
        self.lock().title.clone()
    }

    fn titles(&self) -> u64 {
        self.lock().titles
    }

    fn take_replies(&self) -> Vec<u8> {
        std::mem::take(&mut self.lock().replies)
    }
}

impl EventListener for Recorder {
    fn send_event(&self, event: Event) {
        let mut heard = self.lock();
        match event {
            Event::Title(title) => {
                heard.title = Some(title);
                heard.titles = heard.titles.wrapping_add(1);
            }
            Event::ResetTitle => {
                heard.title = None;
                heard.titles = heard.titles.wrapping_add(1);
            }
            Event::PtyWrite(text) => {
                let room = REPLY_LIMIT.saturating_sub(heard.replies.len());
                let take = text.len().min(room);
                if let Some(head) = text.as_bytes().get(..take) {
                    heard.replies.extend_from_slice(head);
                }
            }
            _ => {}
        }
    }
}

/// The shell's marks as a stream tells them, read without a screen: for the part of the stream
/// that a screen which came after another stands past and did not read
/// ([`Screen::marks_before`]).
#[derive(Default)]
pub struct MarksRead {
    tail: Tail,
}

impl MarksRead {
    /// Reads the next bytes of the stream. Any split of the stream into calls reads the same.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.tail.feed(bytes);
    }
}

/// A screen kept from the bytes a program writes.
pub struct Screen {
    term: Term<Recorder>,
    parser: Processor<NoSync>,
    tail: Tail,
    heard: Recorder,
    history: usize,
    /// A forget that waits for the primary screen: a program holds the alternate one.
    forgetting: bool,
    /// Which terminal `term` is: one built anew counts its history from nothing.
    made: u64,
}

/// The next [`Screen::made`].
static TERMINALS: AtomicU64 = AtomicU64::new(0);

impl Screen {
    /// A blank screen of `columns` by `rows`, keeping `history` rows of scrollback. A
    /// size of zero is one.
    pub fn new(columns: u16, rows: u16, history: usize) -> Self {
        let heard = Recorder::default();
        Self {
            term: Self::term(&heard, usize::from(columns), usize::from(rows), history),
            parser: Processor::new(),
            tail: Tail::default(),
            heard,
            history,
            forgetting: false,
            made: TERMINALS.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// The terminal itself. The kitty keyboard protocol is on: the screen follows what
    /// the stream says whether or not anyone asked about support, and an image carries
    /// the stacks. It says it is bateri ([`PRIMARY_DEVICE_ATTRIBUTES`]).
    fn term(heard: &Recorder, columns: usize, rows: usize, history: usize) -> Term<Recorder> {
        let config = Config {
            scrolling_history: history,
            kitty_keyboard: true,
            primary_device_attributes: Some(PRIMARY_DEVICE_ATTRIBUTES.to_owned()),
            ..Config::default()
        };
        let size = Size {
            columns: columns.max(1),
            lines: rows.max(1),
        };
        Term::new(config, &size, heard.clone())
    }

    /// Applies the bytes a program wrote, in the order it wrote them. Any split of the
    /// stream into calls gives the same screen.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.tail.feed(bytes);
        self.parser.advance(&mut self.term, bytes);
        if self.forgetting {
            self.forget_history();
        }
    }

    /// The bodies (what follows `7577;`) of the program resume reports the stream has ended
    /// since they were last taken, oldest first. They are not verified: the screen reads the
    /// stream, and who holds the terminal's token judges them. The newest few are kept.
    pub fn take_reports(&mut self) -> VecDeque<Vec<u8>> {
        self.tail.take_reports()
    }

    /// What the stream says of the program that runs in the terminal: the records it keeps with
    /// `OSC 7501`, the bell, notifications and whether a command is running. It is the screen's
    /// own state: an image never carries it and rebuilding the screen from one keeps it.
    pub fn status(&self) -> &Status {
        self.tail.marks().status()
    }

    /// Says the screen does not know what the program reported before: it took the place of
    /// another without being told ([`Status::known`]). Reading a report makes it known again.
    pub fn status_unknown(&mut self) {
        self.tail.marks_mut().status_mut().forget();
    }

    /// Takes the status of the screen this one replaces, when it begins again from a later
    /// part of the stream and did not read what came between: the counters go on, and what the
    /// program reported is not known ([`Status::known`]) until it reports again.
    pub fn adopt_status(&mut self, status: Status) {
        self.tail.marks_mut().set_status(status);
        self.status_unknown();
    }

    /// The shell's marks for the screen that comes after this one when the relay is replaced, all
    /// but the line the person is typing, and after them the program's status
    /// ([`Screen::take_marks`]). The status is written as sequences the marks' reader passes over,
    /// so a relay that keeps only the marks reads this as it always did.
    pub fn marks_left(&self) -> Vec<u8> {
        let mut left = Vec::new();
        self.tail.marks().write_lasting(&mut left);
        self.tail.marks().write_status(&mut left);
        left
    }

    /// Gives a screen that came after another ([`Screen::after`]) the shell's marks of the
    /// stream it stands past, as `read` found them in what is still held of it. The screen read
    /// none of that part, and the line the person is typing is told nowhere else: it is not
    /// written down for the next relay. What the program reported in that part is not known
    /// from it ([`Screen::take_marks`] says what was).
    pub fn marks_before(&mut self, read: MarksRead) {
        *self.tail.marks_mut() = read.tail.into_marks();
        self.status_unknown();
    }

    /// The shell's marks from the screen this one comes after: `left` is its
    /// [`Screen::marks_left`], `since` the stream from where it stood to where this screen stands.
    /// They take the place of the ones this screen read or was given ([`Screen::marks_before`]),
    /// which came from a part of that same stream, except for the line the person is typing
    /// when that is the newest of them. The
    /// status is the one `left` wrote, and when `left` has none (the relay before kept none) the
    /// records are not known ([`Status::known`]).
    pub fn take_marks(&mut self, left: &[u8], since: &[u8]) {
        let typing = self.tail.marks().typing().map(<[u8]>::to_vec);
        self.tail.take_marks(left, since, typing.as_deref());
    }

    /// Forgets the scrollback: the rows that scrolled off the top of the screen. What is
    /// shown stays, and so does everything the screen keeps besides its rows; rows that
    /// scroll off later are kept as before.
    ///
    /// A program that holds the alternate screen (an editor, a pager) leaves the primary
    /// screen, and its scrollback, out of reach of the emulator until it gives the screen
    /// back; the forget waits for that and is done at the end of the first [`Screen::feed`]
    /// that finds the primary screen in use again, so rows that scrolled off in that same
    /// feed after the program left are forgotten too.
    pub fn forget_history(&mut self) {
        self.forgetting = self.term.mode().contains(TermMode::ALT_SCREEN);
        if !self.forgetting {
            self.term.clear_screen(ClearMode::Saved);
        }
    }

    /// Changes the size; rows reflow the way the terminal does it. A size of zero is one.
    pub fn resize(&mut self, columns: u16, rows: u16) {
        self.term.resize(Size {
            columns: usize::from(columns).max(1),
            lines: usize::from(rows).max(1),
        });
    }

    /// The size as `(columns, rows)`.
    pub fn size(&self) -> (u16, u16) {
        (
            u16::try_from(self.term.columns()).unwrap_or(u16::MAX),
            u16::try_from(self.term.screen_lines()).unwrap_or(u16::MAX),
        )
    }

    /// The title as the program last set it.
    pub fn title(&self) -> Option<String> {
        self.heard.title()
    }

    /// How many times the program set or reset the title: a number that moves when the title
    /// may have (without reading it).
    pub fn title_serial(&self) -> u64 {
        self.heard.titles()
    }

    /// The bytes the terminal answered with since the last call: what a program that
    /// asked a question is waiting to read.
    pub fn take_replies(&mut self) -> Vec<u8> {
        self.heard.take_replies()
    }

    /// The text of the screen that is shown, one string per row with trailing spaces
    /// taken off: `history` rows of scrollback above it (as many as there are, no more
    /// than the screen keeps; the alternate screen has none), then every row of the
    /// screen, blank rows at the bottom included. With `unwrap`, the rows the terminal
    /// wrapped are one string again, so a line of 300 characters comes back as one on an
    /// 80-column screen; a space at the end of a wrapped row is the text's own and stays.
    /// A wide character is written once and a zero-width one behind its base.
    ///
    /// Only reads: neither the screen nor [`Screen::image`] is any different afterwards.
    pub fn text(&self, history: usize, unwrap: bool) -> Vec<String> {
        text::lines(self.term.grid(), history, unwrap)
    }

    /// The modes of the terminal that decide which bytes a key is: cursor keys, keypad
    /// and the kitty keyboard flags the program set. They are only what the program's own
    /// bytes made them; see [`Key::encode`].
    pub fn modes(&self) -> Modes {
        Modes::of(*self.term.mode())
    }

    /// Reads the primary screen and its history as they are kept on disk into `keeper`: logical
    /// lines of VT bytes, in the order a terminal of any width is fed them. While the shell
    /// waits for input they stop before its prompt, and the alternate screen is never in them
    /// (the header of `keep`). Past `limit` bytes the oldest are left out. A look reads the
    /// rows that came since the one before and the screen's, and tells what became of the
    /// lines; every row is read at the first look and after a clear or a change of size.
    ///
    /// Only reads: neither the screen nor [`Screen::image`] is any different afterwards.
    pub fn keep(&self, keeper: &mut Keeper, limit: usize) -> Change {
        let marks = self.tail.marks();
        keeper.learn(marks.prompts());
        let grid = self
            .term
            .hidden_primary_grid()
            .unwrap_or_else(|| self.term.grid());
        let of = keep::Stamp {
            terminal: self.made,
            epoch: grid.history_epoch(),
            // A forget that waits for the primary screen has already forgotten the history.
            hidden: self.forgetting,
        };
        keep::look(
            grid,
            of,
            &keep::cut(marks.prompts()),
            self.history,
            limit,
            keeper,
        )
    }

    /// Every line [`Screen::keep`] leaves in `keeper`, with no limit.
    pub fn kept_lines(&self, keeper: &mut Keeper) -> Vec<Vec<u8>> {
        self.keep(keeper, usize::MAX);
        keeper.lines().map(<[u8]>::to_vec).collect()
    }

    /// The directories the shell said it is in (OSC 7), one URL for each host, newest first.
    pub fn directories(&self) -> Vec<Vec<u8>> {
        let marks = self.tail.marks().directories();
        marks.into_iter().map(<[u8]>::to_vec).collect()
    }

    /// The screen as VT bytes: a terminal of this size, fed the image and then the bytes
    /// [`Screen::feed`] gets next, shows what this screen will show. The image starts from
    /// a blank terminal (a client resets its own first) and ends with the open sequence
    /// the stream stopped in, if it did.
    ///
    /// The screen stays what it was and goes on: the writer has to take the terminal
    /// apart to read what it keeps private, so this one is built again from the image
    /// (which is also what it is checked against). Cost is that of parsing the screen and
    /// its history once.
    pub fn image(&mut self) -> Vec<u8> {
        let (columns, rows) = (self.term.columns(), self.term.screen_lines());
        let pending = self.heard.take_replies();
        let heard = self.heard.clone();
        // What the stream said of the program is not in the image (a client fed it would act
        // on a notification again) and the rebuild below re-reads the marks, which would count
        // each of them a second time: it is put back after.
        let status = self.tail.marks().status().clone();
        let (mut image, _) = image::encode(&mut self.term, &move || heard.title());
        // The modes `Term` drops are the stream's, not the terminal's: written here, from
        // what the stream said, and read back by the `feed` of the image below.
        self.tail.kept().write(&mut image);
        // The shell's marks last, in the order they came: what they say of a prompt is said
        // of the screen above.
        self.tail.marks().write(&mut image);
        image.extend_from_slice(self.tail.bytes());

        // Reports not taken yet are not the image's to carry and outlive it.
        let reports = self.tail.take_reports();

        // The terminal is spent: a new one learns everything from the image, the title
        // included.
        self.heard.lock().title = None;
        self.term = Self::term(&self.heard, columns, rows, self.history);
        self.made = TERMINALS.fetch_add(1, Ordering::Relaxed);
        self.parser = Processor::new();
        self.tail = Tail::default();
        self.feed(&image);
        self.tail.put_reports(reports);
        self.tail.marks_mut().set_status(status);
        // The image holds no question, but whatever the rebuild said is not the
        // program's to hear; what was waiting before is.
        self.heard.take_replies();
        self.heard.lock().replies = pending;
        image
    }

    /// The screen for the relay that takes over from the one that kept it: what
    /// [`Screen::image`] writes, without the shell's marks and without what the program
    /// reported. Those go their own way ([`Screen::marks_left`]), which leaves out the line
    /// the person is typing; what is left here is written down too, and that line is not to
    /// be. The open sequence the stream stopped in ends it, as it ends an image, so the stream
    /// goes on right after it.
    ///
    /// The screen is spent: the writer takes the terminal apart to read what it keeps
    /// private, and a relay that leaves has no use for it any more.
    pub fn leave(mut self) -> Left {
        let (columns, rows) = self.size();
        let heard = self.heard.clone();
        let (mut bytes, _) = image::encode(&mut self.term, &move || heard.title());
        self.tail.kept().write(&mut bytes);
        bytes.extend_from_slice(self.tail.bytes());
        Left {
            columns,
            rows,
            forgetting: self.forgetting,
            bytes,
        }
    }

    /// The screen that comes after the one that left `left`, keeping `history` rows of
    /// scrollback: fed the stream from where that one stood, it shows what that one would
    /// have. It has no marks and knows nothing of what the program reported
    /// ([`Screen::take_marks`] gives it both), and a forget that waited still waits.
    pub fn after(left: &Left, history: usize) -> Self {
        let mut screen = Self::new(left.columns, left.rows, history);
        screen.feed(&left.bytes);
        // What is left holds no question, and whatever reading it said is nobody's to hear.
        screen.heard.take_replies();
        screen.status_unknown();
        if left.forgetting {
            screen.forget_history();
        }
        screen
    }
}
