//! The text the `bateri` command and the bateri app say to each other on kablo's app channel.
//!
//! **A request** is lines: `bateri 2`, then the verb (`place`, `ls`, `events`, `close`, `notify`, `message`, `haptic`, `sound`, `hotkey`, `focus`, `zoom`, `minimize`, `swap`, `move`, `resize`), then one
//! `key value` line per argument — the key up to the first space, the value the rest of the
//! line, verbatim. A value has no line break (nor any control character) because the line is
//! the frame. Who asks is not in it; it is the terminal kablo names on the conversation's ticket.
//!
//! ```text
//! bateri 2
//! place
//! terminal p9
//! anchor p4
//! side below
//! ratio 30
//! keep-open yes
//! focus yes
//! ```
//!
//! The `terminal` is the one just started, and an agent's number (with `fresh DIRECTORY`, one
//! that is not started yet: the bateri app opens an ordinary pane of this computer under that name, its shell
//! started in the directory). The `anchor` is a terminal as
//! kablo names it: `p4` when the agent wrote one, and the caller's own name, whatever it is, when
//! it did not (a terminal the bateri app opened before the numbers existed is `b-` and 32 digits). The
//! `terminal` of a `close` is named the same way, because a `close` that names none closes the
//! caller's own.
//!
//! The verbs that move the keyboard or change the layout (`focus`, `zoom`, `minimize`, `swap`, `move`,
//! `resize`) name panes the same way and a tab, a group or a window by its id (`t3`, `g1`, `w1`);
//! a `focus` that names no id means the one the caller stands in. A pane of another machine is
//! named with the machine after an `@` (`p9@prod`, this computer `p9@local`: [`Anchor::address`]),
//! in `close`, `focus`, `zoom`, `minimize`, `swap`, `move` and `resize`. A `move` of a pane with `tab` joins
//! that tab; with `side tab` and no `beside` it makes the pane a tab of its own, in the place a
//! new tab's lines name. A `move` of a tab with no `id` is the caller's. Every `move` is answered
//! `ok placed`: where the tab stands now, which it may have made or carried to another window.
//!
//! A pane may float over its tab instead of standing in it. A `place` with `float yes` opens its pane so,
//! in the anchor's tab or the one `tab` names, and goes with no `side` and no `ratio`. A `move` of a
//! pane with `float yes` floats one that stands in the tab; with `dock yes` it takes a floating one back
//! to the flat area; with neither, `at` and `size` alone move or resize a floating pane. Each of these
//! stands alone, with no `beside`, `side`, `tab` or line of a new tab. `at X,Y` is the corner and
//! `size W,H` the size, in whole percents of the tab from 0 to 100 (`at 10,20`, `size 50,40`); what a
//! `float` leaves out is the bateri app's to choose, and a card that would not fit is held inside the tab.
//! A `place` with `float yes` and `minimized yes` opens its pane as a capsule: the card is never seen, and
//! the app attaches the terminal at the size the card would have. It goes with `float` and with no
//! `focus`, since the keyboard opens a capsule; `minimized no` is no line, as `focus no` is.
//!
//! A pane for a terminal that runs on another machine than the caller's is a `place` with the
//! `server` line (`server prod`: the name `ssh` takes), and the `ssh` verb asks how to reach that
//! server (`ssh`, then `server prod`); its reply is the one word `relay` ([`Reach`]), or `here`
//! when the machine named is the one that asked (`server @local` from this computer): nothing to
//! reach, the asker does it itself. What the asker would have run on the other machine it hands
//! to the app in a `relay` (`server prod` or `server @local`, then `words`: the words of the
//! `bateri` command, each as `x` and the hex of its bytes, so
//! that a line break in a `send` survives the line that frames it). The app runs the command
//! there and answers `ok relayed`: a `status` line, a `stderr` line that counts the lines of
//! stderr that follow, and the rest as stdout (text: a byte that is none is replaced). Only a server given `full` is
//! relayed for, and only `split`, `send`, `send-key`, `capture`, `wait` and `close`.
//!
//! **`config`** hands the app the words of a `bateri config` command (`words`, each as `x` and the
//! hex of its bytes, as a `relay`'s are): the settings are the app's, which reads and writes them,
//! and it answers `ok relayed` as a relayed command does — what to print and the status. Only a
//! terminal of the computer the app runs on asks; the app refuses a server.
//!
//! **`hotkey`** and an `action` (`toggle`, `show`, `hide`, `pin` or `unpin`: five words, one of
//! them on one line) asks the app to show, hide, toggle or pin its hotkey window. Nothing of a
//! pane or a terminal is in it, so it is asked from no terminal as well, and, like `config`, only a
//! terminal of the computer the app runs on asks: the app refuses a server. It is not relayed. The
//! five actions are the protocol's version 2: a sixth is a new verb, so that an app that does not
//! have it says "is no verb" and the command tells the person to update bateri.
//!
//! **`events`** (with an optional `format`, as `ls` has) asks for the stream of what happens to the
//! app's terminals and windows. The reply is `ok text` and then lines that the app goes on writing
//! while it has any to tell: the conversation is open until the app ends it (or the command is
//! interrupted), and the command prints each line when it is whole. The first line is the scene,
//! what an `ls` of the same `format` would say, and each after it is a change to it. An app that does
//! not know the verb says `error usage`, and the command tells the person to update bateri.
//!
//! **`browser`** and a word (`browser text`, `browser click`, ...) asks something of a browser that
//! a pane's page holds, which the app asks of the helper that draws it ([`crate::browser`]: the
//! words, the keys, and the answer that is a file, `ok filed`). It is not relayed: the browser is
//! on the computer the app runs on, and a program on a server asks the app of its own terminal.
//!
//! **A reply** starts with `bateri 2` too and then says `ok` (`ok placed` and the lines that
//! tell how and where, `ok text` and the rest of the message as the text to print, `ok start`:
//! this terminal is not the bateri app's to start, start it and ask again) or `error KIND TEXT`
//! on one line. The command turns the kind into an exit code; the bateri app builds the text of an `ls`,
//! the command prints it.
//!
//! **Reading is strict and never panics**: a wrong greeting, an unknown verb or key, a key twice,
//! a key without a value, a missing argument, a number that is not written plainly, a message
//! over [`MAX_BYTES`] — each is an `error usage` that says which, not a guess. A *version* this
//! build does not read is its own error ([`Kind::Version`]), so the sender can try an older one.
//!
//! **One version is read.** Nothing relied on the commands of version 1 when it was dropped
//! (version 2 replaced it), so keeping its reader would have been dead weight: a request of any other
//! version is a [`Kind::Version`] error that names the version this build reads, and a reply of
//! another one is not read. The version that is read has its frozen text in the tests (`V2_*`):
//! changing the format adds a version and its fixtures, it does not rewrite these. (Version 1 had
//! no names for a window, a group or a tab, and went with `bateri new`.)

use crate::browser::{self, Browser, Filed};
use crate::ids::{Id, Kind as IdKind};
use crate::package::{Answer, Package};
use crate::place::{Landed, Side};
use crate::shell::ShellKind;
use crate::terminal::{Anchor, LOCAL_SERVER, Terminal};
use crate::view::View;

/// The version this build writes, and the only one it reads.
pub const VERSION: u32 = 2;

/// The first line's word; the version follows it after one space.
pub const GREETING: &str = "bateri";

/// The most a request may be. A notification's words and a terminal's number come nowhere near.
pub const MAX_BYTES: usize = 8 * 1024;

/// The most a `relay` may be: the words of a `send` are carried as hex, and what a person pastes to
/// another terminal is more than a notification.
pub const RELAY_MAX_BYTES: usize = 128 * 1024;

/// The commands a window relays to another machine. The command on a server asks for these and
/// nothing else: the terminal it starts there (`split`), what it types and reads (`send`,
/// `send-key`, `capture`, `wait`), and the end of a terminal whose pane could not be made
/// (`close`).
pub const RELAYED: [&str; 6] = ["split", "send", "send-key", "capture", "wait", "close"];

/// The most words a `relay` carries.
const RELAY_WORDS: usize = 256;

/// The most lines of stderr a reply carries; what a command says on stderr is a line or two.
const STDERR_LINES: usize = 20;

/// Why a `place` is not `minimized` and `focus` both: the keyboard opens a capsule.
const MINIMIZED_FOCUS: &str = "`minimized` goes with no `focus`: the keyboard opens a capsule";

/// The most of one line of stderr a reply carries.
const STDERR_WIDTH: usize = 400;

/// Why a request was not done. The command maps these to exit codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The message is not one this version reads: a mistake in it (64).
    Usage,
    /// The message is of a version this build does not read; an older one may be tried.
    Version,
    /// The terminal is none the bateri app or the server knows.
    Unknown,
    /// The user was asked and said no, or the request is not the sender's to make (77).
    Refused,
    /// Anything else went wrong.
    Failed,
}

impl Kind {
    const ALL: [Kind; 5] = [
        Kind::Usage,
        Kind::Version,
        Kind::Unknown,
        Kind::Refused,
        Kind::Failed,
    ];

    /// The word a reply carries.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Usage => "usage",
            Kind::Version => "version",
            Kind::Unknown => "unknown",
            Kind::Refused => "refused",
            Kind::Failed => "failed",
        }
    }

    fn from_word(word: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.word() == word)
    }
}

/// What was wrong, in words a person reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: Kind,
    pub text: String,
}

impl Failure {
    pub fn new(kind: Kind, text: impl Into<String>) -> Failure {
        Failure {
            kind,
            text: text.into(),
        }
    }

    pub(crate) fn usage(text: impl Into<String>) -> Failure {
        Failure::new(Kind::Usage, text)
    }
}

/// How `ls` is printed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Text,
    Json,
}

impl Format {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Format::Text => "text",
            Format::Json => "json",
        }
    }
}

/// The most a corner or a size of a floating pane is: the whole of the tab, in percent.
pub const MOST_PERCENT: u8 = 100;

/// A pair of whole percents of the tab, `10,20`: no sign, no space, no leading zero.
fn percents(value: &str) -> Option<(u8, u8)> {
    let (first, second) = value.split_once(',')?;
    let one = |text: &str| {
        text.parse::<u8>()
            .ok()
            .filter(|percent| *percent <= MOST_PERCENT && percent.to_string() == text)
    };
    Some((one(first)?, one(second)?))
}

/// Where the top left corner of a floating pane is, in percent of its tab from the tab's top left:
/// `--at 10,20` is `x` 10, `y` 20. A card that would reach beyond the tab is held inside it by the
/// bateri app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub x: u8,
    pub y: u8,
}

impl Spot {
    /// `X,Y`, each from 0 to 100.
    pub fn parse(value: &str) -> Option<Spot> {
        percents(value).map(|(x, y)| Spot { x, y })
    }
}

impl std::fmt::Display for Spot {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{},{}", self.x, self.y)
    }
}

/// How big a floating pane is, in percent of its tab: `--size 50,40` is `width` 50, `height` 40.
/// The bateri app never goes under the least a pane can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    pub width: u8,
    pub height: u8,
}

impl Extent {
    /// `W,H`, each from 0 to 100.
    pub fn parse(value: &str) -> Option<Extent> {
        percents(value).map(|(width, height)| Extent { width, height })
    }
}

impl std::fmt::Display for Extent {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{},{}", self.width, self.height)
    }
}

/// What `hotkey` asks of the hotkey window. With none written, the command asks `Toggle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HotkeyAction {
    /// Show it when it is away, hide it when it is in front.
    #[default]
    Toggle,
    Show,
    Hide,
    /// Keep it in front until it is let go or bateri ends.
    Pin,
    Unpin,
}

impl HotkeyAction {
    /// Every action, in the order the command's help lists them.
    pub const ALL: [HotkeyAction; 5] = [
        HotkeyAction::Toggle,
        HotkeyAction::Show,
        HotkeyAction::Hide,
        HotkeyAction::Pin,
        HotkeyAction::Unpin,
    ];

    /// The word the action is written with, on the command line and in the request.
    pub fn word(self) -> &'static str {
        match self {
            HotkeyAction::Toggle => "toggle",
            HotkeyAction::Show => "show",
            HotkeyAction::Hide => "hide",
            HotkeyAction::Pin => "pin",
            HotkeyAction::Unpin => "unpin",
        }
    }

    /// The action a word names.
    pub fn parse(word: &str) -> Option<HotkeyAction> {
        Self::ALL.into_iter().find(|action| action.word() == word)
    }
}

/// What a floating pane is asked for: a corner and a size, each or neither. What is not asked is
/// the bateri app's to choose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub at: Option<Spot>,
    pub size: Option<Extent>,
}

impl Frame {
    /// Whether neither a corner nor a size is asked for.
    pub fn is_empty(&self) -> bool {
        self.at.is_none() && self.size.is_none()
    }

    /// What a request this writes must hold so that it reads back: no percent over 100.
    fn check(&self) -> Result<(), Failure> {
        let over = self.at.is_some_and(|at| at.x.max(at.y) > MOST_PERCENT)
            || self
                .size
                .is_some_and(|size| size.width.max(size.height) > MOST_PERCENT);
        if over {
            return Err(Failure::usage("a corner and a size are 0 to 100 percent"));
        }
        Ok(())
    }

    /// The `at` and `size` lines, in the order they are read.
    fn push(&self, out: &mut String) -> Result<(), Failure> {
        self.check()?;
        if let Some(at) = self.at {
            push(out, "at", &at.to_string())?;
        }
        if let Some(size) = self.size {
            push(out, "size", &size.to_string())?;
        }
        Ok(())
    }

    /// The `at` and `size` lines of `fields`.
    fn of(fields: &Fields<'_>) -> Result<Frame, Failure> {
        let at = fields
            .get("at")
            .map(|value| {
                Spot::parse(value).ok_or_else(|| {
                    Failure::usage(format!(
                        "`at` is X,Y, two whole percents of the tab from 0 to 100 (`10,20`), not `{value}`"
                    ))
                })
            })
            .transpose()?;
        let size = fields
            .get("size")
            .map(|value| {
                Extent::parse(value).ok_or_else(|| {
                    Failure::usage(format!(
                        "`size` is W,H, two whole percents of the tab from 0 to 100 (`50,40`), not `{value}`"
                    ))
                })
            })
            .transpose()?;
        Ok(Frame { at, size })
    }
}

/// A pane that floats: where and how big its card is, and whether it is born as a capsule, its card
/// never seen. A capsule goes with no `focus` (the keyboard opens it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Floating {
    pub frame: Frame,
    pub minimized: bool,
}

/// A pane for a terminal the server has started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The terminal to show.
    pub terminal: Terminal,
    /// The terminal whose pane it goes beside; none is the sender's own. Its name is kablo's, so
    /// the sender's own terminal can be named whatever it is called (the command writes it out, since a
    /// message that waits on the server is read when nobody names its sender).
    pub anchor: Option<Anchor>,
    /// The side, a tab of its own, or none for the palette's rule.
    pub side: Option<Side>,
    /// The share of the anchor the pane asks for, in percent, `1..=99`.
    pub ratio: Option<u8>,
    /// The pane stays when the program ends.
    pub keep_open: bool,
    /// The pane takes the keyboard.
    pub focus: bool,
    /// The pane floats over the tab it opens in (the anchor's, or the one `home.tab` names), where
    /// and as big as `frame` says, and is born as a capsule when `minimized`. It is no split: it goes
    /// with no `side` and no `ratio`.
    pub float: Option<Floating>,
    /// Where else than beside the anchor, and the label.
    pub home: Home,
    /// The terminal is not started: the bateri app opens an ordinary pane of this computer, its shell started
    /// in this directory, under the name `terminal` gives it (`bateri split` with no program on a
    /// machine that has no bootstrap — this computer). A directory and a name are all the message has
    /// to say of it; no program is carried.
    pub fresh: Option<String>,
    /// The shell a `fresh` pane is for, by its absolute path, one bateri has an integration for
    /// (`bateri split -- fish`). `None`: the user's own. A terminal is never asked to start
    /// anything else this way: what is not one of those is a program, which the command starts.
    pub shell: Option<String>,
    /// The terminal runs on this server, not on the machine that asks: the name `ssh` takes for it
    /// (`prod`). The bateri app makes the pane that shows it, which connects by its own path (`-S`).
    pub server: Option<String>,
}

impl Place {
    /// The share [`Place::ratio`] is, as a fraction of the anchor.
    pub fn share(&self) -> Option<f64> {
        self.ratio.map(|percent| f64::from(percent) / 100.0)
    }
}

/// What an agent asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Put the pane of a terminal in a tab.
    Place(Place),
    /// Say what is open: the windows and tabs, then the terminals.
    Ls(Format),
    /// Tell what happens to what is open, a line at a time and for as long as the conversation
    /// lasts: the first line is what [`Request::Ls`] says, and each after it is a change.
    Events(Format),
    /// Close a terminal: an agent's number, or — the one a request that names none means, the
    /// caller's own — the name kablo has for it, whatever that is (a terminal the bateri app opened
    /// before the numbers existed is `b-` and 32 digits).
    Close(Anchor),
    /// Tell the user something.
    Notify(String),
    /// Say what an agent last answered, for the app to show beside the terminal it runs in. The
    /// text is one line like `notify`'s; what the verb is told is the agent's own business, the
    /// app only keeps it for the terminal that sent it.
    Message(String),
    /// Play one of the ready vibrations on the trackpad of the person's computer (`haptic`), or one of
    /// the ready sounds on its speaker (`sound`), the kit's own by its name; with no name the app
    /// says which there are. The names are the app's: they are carried as they are written, and
    /// what comes of them (played, not played because no finger is on the glass, no such name)
    /// is the app's to say ([`Reply::Text`], or a [`Reply::Failed`] that names the ones there are).
    Haptic(Option<String>),
    /// See [`Request::Haptic`].
    Sound(Option<String>),
    /// Show, hide or toggle the person's hotkey window — the bateri window that slides in from the
    /// edge of the screen on a shortcut — or pin it in front or let it go. Nothing of a terminal
    /// is read or written: it is the person's screen, so like `config` it is for the app on this
    /// computer and no other machine is asked.
    Hotkey(HotkeyAction),
    /// Move the keyboard or the layout.
    Arrange(Arrange),
    /// How to reach the server a terminal is to be started on: the `ssh` arguments (`-S`); to a
    /// program on a server, that the window relays instead.
    Ssh(String),
    /// A command for another machine than the sender's, run there by the window (a `full` server).
    Relay(Relay),
    /// Something about the programs a machine has ([`crate::package`]).
    Package(Package),
    /// The words of a `bateri config` command, for the app that keeps the settings: it answers
    /// what to print and the status, as for a relayed command ([`Reply::Relayed`]).
    Config(Vec<String>),
    /// Read the view a pane shows, or drive it ([`crate::view`]): the app answers with a reading
    /// ([`Reply::Text`]), or for a `shot` with a picture ([`Reply::Picture`]).
    View(View),
    /// Something asked of a browser a pane holds ([`crate::browser`]): the app asks the helper that
    /// draws it. Never relayed.
    Browser(Browser),
}

/// A `bateri` command the window runs on another machine for a program on a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relay {
    /// The machine: the name `ssh` takes for a server, or [`LOCAL_SERVER`] for this computer.
    pub server: String,
    /// The words of the command, the first one of [`RELAYED`].
    pub words: Vec<String>,
}

/// What a relayed command did: how it ended and what it said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relayed {
    /// The command's exit status (255 for one that was killed by a signal).
    pub status: u8,
    /// What it said on stderr, a few short lines.
    pub stderr: Vec<String>,
    /// What it printed, byte for byte.
    pub stdout: String,
}

impl Relayed {
    /// The result of a command that ended with `status`, having said `stderr` and `stdout`:
    /// stderr cut to what a reply carries (a few lines, one line each, no control character).
    pub fn of(status: u8, stderr: &str, stdout: &str) -> Relayed {
        let lines = stderr
            .lines()
            .map(|line| {
                line.chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .take(STDERR_WIDTH)
                    .collect::<String>()
            })
            .filter(|line| !line.trim().is_empty())
            .take(STDERR_LINES)
            .collect();
        Relayed {
            status,
            stderr: lines,
            stdout: stdout.to_owned(),
        }
    }
}

/// What `focus` is about: a pane (as kablo names its terminal), or a tab, a group or a window by
/// its id. `None` is the one the caller stands in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    Pane(Option<Anchor>),
    Tab(Option<Id>),
    Group(Option<Id>),
    Window(Option<Id>),
}

impl Subject {
    /// The id line it writes, if it names one.
    fn id(&self) -> Option<String> {
        match self {
            Subject::Pane(pane) => pane.as_ref().map(ToString::to_string),
            Subject::Tab(id) | Subject::Group(id) | Subject::Window(id) => {
                id.map(|id| id.to_string())
            }
        }
    }

    fn word(&self) -> &'static str {
        match self {
            Subject::Pane(_) => "pane",
            Subject::Tab(_) => "tab",
            Subject::Group(_) => "group",
            Subject::Window(_) => "window",
        }
    }
}

/// Where a tab goes when it moves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabHome {
    /// Into this group (of whatever window it is in).
    Group(Id),
    /// Into this window, out of any group.
    Window(Id),
    /// Into a group made for it, in this window or, with none named, in its own.
    NewGroup { name: String, window: Option<Id> },
}

/// The longest a label is, in bytes (kablo's own limit for a terminal's).
pub const LABEL_MAX: usize = 64;

/// The window a new tab goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowHome {
    /// This one.
    Existing(Id),
    /// A window of its own, with the pane as its only tab.
    New,
}

/// Where the pane or tab goes when it is not simply beside the anchor, and what it is called.
/// Every part is optional; some do not go together ([`Home::check`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Home {
    /// `split --tab t3`: the pane goes into this tab.
    pub tab: Option<Id>,
    /// `tab --group g1`: the tab goes into this group.
    pub group: Option<Id>,
    /// `tab --new-group api`: the tab goes into a group of its own made for it.
    pub new_group: Option<String>,
    /// `tab --window w1`, `window`: the tab goes to this window, or to a new one.
    pub window: Option<WindowHome>,
    /// `tab --label web`, `move pane --new-tab web`: the label of the tab. (A `split`'s is the
    /// pane's and kablo's own; a window has none.)
    pub label: Option<String>,
}

impl Home {
    /// What does not go together: a pane into a tab and a tab into a group, a group and a new
    /// group, a group and another window (the group has its window). `side` is what the request
    /// asked for.
    pub fn check(&self, side: Option<Side>) -> Result<(), Failure> {
        let tab_asked = self.group.is_some() || self.new_group.is_some() || self.window.is_some();
        if self.tab.is_some() && (tab_asked || side == Some(Side::Tab)) {
            return Err(Failure::usage(
                "`tab` is the tab a pane goes into; it goes with no group, window or side `tab`",
            ));
        }
        if tab_asked && side != Some(Side::Tab) {
            return Err(Failure::usage(
                "`group`, `new-group` and `window` are for a tab: the side is `tab`",
            ));
        }
        if self.group.is_some() && (self.new_group.is_some() || self.window.is_some()) {
            return Err(Failure::usage(
                "`group` is a group that is in its window already: it goes with no new group and no window",
            ));
        }
        if matches!(self.window, Some(WindowHome::New))
            && (self.group.is_some() || self.new_group.is_some())
        {
            return Err(Failure::usage(
                "a new window has no group yet: `window new` goes with no group",
            ));
        }
        if let Some(label) = self.label.as_deref() {
            if side != Some(Side::Tab) {
                return Err(Failure::usage(
                    "`label` is the label of a tab; a pane's is kablo's own (`kablo new --label`)",
                ));
            }
            if matches!(self.window, Some(WindowHome::New)) {
                return Err(Failure::usage(
                    "a window has no label: `window new` goes with none",
                ));
            }
            check_label("label", label)?;
        }
        if let Some(name) = self.new_group.as_deref() {
            check_label("new-group", name)?;
        }
        Ok(())
    }
}

/// The path of a shell bateri has an integration for: nothing else is opened this way.
fn check_shell(path: &str) -> Result<(), Failure> {
    let shell = std::path::Path::new(path);
    if path.starts_with('/') && ShellKind::of(shell).is_some() {
        Ok(())
    } else {
        Err(Failure::usage(
            "`shell` is the absolute path of a zsh, a bash or a fish",
        ))
    }
}

/// A label a person reads: not empty, one line, short.
fn check_label(key: &str, label: &str) -> Result<(), Failure> {
    if label.trim().is_empty() || label.len() > LABEL_MAX {
        return Err(Failure::usage(format!("`{key}` is 1 to {LABEL_MAX} bytes")));
    }
    Ok(())
}

/// The most steps a `resize` may take at once.
pub const MAX_STEPS: u8 = 50;

/// What moves the keyboard or the layout of what is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arrange {
    /// Take the keyboard (and the screen) to this.
    Focus(Subject),
    /// Fill the tab with a pane, or give the tab back: the pane named, or the caller's own.
    Zoom(Option<Anchor>),
    /// A floating pane's card becomes a capsule, or opens again: the pane named, or the
    /// caller's own. A pane of the flat area has no card to minimize: that is the app's to
    /// refuse.
    Minimize(Option<Anchor>),
    /// Two panes of one tab trade places.
    Swap { pane: Anchor, other: Anchor },
    /// Close a tab, a group or a window, without a question: the panes in it end.
    Close(Subject),
    /// Give a tab or a group a label; `None` takes the label away. (A pane's label is kablo's.)
    Rename {
        subject: Subject,
        label: Option<String>,
    },
    /// A tab, the caller's with none named, goes into a group or a window; into a window it
    /// leaves its group.
    MoveTab { tab: Option<Id>, to: TabHome },
    /// A pane goes beside another, on its side, in its tab (which may be another window's).
    Move {
        pane: Anchor,
        beside: Anchor,
        side: Side,
    },
    /// A pane joins a tab, beside its focused pane, on this side (none: the right).
    PaneIntoTab {
        pane: Anchor,
        tab: Id,
        side: Option<Side>,
    },
    /// A pane becomes a tab of its own, where `home` says as a new tab's does ([`Home::check`];
    /// a window that is there, not a new one). A tab's only pane is the tab: the tab goes.
    PaneToNewTab { pane: Anchor, home: Home },
    /// The divider of a pane on `side` moves by `steps` cells.
    Resize {
        pane: Option<Anchor>,
        side: Side,
        steps: u8,
    },
    /// A flat pane floats over its own tab, where and as big as `frame` says.
    Float { pane: Anchor, frame: Frame },
    /// A floating pane goes back to the flat area of its tab, where the bateri app puts it.
    Dock(Anchor),
    /// A floating pane moves or changes its size: `frame` holds one of them at least.
    Reframe { pane: Anchor, frame: Frame },
}

/// How a pane landed, as the reply to a [`Place`] says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub landed: Landed,
    /// The terminal the pane stands beside.
    pub next_to: Option<Anchor>,
    pub squeezed: bool,
    pub hidden: bool,
    /// Where the pane stands, by the names a command takes: its tab, the tab's group and the
    /// window. `None` where there is none: the pane waits for a window, or the tab is in no group.
    pub tab: Option<Id>,
    pub group: Option<Id>,
    pub window: Option<Id>,
    /// The pane was asked to take the keyboard and did not: the cursor is in another pane of the
    /// window being typed in.
    pub keyboard_stayed: bool,
}

/// What the bateri app answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Done, and nothing to tell.
    Done,
    /// Not done, and not refused: this machine's terminal is not started yet and the bateri app cannot
    /// start it, so the one who asked starts it (`ok start`: the answer to a `place` with `fresh`
    /// from a machine that is a server) and then asks again, with the terminal made.
    Start,
    Placed(Placed),
    /// Done, and this is to be printed (an `ls`), byte for byte.
    Text(String),
    /// A relayed command ran: how it ended and what it said.
    Relayed(Relayed),
    /// The answer to a `package offer` or a `package fetch`.
    Package(Answer),
    /// A picture of a pane's view: the bytes of a PNG. A picture has bytes: one of none is written
    /// as it is and read as a mistake.
    Picture(Vec<u8>),
    /// The answer to a `browser` that is a file the app wrote on the asker's machine.
    Filed(Filed),
    Failed(Failure),
}

/// What the app says to an `ssh` request, as the text of an `ok text` reply: how the asker gets
/// a command run on the server it named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    /// The asker hands what it would have run there to the app in a `relay`, and the app runs it
    /// over the connection it keeps to that server.
    Relay,
    /// The server named is the machine that asks: nothing to reach, the asker does it itself.
    Here,
}

impl Reach {
    /// The text of the reply.
    pub fn text(&self) -> String {
        match self {
            Reach::Relay => "relay\n".to_owned(),
            Reach::Here => "here\n".to_owned(),
        }
    }

    /// What a reply's text says; a line that is none of these words is not read.
    pub fn parse(text: &str) -> Result<Reach, Failure> {
        match text.lines().next() {
            Some("relay") => Ok(Reach::Relay),
            Some("here") => Ok(Reach::Here),
            _ => Err(Failure::usage("an `ssh` reply is `relay` or `here`")),
        }
    }
}

// ─── Reading a request ───────────────────────────────────────────────────

impl Request {
    /// The request `text` says.
    pub fn parse(text: &str) -> Result<Request, Failure> {
        let long = |verb: &str| text.starts_with(&format!("{GREETING} {VERSION}\n{verb}\n"));
        let limit = if long("relay") || long("view") {
            RELAY_MAX_BYTES
        } else {
            MAX_BYTES
        };
        if text.len() > limit {
            return Err(Failure::usage(format!("the message is over {limit} bytes")));
        }
        let body = text.strip_suffix('\n').unwrap_or(text);
        let mut lines = body.split('\n');
        let version = version_of(lines.next().unwrap_or(""))?;
        let verb = lines
            .next()
            .ok_or_else(|| Failure::usage("the message names no verb"))?;
        if version != VERSION {
            return Err(not_read(version));
        }
        read_request(verb, lines)
    }

    /// The request as text, in the order the format lists the keys. A request that could not be
    /// read back (a text with a line break, a share outside `1..=99`) is the mistake it would be.
    pub fn encode(&self) -> Result<String, Failure> {
        let mut out = format!("{GREETING} {VERSION}\n");
        match self {
            Request::Place(place) => {
                out.push_str("place\n");
                push(&mut out, "terminal", &place.terminal.to_string())?;
                if let Some(anchor) = &place.anchor {
                    if anchor.machine().is_some() {
                        return Err(Failure::usage("`anchor` is a terminal of the sender"));
                    }
                    push(&mut out, "anchor", anchor.name())?;
                }
                if let Some(side) = place.side {
                    push(&mut out, "side", side.word())?;
                }
                if let Some(ratio) = place.ratio {
                    if !(1..=99).contains(&ratio) {
                        return Err(Failure::usage("a ratio is 1 to 99 percent"));
                    }
                    push(&mut out, "ratio", &ratio.to_string())?;
                }
                if place.keep_open {
                    push(&mut out, "keep-open", "yes")?;
                }
                if place.focus {
                    push(&mut out, "focus", "yes")?;
                }
                if let Some(floating) = &place.float {
                    if place.side.is_some() || place.ratio.is_some() {
                        return Err(Failure::usage(
                            "`float` is no split: it goes with no `side` and no `ratio`",
                        ));
                    }
                    push(&mut out, "float", "yes")?;
                    floating.frame.push(&mut out)?;
                    if floating.minimized {
                        if place.focus {
                            return Err(Failure::usage(MINIMIZED_FOCUS));
                        }
                        push(&mut out, "minimized", "yes")?;
                    }
                }
                if let Some(directory) = &place.fresh {
                    if !directory.starts_with('/') {
                        return Err(Failure::usage(
                            "`fresh` is the absolute path of a directory",
                        ));
                    }
                    push(&mut out, "fresh", directory)?;
                }
                if let Some(shell) = &place.shell {
                    if place.fresh.is_none() {
                        return Err(Failure::usage("`shell` goes with `fresh`"));
                    }
                    check_shell(shell)?;
                    push(&mut out, "shell", shell)?;
                }
                if let Some(server) = &place.server {
                    if place.fresh.is_some() {
                        return Err(Failure::usage(
                            "`server` and `fresh` do not go together: a terminal on a server is started",
                        ));
                    }
                    check_server("server", server)?;
                    push(&mut out, "server", server)?;
                }
                place.home.check(place.side)?;
                push_home(&mut out, &place.home)?;
            }
            Request::Ls(format) => {
                out.push_str("ls\n");
                if *format != Format::default() {
                    push(&mut out, "format", format.word())?;
                }
            }
            Request::Events(format) => {
                out.push_str("events\n");
                if *format != Format::default() {
                    push(&mut out, "format", format.word())?;
                }
            }
            Request::Close(terminal) => {
                out.push_str("close\n");
                push(&mut out, "terminal", &terminal.to_string())?;
            }
            Request::Ssh(server) => {
                out.push_str("ssh\n");
                check_server("server", server)?;
                push(&mut out, "server", server)?;
            }
            Request::Relay(relay) => {
                out.push_str("relay\n");
                check_server("server", &relay.server)?;
                check_relayed(&relay.words)?;
                push(&mut out, "server", &relay.server)?;
                let words: Vec<String> = relay.words.iter().map(|word| hex_word(word)).collect();
                push(&mut out, "words", &words.join(" "))?;
            }
            Request::Notify(text) => {
                out.push_str("notify\n");
                push(&mut out, "text", text)?;
            }
            Request::Message(text) => {
                out.push_str("message\n");
                push(&mut out, "text", text)?;
            }
            Request::Haptic(name) | Request::Sound(name) => {
                out.push_str(if matches!(self, Request::Haptic(_)) {
                    "haptic\n"
                } else {
                    "sound\n"
                });
                if let Some(name) = name {
                    push(&mut out, "name", name)?;
                }
            }
            Request::Arrange(arrange) => encode_arrange(&mut out, arrange)?,
            Request::Package(package) => package.encode_into(&mut out)?,
            Request::View(view) => view.encode_into(&mut out)?,
            Request::Hotkey(action) => {
                out.push_str("hotkey\n");
                push(&mut out, "action", action.word())?;
            }
            Request::Config(words) => {
                if words.is_empty() {
                    return Err(Failure::usage("`config` carries the words of the command"));
                }
                out.push_str("config\n");
                let words: Vec<String> = words.iter().map(|word| hex_word(word)).collect();
                push(&mut out, "words", &words.join(" "))?;
            }
            Request::Browser(browser) => browser.encode_into(&mut out)?,
        }
        let limit = if matches!(self, Request::Relay(_) | Request::View(_)) {
            RELAY_MAX_BYTES
        } else {
            MAX_BYTES
        };
        if out.len() > limit {
            return Err(Failure::usage(format!("the message is over {limit} bytes")));
        }
        Ok(out)
    }
}

/// The lines of a [`Home`], in the order they are read.
fn push_home(out: &mut String, home: &Home) -> Result<(), Failure> {
    if let Some(tab) = home.tab {
        push(out, "tab", &tab.to_string())?;
    }
    if let Some(group) = home.group {
        push(out, "group", &group.to_string())?;
    }
    if let Some(name) = &home.new_group {
        push(out, "new-group", name)?;
    }
    match &home.window {
        Some(WindowHome::Existing(id)) => push(out, "window", &id.to_string())?,
        Some(WindowHome::New) => push(out, "window", "new")?,
        None => {}
    }
    if let Some(label) = &home.label {
        push(out, "label", label)?;
    }
    Ok(())
}

fn encode_arrange(out: &mut String, arrange: &Arrange) -> Result<(), Failure> {
    match arrange {
        Arrange::Focus(subject) => {
            out.push_str("focus\n");
            push(out, "subject", subject.word())?;
            if let Some(id) = subject.id() {
                push(out, "id", &id)?;
            }
        }
        Arrange::Close(subject) => {
            if matches!(subject, Subject::Pane(_)) {
                return Err(Failure::usage("a pane is closed by its terminal"));
            }
            out.push_str("close\n");
            push(out, "subject", subject.word())?;
            if let Some(id) = subject.id() {
                push(out, "id", &id)?;
            }
        }
        Arrange::Rename { subject, label } => {
            out.push_str("rename\n");
            push(out, "subject", subject.word())?;
            let Some(id) = subject.id() else {
                return Err(Failure::usage("`rename` needs the `id` of what it renames"));
            };
            push(out, "id", &id)?;
            if let Some(label) = label {
                check_label("label", label)?;
                push(out, "label", label)?;
            }
        }
        Arrange::MoveTab { tab, to } => {
            out.push_str("move\n");
            push(out, "subject", "tab")?;
            if let Some(tab) = tab {
                push(out, "id", &tab.to_string())?;
            }
            match to {
                TabHome::Group(group) => push(out, "group", &group.to_string())?,
                TabHome::Window(window) => push(out, "window", &window.to_string())?,
                TabHome::NewGroup { name, window } => {
                    check_label("new-group", name)?;
                    push(out, "new-group", name)?;
                    if let Some(window) = window {
                        push(out, "window", &window.to_string())?;
                    }
                }
            }
        }
        Arrange::Zoom(pane) => {
            out.push_str("zoom\n");
            if let Some(pane) = pane {
                push(out, "terminal", &pane.to_string())?;
            }
        }
        Arrange::Minimize(pane) => {
            out.push_str("minimize\n");
            if let Some(pane) = pane {
                push(out, "terminal", &pane.to_string())?;
            }
        }
        Arrange::Swap { pane, other } => {
            out.push_str("swap\n");
            push(out, "terminal", &pane.to_string())?;
            push(out, "other", &other.to_string())?;
        }
        Arrange::Move { pane, beside, side } => {
            out.push_str("move\n");
            push(out, "terminal", &pane.to_string())?;
            push(out, "beside", &beside.to_string())?;
            push(out, "side", pane_side(*side)?.word())?;
        }
        Arrange::PaneIntoTab { pane, tab, side } => {
            out.push_str("move\n");
            push(out, "terminal", &pane.to_string())?;
            push(out, "tab", &tab.to_string())?;
            if let Some(side) = side {
                push(out, "side", pane_side(*side)?.word())?;
            }
        }
        Arrange::PaneToNewTab { pane, home } => {
            home.check(Some(Side::Tab))?;
            if matches!(home.window, Some(WindowHome::New)) {
                return Err(Failure::usage(
                    "a pane becomes a tab in a window that is there: `window` is an id",
                ));
            }
            out.push_str("move\n");
            push(out, "terminal", &pane.to_string())?;
            push(out, "side", Side::Tab.word())?;
            push_home(out, home)?;
        }
        Arrange::Resize { pane, side, steps } => {
            if !(1..=MAX_STEPS).contains(steps) {
                return Err(Failure::usage(format!(
                    "`steps` is 1 to {MAX_STEPS}, not {steps}"
                )));
            }
            out.push_str("resize\n");
            if let Some(pane) = pane {
                push(out, "terminal", &pane.to_string())?;
            }
            push(out, "side", pane_side(*side)?.word())?;
            push(out, "steps", &steps.to_string())?;
        }
        Arrange::Float { pane, frame } => {
            out.push_str("move\n");
            push(out, "terminal", &pane.to_string())?;
            push(out, "float", "yes")?;
            frame.push(out)?;
        }
        Arrange::Dock(pane) => {
            out.push_str("move\n");
            push(out, "terminal", &pane.to_string())?;
            push(out, "dock", "yes")?;
        }
        Arrange::Reframe { pane, frame } => {
            if frame.is_empty() {
                return Err(Failure::usage(
                    "a floating pane moves or resizes: `at` or `size`",
                ));
            }
            out.push_str("move\n");
            push(out, "terminal", &pane.to_string())?;
            frame.push(out)?;
        }
    }
    Ok(())
}

/// A side of a pane: `tab` is a place for a new pane, not a side of one that is there.
fn pane_side(side: Side) -> Result<Side, Failure> {
    if side == Side::Tab {
        return Err(Failure::usage("`side` is left, right, above or below"));
    }
    Ok(side)
}

/// `bateri N` → N.
fn version_of(line: &str) -> Result<u32, Failure> {
    let digits = line
        .strip_prefix(GREETING)
        .and_then(|rest| rest.strip_prefix(' '))
        .ok_or_else(|| Failure::usage(format!("the first line is `{GREETING} VERSION`")))?;
    let version: u32 = digits
        .parse()
        .ok()
        .filter(|version: &u32| version.to_string() == digits && *version >= 1)
        .ok_or_else(|| Failure::usage("the version is a plain number from 1"))?;
    Ok(version)
}

/// A value a line can carry.
fn check_value(key: &str, value: &str) -> Result<(), Failure> {
    if value.is_empty() {
        return Err(Failure::usage(format!("`{key}` has no value")));
    }
    if value.chars().any(char::is_control) {
        return Err(Failure::usage(format!(
            "the value of `{key}` has a line break or another control character"
        )));
    }
    Ok(())
}

pub(crate) fn push(out: &mut String, key: &str, value: &str) -> Result<(), Failure> {
    check_value(key, value)?;
    out.push_str(key);
    out.push(' ');
    out.push_str(value);
    out.push('\n');
    Ok(())
}

/// The `key value` lines of one request, each key at most once and only the ones the verb takes.
pub(crate) struct Fields<'a> {
    verb: &'a str,
    taken: Vec<(&'a str, &'a str)>,
}

impl<'a> Fields<'a> {
    pub(crate) fn read(
        verb: &'a str,
        lines: impl Iterator<Item = &'a str>,
        allowed: &[&str],
    ) -> Result<Fields<'a>, Failure> {
        Self::read_with(verb, lines, allowed, false)
    }

    /// As [`Fields::read`], but a line whose key is not one of `allowed` is passed over: the way
    /// a reply is read, so that a newer sender may say more than this reader knows. A request is
    /// read with [`Fields::read`], strictly.
    pub(crate) fn read_ignoring_unknown(
        verb: &'a str,
        lines: impl Iterator<Item = &'a str>,
        allowed: &[&str],
    ) -> Result<Fields<'a>, Failure> {
        Self::read_with(verb, lines, allowed, true)
    }

    fn read_with(
        verb: &'a str,
        lines: impl Iterator<Item = &'a str>,
        allowed: &[&str],
        ignore_unknown: bool,
    ) -> Result<Fields<'a>, Failure> {
        let mut taken: Vec<(&'a str, &'a str)> = Vec::new();
        for line in lines {
            let (key, value) = match line.split_once(' ') {
                Some(pair) => pair,
                // A line that is only a word the reader does not know is passed over like any
                // other it does not know; a known one with no value is a mistake.
                None if ignore_unknown && !line.is_empty() && !allowed.contains(&line) => continue,
                None if line.is_empty() => return Err(Failure::usage("a line is empty")),
                None => return Err(Failure::usage(format!("`{line}` has no value"))),
            };
            if !allowed.contains(&key) {
                if ignore_unknown {
                    continue;
                }
                return Err(Failure::usage(format!("`{verb}` takes no `{key}`")));
            }
            if taken.iter().any(|(seen, _)| *seen == key) {
                return Err(Failure::usage(format!("`{key}` is given twice")));
            }
            check_value(key, value)?;
            taken.push((key, value));
        }
        Ok(Fields { verb, taken })
    }

    pub(crate) fn get(&self, key: &str) -> Option<&'a str> {
        self.taken
            .iter()
            .find(|(seen, _)| *seen == key)
            .map(|(_, value)| *value)
    }

    pub(crate) fn need(&self, key: &str) -> Result<&'a str, Failure> {
        self.get(key)
            .ok_or_else(|| Failure::usage(format!("`{}` needs a `{key}`", self.verb)))
    }

    fn terminal(&self, key: &str) -> Result<Terminal, Failure> {
        terminal_of(key, self.need(key)?)
    }

    pub(crate) fn flag(&self, key: &str) -> Result<bool, Failure> {
        match self.get(key) {
            None | Some("no") => Ok(false),
            Some("yes") => Ok(true),
            Some(other) => Err(Failure::usage(format!(
                "`{key}` is yes or no, not `{other}`"
            ))),
        }
    }
}

fn terminal_of(key: &str, value: &str) -> Result<Terminal, Failure> {
    Terminal::parse(value).ok_or_else(|| {
        Failure::usage(format!(
            "`{key}` names a terminal as p and its number, not `{value}`"
        ))
    })
}

/// A terminal of the sender's machine, as kablo names it.
fn anchor_of(key: &str, value: &str) -> Result<Anchor, Failure> {
    Anchor::parse(value).ok_or_else(|| {
        Failure::usage(format!(
            "`{key}` names a terminal as kablo does (letters, digits, `.`, `_`, `-`; at most 64), not `{value}`"
        ))
    })
}

/// A terminal of the sender's machine or of another, `p9` or `p9@prod`.
fn address_of(key: &str, value: &str) -> Result<Anchor, Failure> {
    Anchor::address(value).ok_or_else(|| {
        Failure::usage(format!(
            "`{key}` names a terminal as kablo does, and a machine after an `@` for one of another (`p9@prod`), not `{value}`"
        ))
    })
}

/// The most a server's name may be: a host name's own limit.
const SERVER_MAX: usize = 253;

/// A server as `ssh` is given it: a host or an alias, `user@host` too — letters, digits and
/// `. _ - : @`, starting with a letter or a digit, so that it can never be read as an option; or
/// the word that stands for this computer ([`LOCAL_SERVER`]).
fn check_server(key: &str, name: &str) -> Result<(), Failure> {
    if name == LOCAL_SERVER {
        return Ok(());
    }
    let starts_well = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    if name.len() > SERVER_MAX
        || name.ends_with('@')
        || name.matches('@').count() > 1
        || !starts_well
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'@'))
    {
        return Err(Failure::usage(format!(
            "`{key}` is a host as `ssh` takes it (letters, digits, `. _ - : @`; it starts with a letter or a digit), not `{name}`"
        )));
    }
    Ok(())
}

/// What a relay carries: one of the commands a window relays, then its words, not too many.
fn check_relayed(words: &[String]) -> Result<(), Failure> {
    match words.first() {
        Some(verb) if RELAYED.contains(&verb.as_str()) => {}
        Some(verb) => {
            return Err(Failure::usage(format!(
                "`relay` carries {}, not `{verb}`",
                RELAYED.join(", ")
            )));
        }
        None => return Err(Failure::usage("`relay` carries a command")),
    }
    if words.len() > RELAY_WORDS {
        return Err(Failure::usage(format!(
            "`relay` carries at most {RELAY_WORDS} words"
        )));
    }
    if words.iter().any(|word| word.contains('\0')) {
        return Err(Failure::usage("a word of a `relay` has a NUL in it"));
    }
    Ok(())
}

/// A word as the `words` line and `bateri --hex` write it: `x` and the hex of its bytes.
pub fn hex_word(word: &str) -> String {
    let mut out = String::with_capacity(1 + word.len() * 2);
    out.push('x');
    for byte in word.bytes() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// The word a token of the `words` line, or of `bateri --hex`, stands for.
pub fn word_of_hex(token: &str) -> Result<String, Failure> {
    let digits = token
        .strip_prefix('x')
        .ok_or_else(|| Failure::usage("a word of `words` is `x` and the hex of its bytes"))?;
    if digits.len() % 2 != 0 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Failure::usage(
            "a word of `words` is `x` and an even number of hex digits",
        ));
    }
    let bytes: Vec<u8> = (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap_or(0))
        .collect();
    String::from_utf8(bytes).map_err(|_| Failure::usage("a word of `words` is not text"))
}

/// The error for a message of a version that is not this build's.
fn not_read(version: u32) -> Failure {
    Failure::new(
        Kind::Version,
        format!("version {version} is not read; this reads version {VERSION}"),
    )
}

fn read_request<'a>(
    verb: &'a str,
    lines: impl Iterator<Item = &'a str>,
) -> Result<Request, Failure> {
    match verb {
        "place" => {
            let fields = Fields::read(
                verb,
                lines,
                &[
                    "terminal",
                    "anchor",
                    "side",
                    "ratio",
                    "keep-open",
                    "focus",
                    "float",
                    "at",
                    "size",
                    "minimized",
                    "fresh",
                    "shell",
                    "server",
                    "tab",
                    "group",
                    "new-group",
                    "window",
                    "label",
                ],
            )?;
            let ratio = fields
                .get("ratio")
                .map(|value| {
                    value
                        .parse::<u8>()
                        .ok()
                        .filter(|percent| {
                            (1..=99).contains(percent) && percent.to_string() == value
                        })
                        .ok_or_else(|| Failure::usage("`ratio` is a percent from 1 to 99"))
                })
                .transpose()?;
            let side = fields
                .get("side")
                .map(|word| {
                    Side::from_word(word).ok_or_else(|| {
                        Failure::usage(format!(
                            "`side` is left, right, above, below or tab, not `{word}`"
                        ))
                    })
                })
                .transpose()?;
            let id = |key: &str, kind: IdKind| id_field(&fields, key, kind);
            let home = Home {
                tab: id("tab", IdKind::Tab)?,
                group: id("group", IdKind::Group)?,
                new_group: fields.get("new-group").map(str::to_owned),
                window: match fields.get("window") {
                    None => None,
                    Some("new") => Some(WindowHome::New),
                    Some(_) => id("window", IdKind::Window)?.map(WindowHome::Existing),
                },
                label: fields.get("label").map(str::to_owned),
            };
            home.check(side)?;
            if fields.get("fresh").is_some() && fields.get("server").is_some() {
                return Err(Failure::usage(
                    "`server` and `fresh` do not go together: a terminal on a server is started",
                ));
            }
            let focus = fields.flag("focus")?;
            let minimized = fields.flag("minimized")?;
            let float = if fields.flag("float")? {
                if side.is_some() || ratio.is_some() {
                    return Err(Failure::usage(
                        "`float` is no split: it goes with no `side` and no `ratio`",
                    ));
                }
                if minimized && focus {
                    return Err(Failure::usage(MINIMIZED_FOCUS));
                }
                Some(Floating {
                    frame: Frame::of(&fields)?,
                    minimized,
                })
            } else if fields.get("at").is_some() || fields.get("size").is_some() {
                return Err(Failure::usage("`at` and `size` go with `float`"));
            } else if minimized {
                return Err(Failure::usage("`minimized` goes with `float`"));
            } else {
                None
            };
            Ok(Request::Place(Place {
                terminal: fields.terminal("terminal")?,
                anchor: fields
                    .get("anchor")
                    .map(|value| anchor_of("anchor", value))
                    .transpose()?,
                side,
                ratio,
                keep_open: fields.flag("keep-open")?,
                focus,
                float,
                home,
                fresh: fields
                    .get("fresh")
                    .map(|directory| {
                        if directory.starts_with('/') {
                            Ok(directory.to_owned())
                        } else {
                            Err(Failure::usage(
                                "`fresh` is the absolute path of a directory",
                            ))
                        }
                    })
                    .transpose()?,
                shell: fields
                    .get("shell")
                    .map(|shell| {
                        if fields.get("fresh").is_none() {
                            return Err(Failure::usage("`shell` goes with `fresh`"));
                        }
                        check_shell(shell).map(|()| shell.to_owned())
                    })
                    .transpose()?,
                server: fields
                    .get("server")
                    .map(|name| check_server("server", name).map(|()| name.to_owned()))
                    .transpose()?,
            }))
        }
        "ssh" => {
            let fields = Fields::read(verb, lines, &["server"])?;
            let name = fields.need("server")?;
            check_server("server", name)?;
            Ok(Request::Ssh(name.to_owned()))
        }
        "relay" => {
            let fields = Fields::read(verb, lines, &["server", "words"])?;
            let name = fields.need("server")?;
            check_server("server", name)?;
            let words = fields
                .need("words")?
                .split(' ')
                .map(word_of_hex)
                .collect::<Result<Vec<String>, Failure>>()?;
            check_relayed(&words)?;
            Ok(Request::Relay(Relay {
                server: name.to_owned(),
                words,
            }))
        }
        "ls" | "events" => {
            let fields = Fields::read(verb, lines, &["format"])?;
            let format = match fields.get("format") {
                None | Some("text") => Format::Text,
                Some("json") => Format::Json,
                Some(other) => {
                    return Err(Failure::usage(format!(
                        "`format` is text or json, not `{other}`"
                    )));
                }
            };
            Ok(if verb == "ls" {
                Request::Ls(format)
            } else {
                Request::Events(format)
            })
        }
        "close" => {
            let fields = Fields::read(verb, lines, &["terminal", "subject", "id"])?;
            match (fields.get("terminal"), fields.get("subject")) {
                (Some(terminal), None) if fields.get("id").is_none() => {
                    Ok(Request::Close(address_of("terminal", terminal)?))
                }
                (None, Some(_)) => match subject_of(&fields)? {
                    Subject::Pane(_) => Err(Failure::usage(
                        "a pane is closed by its `terminal`, not by a `subject`",
                    )),
                    subject => Ok(Request::Arrange(Arrange::Close(subject))),
                },
                (None, None) => Err(Failure::usage("`close` needs a `terminal` or a `subject`")),
                _ => Err(Failure::usage(
                    "`close` takes a `terminal` or a `subject` and its `id`, not both",
                )),
            }
        }
        "notify" => {
            let fields = Fields::read(verb, lines, &["text"])?;
            Ok(Request::Notify(fields.need("text")?.to_owned()))
        }
        "message" => {
            let fields = Fields::read(verb, lines, &["text"])?;
            Ok(Request::Message(fields.need("text")?.to_owned()))
        }
        "haptic" | "sound" => {
            let fields = Fields::read(verb, lines, &["name"])?;
            let name = fields.get("name").map(str::to_owned);
            Ok(if verb == "haptic" {
                Request::Haptic(name)
            } else {
                Request::Sound(name)
            })
        }
        "focus" | "zoom" | "minimize" | "swap" | "move" | "resize" | "rename" => {
            read_arrange(verb, lines).map(Request::Arrange)
        }
        "package state" | "package offer" | "package fetch" | "package key-changed" => {
            crate::package::read(verb, lines).map(Request::Package)
        }
        "view" => crate::view::read(verb, lines).map(Request::View),
        "hotkey" => {
            let fields = Fields::read(verb, lines, &["action"])?;
            let word = fields.need("action")?;
            HotkeyAction::parse(word)
                .map(Request::Hotkey)
                .ok_or_else(|| {
                    Failure::usage(format!(
                        "`{word}` is no action of hotkey: toggle, show, hide, pin or unpin"
                    ))
                })
        }
        "config" => {
            let fields = Fields::read(verb, lines, &["words"])?;
            let words = fields
                .need("words")?
                .split(' ')
                .map(word_of_hex)
                .collect::<Result<Vec<String>, Failure>>()?;
            Ok(Request::Config(words))
        }
        "browser ls" | "browser text" | "browser snapshot" | "browser shot" | "browser click"
        | "browser type" | "browser open" | "browser back" | "browser reload" | "browser clear"
        | "browser console" => browser::read(verb, lines).map(Request::Browser),
        other => Err(Failure::usage(format!(
            "`{other}` is no verb: place, ls, close, notify, message, haptic, sound, hotkey, ssh, relay, focus, zoom, minimize, swap, move, resize, rename, package state, package offer, package fetch, package key-changed, config, view, browser ls, browser text, browser snapshot, browser shot, browser click, browser type, browser open, browser back, browser reload, browser clear or browser console"
        ))),
    }
}

/// The id a request's `key` line names, which must be of `kind`.
fn id_field(fields: &Fields<'_>, key: &str, kind: IdKind) -> Result<Option<Id>, Failure> {
    id_of(fields, key, kind)
}

/// The `subject` and `id` lines: what a verb is about.
fn subject_of(fields: &Fields<'_>) -> Result<Subject, Failure> {
    let given = fields.get("id");
    let id = |kind: IdKind| -> Result<Option<Id>, Failure> {
        given
            .map(|value| {
                Id::parse(value)
                    .filter(|id| id.kind() == kind)
                    .ok_or_else(|| {
                        Failure::usage(format!(
                            "`id` is a {} id like `{}1`, not `{value}`",
                            kind.word(),
                            kind.prefix()
                        ))
                    })
            })
            .transpose()
    };
    Ok(match fields.need("subject")? {
        "pane" => Subject::Pane(given.map(|value| address_of("id", value)).transpose()?),
        "tab" => Subject::Tab(id(IdKind::Tab)?),
        "group" => Subject::Group(id(IdKind::Group)?),
        "window" => Subject::Window(id(IdKind::Window)?),
        other => {
            return Err(Failure::usage(format!(
                "`subject` is pane, tab, group or window, not `{other}`"
            )));
        }
    })
}

fn read_arrange<'a>(
    verb: &'a str,
    lines: impl Iterator<Item = &'a str>,
) -> Result<Arrange, Failure> {
    let side = |fields: &Fields<'_>| -> Result<Side, Failure> {
        let word = fields.need("side")?;
        Side::from_word(word)
            .filter(|side| *side != Side::Tab)
            .ok_or_else(|| {
                Failure::usage(format!(
                    "`side` is left, right, above or below, not `{word}`"
                ))
            })
    };
    let pane = |fields: &Fields<'_>, key: &str| -> Result<Option<Anchor>, Failure> {
        fields
            .get(key)
            .map(|value| address_of(key, value))
            .transpose()
    };
    match verb {
        "focus" => {
            let fields = Fields::read(verb, lines, &["subject", "id"])?;
            Ok(Arrange::Focus(subject_of(&fields)?))
        }
        "rename" => {
            let fields = Fields::read(verb, lines, &["subject", "id", "label"])?;
            let subject = subject_of(&fields)?;
            let named = match &subject {
                Subject::Tab(id) | Subject::Group(id) => id.is_some(),
                Subject::Pane(_) => {
                    return Err(Failure::usage(
                        "a pane's label is kablo's own: `kablo label` on the server",
                    ));
                }
                Subject::Window(_) => {
                    return Err(Failure::usage("a window has no label to change"));
                }
            };
            if !named {
                return Err(Failure::usage("`rename` needs the `id` of what it renames"));
            }
            let label = fields.get("label").map(str::to_owned);
            if let Some(label) = &label {
                check_label("label", label)?;
            }
            Ok(Arrange::Rename { subject, label })
        }
        "zoom" => {
            let fields = Fields::read(verb, lines, &["terminal"])?;
            Ok(Arrange::Zoom(pane(&fields, "terminal")?))
        }
        "minimize" => {
            let fields = Fields::read(verb, lines, &["terminal"])?;
            Ok(Arrange::Minimize(pane(&fields, "terminal")?))
        }
        "swap" => {
            let fields = Fields::read(verb, lines, &["terminal", "other"])?;
            Ok(Arrange::Swap {
                pane: address_of("terminal", fields.need("terminal")?)?,
                other: address_of("other", fields.need("other")?)?,
            })
        }
        "move" => {
            let fields = Fields::read(
                verb,
                lines,
                &[
                    "terminal",
                    "beside",
                    "side",
                    "subject",
                    "id",
                    "tab",
                    "group",
                    "new-group",
                    "window",
                    "label",
                    "float",
                    "dock",
                    "at",
                    "size",
                ],
            )?;
            let float = fields.flag("float")?;
            let dock = fields.flag("dock")?;
            let framed = fields.get("at").is_some() || fields.get("size").is_some();
            let into_tab = id_field(&fields, "tab", IdKind::Tab)?;
            let group = id_field(&fields, "group", IdKind::Group)?;
            let window = id_field(&fields, "window", IdKind::Window)?;
            let new_group = fields.get("new-group");
            let label = fields.get("label");
            if fields.get("subject").is_some() {
                let Subject::Tab(tab) = subject_of(&fields)? else {
                    return Err(Failure::usage("`move` moves a pane or a tab"));
                };
                if float || dock || framed {
                    return Err(Failure::usage(
                        "`float`, `dock`, `at` and `size` are for a pane, not a tab",
                    ));
                }
                if label.is_some() || into_tab.is_some() {
                    return Err(Failure::usage(
                        "a tab goes to a `group`, a `window` or a `new-group`, and its label is a `rename`'s",
                    ));
                }
                let to = match (group, new_group, window) {
                    (Some(group), None, None) => TabHome::Group(group),
                    (None, None, Some(window)) => TabHome::Window(window),
                    (None, Some(name), window) => {
                        check_label("new-group", name)?;
                        TabHome::NewGroup {
                            name: name.to_owned(),
                            window,
                        }
                    }
                    _ => {
                        return Err(Failure::usage(
                            "a tab moves to one `group`, one `window` or one `new-group`",
                        ));
                    }
                };
                return Ok(Arrange::MoveTab { tab, to });
            }
            if float || dock || framed {
                if float && dock {
                    return Err(Failure::usage(
                        "a pane floats or docks, not both: `float` and `dock` do not go together",
                    ));
                }
                if dock && framed {
                    return Err(Failure::usage(
                        "`dock` puts a pane back in the flat area: it goes with no `at` and no `size`",
                    ));
                }
                if fields.get("beside").is_some()
                    || fields.get("side").is_some()
                    || into_tab.is_some()
                    || group.is_some()
                    || new_group.is_some()
                    || window.is_some()
                    || label.is_some()
                {
                    return Err(Failure::usage(
                        "`float`, `dock`, `at` and `size` go with the pane and nothing that says where it goes beside, into a tab or as a tab",
                    ));
                }
                let pane = address_of("terminal", fields.need("terminal")?)?;
                let frame = Frame::of(&fields)?;
                return Ok(if float {
                    Arrange::Float { pane, frame }
                } else if dock {
                    Arrange::Dock(pane)
                } else {
                    Arrange::Reframe { pane, frame }
                });
            }
            if let Some(tab) = into_tab {
                if fields.get("beside").is_some()
                    || group.is_some()
                    || new_group.is_some()
                    || window.is_some()
                    || label.is_some()
                {
                    return Err(Failure::usage(
                        "`tab` is the tab the pane goes into: it goes with a `side` and nothing else",
                    ));
                }
                return Ok(Arrange::PaneIntoTab {
                    pane: address_of("terminal", fields.need("terminal")?)?,
                    tab,
                    side: fields.get("side").map(|_| side(&fields)).transpose()?,
                });
            }
            if fields.get("beside").is_none() && fields.get("side") == Some(Side::Tab.word()) {
                let home = Home {
                    tab: None,
                    group,
                    new_group: new_group.map(str::to_owned),
                    window: window.map(WindowHome::Existing),
                    label: label.map(str::to_owned),
                };
                home.check(Some(Side::Tab))?;
                return Ok(Arrange::PaneToNewTab {
                    pane: address_of("terminal", fields.need("terminal")?)?,
                    home,
                });
            }
            if group.is_some() || new_group.is_some() || window.is_some() || label.is_some() {
                return Err(Failure::usage(
                    "`group`, `new-group`, `window` and `label` are for a pane that becomes a tab: the side is `tab`",
                ));
            }
            Ok(Arrange::Move {
                pane: address_of("terminal", fields.need("terminal")?)?,
                beside: address_of("beside", fields.need("beside")?)?,
                side: side(&fields)?,
            })
        }
        _ => {
            let fields = Fields::read(verb, lines, &["terminal", "side", "steps"])?;
            let steps = match fields.get("steps") {
                None => 1,
                Some(value) => value
                    .parse::<u8>()
                    .ok()
                    .filter(|steps| (1..=MAX_STEPS).contains(steps) && steps.to_string() == value)
                    .ok_or_else(|| {
                        Failure::usage(format!("`steps` is a number from 1 to {MAX_STEPS}"))
                    })?,
            };
            Ok(Arrange::Resize {
                pane: pane(&fields, "terminal")?,
                side: side(&fields)?,
                steps,
            })
        }
    }
}

// ─── The reply ───────────────────────────────────────────────────────────

fn yes_no(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
}

impl Reply {
    /// The reply as text.
    pub fn encode(&self) -> String {
        let mut out = format!("{GREETING} {VERSION}\n");
        match self {
            Reply::Done => out.push_str("ok\n"),
            Reply::Start => out.push_str("ok start\n"),
            Reply::Placed(placed) => {
                out.push_str("ok placed\n");
                out.push_str(&format!("landed {}\n", placed.landed.word()));
                if let Some(next_to) = &placed.next_to {
                    out.push_str(&format!("next-to {next_to}\n"));
                }
                out.push_str(&format!("squeezed {}\n", yes_no(placed.squeezed)));
                out.push_str(&format!("hidden {}\n", yes_no(placed.hidden)));
                for (key, id) in [
                    ("tab", placed.tab),
                    ("group", placed.group),
                    ("window", placed.window),
                ] {
                    if let Some(id) = id {
                        out.push_str(&format!("{key} {id}\n"));
                    }
                }
                if placed.keyboard_stayed {
                    out.push_str("keyboard stayed\n");
                }
            }
            Reply::Text(text) => {
                out.push_str("ok text\n");
                out.push_str(text);
            }
            Reply::Relayed(relayed) => {
                out.push_str("ok relayed\n");
                out.push_str(&format!("status {}\n", relayed.status));
                out.push_str(&format!("stderr {}\n", relayed.stderr.len()));
                for line in &relayed.stderr {
                    out.push_str(line);
                    out.push('\n');
                }
                out.push_str(&relayed.stdout);
            }
            Reply::Package(answer) => answer.encode_into(&mut out),
            Reply::Picture(bytes) => {
                out.push_str("ok picture\n");
                out.push_str(&hex_of(bytes));
                out.push('\n');
            }
            Reply::Filed(filed) => filed.encode_into(&mut out),
            Reply::Failed(failure) => {
                // One line, whatever the words held.
                let text: String = failure
                    .text
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                out.push_str(&format!("error {} {text}\n", failure.kind.word()));
            }
        }
        out
    }

    /// The reply `text` says.
    pub fn parse(text: &str) -> Result<Reply, Failure> {
        let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
        let version = version_of(first)?;
        if version != VERSION {
            return Err(not_read(version));
        }
        let (status, body) = rest.split_once('\n').unwrap_or((rest, ""));
        if let Some(failure) = status.strip_prefix("error ") {
            let (word, words) = failure.split_once(' ').unwrap_or((failure, ""));
            let kind = Kind::from_word(word)
                .ok_or_else(|| Failure::usage(format!("`{word}` is no kind of error")))?;
            return Ok(Reply::Failed(Failure::new(kind, words)));
        }
        match status {
            "ok" => Ok(Reply::Done),
            "ok start" if body.is_empty() => Ok(Reply::Start),
            "ok start" => Err(Failure::usage("an `ok start` reply has nothing after it")),
            "ok text" => Ok(Reply::Text(body.to_owned())),
            "ok relayed" => read_relayed(body),
            "ok picture" => read_picture(body),
            "ok filed" => Filed::read(body).map(Reply::Filed),
            "ok placed" => read_placed(body),
            "ok current" | "ok offered" | "ok brought" => {
                Answer::read(status, body).map(Reply::Package)
            }
            other => Err(Failure::usage(format!("`{other}` is no status"))),
        }
    }
}

/// The lower case hex of `bytes`.
fn hex_of(bytes: &[u8]) -> String {
    let digit = |nibble: u8| char::from_digit(u32::from(nibble), 16).unwrap_or('0');
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(digit(byte >> 4));
        out.push(digit(byte & 15));
    }
    out
}

/// The picture an `ok picture` reply carries: one line of hex, at least one byte.
fn read_picture(body: &str) -> Result<Reply, Failure> {
    let digits = body.strip_suffix('\n').unwrap_or(body);
    if digits.is_empty()
        || !digits.len().is_multiple_of(2)
        || !digits.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Failure::usage(
            "a picture reply is the hex of the bytes of a PNG: an even number of hex digits, on one line",
        ));
    }
    let bytes = digits
        .as_bytes()
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .unwrap_or(0)
        })
        .collect();
    Ok(Reply::Picture(bytes))
}

fn read_relayed(body: &str) -> Result<Reply, Failure> {
    let plain = |value: &str| {
        value
            .parse::<usize>()
            .ok()
            .filter(|n| n.to_string() == value)
    };
    let (first, rest) = body.split_once('\n').unwrap_or((body, ""));
    let status = first
        .strip_prefix("status ")
        .and_then(plain)
        .and_then(|n| u8::try_from(n).ok())
        .ok_or_else(|| Failure::usage("a relayed reply starts with `status` and a number"))?;
    let (second, mut rest) = rest.split_once('\n').unwrap_or((rest, ""));
    let count = second
        .strip_prefix("stderr ")
        .and_then(plain)
        .filter(|n| *n <= STDERR_LINES)
        .ok_or_else(|| Failure::usage("a relayed reply then counts the lines of `stderr`"))?;
    let mut stderr = Vec::new();
    for _ in 0..count {
        let (line, after) = rest.split_once('\n').ok_or_else(|| {
            Failure::usage("a relayed reply has fewer lines of stderr than it counts")
        })?;
        stderr.push(line.to_owned());
        rest = after;
    }
    Ok(Reply::Relayed(Relayed {
        status,
        stderr,
        stdout: rest.to_owned(),
    }))
}

fn read_placed(body: &str) -> Result<Reply, Failure> {
    let lines = body.strip_suffix('\n').unwrap_or(body).split('\n');
    let fields = Fields::read(
        "placed",
        lines,
        &[
            "landed", "next-to", "squeezed", "hidden", "tab", "group", "window", "keyboard",
        ],
    )?;
    let landed = fields.need("landed")?;
    Ok(Reply::Placed(Placed {
        landed: Landed::from_word(landed)
            .ok_or_else(|| Failure::usage(format!("`{landed}` is no way to land")))?,
        next_to: fields
            .get("next-to")
            .map(|value| anchor_of("next-to", value))
            .transpose()?,
        squeezed: fields.flag("squeezed")?,
        hidden: fields.flag("hidden")?,
        tab: id_of(&fields, "tab", IdKind::Tab)?,
        group: id_of(&fields, "group", IdKind::Group)?,
        window: id_of(&fields, "window", IdKind::Window)?,
        keyboard_stayed: match fields.get("keyboard") {
            None => false,
            Some("stayed") => true,
            Some(other) => {
                return Err(Failure::usage(format!(
                    "`keyboard` is stayed, not `{other}`"
                )));
            }
        },
    }))
}

/// The id a reply's `key` line names, which must be of `kind`: a `tab` line with a group's id is
/// a mistake, not a tab.
fn id_of(fields: &Fields<'_>, key: &str, kind: IdKind) -> Result<Option<Id>, Failure> {
    fields
        .get(key)
        .map(|value| {
            Id::parse(value)
                .filter(|id| id.kind() == kind)
                .ok_or_else(|| {
                    Failure::usage(format!(
                        "`{key}` is a {} id like `{}1`, not `{value}`",
                        kind.word(),
                        kind.prefix()
                    ))
                })
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Version 2, frozen: the text the command and the bateri app speak. These are never edited; a later
    // version gets its own constants.
    const V2_PLACE: &str =
        "bateri 2\nplace\nterminal p9\nanchor p4\nside below\nratio 30\nkeep-open yes\nfocus yes\n";
    const V2_PLACE_BARE: &str = "bateri 2\nplace\nterminal p9\n";
    const V2_LS: &str = "bateri 2\nls\n";
    const V2_LS_JSON: &str = "bateri 2\nls\nformat json\n";
    const V2_EVENTS: &str = "bateri 2\nevents\n";
    const V2_EVENTS_JSON: &str = "bateri 2\nevents\nformat json\n";
    const V2_CLOSE: &str = "bateri 2\nclose\nterminal p7\n";
    const V2_NOTIFY: &str = "bateri 2\nnotify\ntext The build is done: 3 tests failed\n";
    // An anchor that is no agent's number: the name of a terminal kablo has, whatever it is.
    const V2_PLACE_MADE: &str =
        "bateri 2\nplace\nterminal p9\nanchor b-0123456789abcdef0123456789abcdef\nside right\n";
    const V2_REPLY_PLACED_MADE: &str = "bateri 2\nok placed\nlanded as_asked\nnext-to b-0123456789abcdef0123456789abcdef\nsqueezed no\nhidden no\n";
    // The terminal `close` names may be one that is no agent's number, because a request that
    // names none closes the one it comes from.
    const V2_CLOSE_MADE: &str = "bateri 2\nclose\nterminal b-0123456789abcdef0123456789abcdef\n";
    const V2_REPLY_DONE: &str = "bateri 2\nok\n";
    const V2_REPLY_PLACED: &str =
        "bateri 2\nok placed\nlanded beside_group\nnext-to p4\nsqueezed no\nhidden yes\n";
    // Where the pane stands: its tab, the tab's group and the window.
    const V2_REPLY_PLACED_AT: &str = "bateri 2\nok placed\nlanded as_asked\nsqueezed no\nhidden no\ntab t3\ngroup g1\nwindow w1\n";
    const V2_REPLY_PLACED_LOOSE: &str =
        "bateri 2\nok placed\nlanded as_asked\nsqueezed no\nhidden no\ntab t3\nwindow w1\n";
    const V2_REPLY_TEXT: &str = "bateri 2\nok text\nwindow id:w1\n";
    const V2_REPLY_START: &str = "bateri 2\nok start\n";
    const V2_REPLY_ERROR: &str = "bateri 2\nerror refused the user said no\n";

    fn place() -> Place {
        Place {
            terminal: Terminal(9),
            anchor: Some(Anchor::of(Terminal(4))),
            side: Some(Side::Below),
            ratio: Some(30),
            keep_open: true,
            focus: true,
            float: None,
            fresh: None,
            shell: None,
            server: None,
            home: Home::default(),
        }
    }

    #[test]
    fn a_pane_with_no_terminal_yet_says_the_directory_it_starts_in() {
        const FRESH: &str = "bateri 2\nplace\nterminal p9\nanchor p4\nfresh /Users/ada/api\n";
        let wanted = Place {
            fresh: Some("/Users/ada/api".to_owned()),
            shell: None,
            server: None,
            ..bare_with_anchor()
        };
        assert_eq!(Request::parse(FRESH), Ok(Request::Place(wanted.clone())));
        assert_eq!(Request::Place(wanted).encode().as_deref(), Ok(FRESH));
        // Only a directory that can be told apart from a word: absolute.
        let relative = FRESH.replace("/Users/ada/api", "api");
        let failure = Request::parse(&relative).expect_err("a relative directory");
        assert_eq!(failure.kind, Kind::Usage);
        assert!(failure.text.contains("absolute"), "{}", failure.text);
        let wanted = Place {
            fresh: Some("api".to_owned()),
            shell: None,
            server: None,
            ..bare_with_anchor()
        };
        assert!(Request::Place(wanted).encode().is_err());
        // A message without the key is the message it was.
        assert_eq!(
            Request::parse(&FRESH.replace("fresh /Users/ada/api\n", "")),
            Ok(Request::Place(bare_with_anchor()))
        );
    }

    fn bare_with_anchor() -> Place {
        Place {
            anchor: Some(Anchor::of(Terminal(4))),
            ..bare()
        }
    }

    fn bare() -> Place {
        Place {
            terminal: Terminal(9),
            anchor: None,
            side: None,
            ratio: None,
            keep_open: false,
            focus: false,
            float: None,
            fresh: None,
            shell: None,
            server: None,
            home: Home::default(),
        }
    }

    fn usage(text: &str) -> Failure {
        Request::parse(text).expect_err(text)
    }

    // The verbs that move the keyboard or the layout, frozen the same way.
    const V2_FOCUS_TAB: &str = "bateri 2\nfocus\nsubject tab\nid t3\n";
    const V2_FOCUS_OWN: &str = "bateri 2\nfocus\nsubject group\n";
    const V2_FOCUS_PANE: &str = "bateri 2\nfocus\nsubject pane\nid p9\n";
    const V2_ZOOM: &str = "bateri 2\nzoom\nterminal p9\n";
    const V2_ZOOM_OWN: &str = "bateri 2\nzoom\n";
    // A verb added to version 2 after it was frozen: the keys are the same kind as `zoom`'s.
    const V2_MINIMIZE: &str = "bateri 2\nminimize\nterminal p9\n";
    const V2_MINIMIZE_OWN: &str = "bateri 2\nminimize\n";
    const V2_SWAP: &str = "bateri 2\nswap\nterminal p9\nother p3\n";
    const V2_MOVE: &str = "bateri 2\nmove\nterminal p9\nbeside p3\nside right\n";
    const V2_RESIZE: &str = "bateri 2\nresize\nterminal p9\nside left\nsteps 3\n";
    const V2_RESIZE_OWN: &str = "bateri 2\nresize\nside below\nsteps 1\n";
    // Another verb added to version 2 after it was frozen: one `text` line, as `notify`'s.
    const V2_MESSAGE: &str = "bateri 2\nmessage\ntext Done: 3 tests failed, the fix is in\n";
    // Two verbs added to version 2 after it was frozen: one optional `name` line.
    const V2_HAPTIC: &str = "bateri 2\nhaptic\n";
    const V2_HAPTIC_NAMED: &str = "bateri 2\nhaptic\nname heartbeat\n";
    const V2_SOUND: &str = "bateri 2\nsound\n";
    const V2_SOUND_NAMED: &str = "bateri 2\nsound\nname success\n";
    const V2_HOTKEY_PIN: &str = "bateri 2\nhotkey\naction pin\n";

    fn pane(number: u64) -> Anchor {
        Anchor::of(Terminal(number))
    }

    #[test]
    fn the_layout_verbs_are_read_and_written_byte_for_byte() {
        let cases = [
            (
                V2_FOCUS_TAB,
                Arrange::Focus(Subject::Tab(Id::new(IdKind::Tab, 3))),
            ),
            (V2_FOCUS_OWN, Arrange::Focus(Subject::Group(None))),
            (V2_FOCUS_PANE, Arrange::Focus(Subject::Pane(Some(pane(9))))),
            (V2_ZOOM, Arrange::Zoom(Some(pane(9)))),
            (V2_ZOOM_OWN, Arrange::Zoom(None)),
            (V2_MINIMIZE, Arrange::Minimize(Some(pane(9)))),
            (V2_MINIMIZE_OWN, Arrange::Minimize(None)),
            (
                V2_SWAP,
                Arrange::Swap {
                    pane: pane(9),
                    other: pane(3),
                },
            ),
            (
                V2_MOVE,
                Arrange::Move {
                    pane: pane(9),
                    beside: pane(3),
                    side: Side::Right,
                },
            ),
            (
                V2_RESIZE,
                Arrange::Resize {
                    pane: Some(pane(9)),
                    side: Side::Left,
                    steps: 3,
                },
            ),
            (
                V2_RESIZE_OWN,
                Arrange::Resize {
                    pane: None,
                    side: Side::Below,
                    steps: 1,
                },
            ),
        ];
        for (text, arrange) in cases {
            let request = Request::Arrange(arrange);
            assert_eq!(Request::parse(text).as_ref(), Ok(&request), "{text:?}");
            assert_eq!(request.encode().as_deref(), Ok(text), "{request:?}");
        }
        // A resize that names no steps takes one.
        assert_eq!(
            Request::parse("bateri 2\nresize\nside above\n"),
            Ok(Request::Arrange(Arrange::Resize {
                pane: None,
                side: Side::Above,
                steps: 1
            }))
        );
    }

    #[test]
    fn message_is_read_and_written_byte_for_byte() {
        let request = Request::Message("Done: 3 tests failed, the fix is in".to_owned());
        assert_eq!(Request::parse(V2_MESSAGE).as_ref(), Ok(&request));
        assert_eq!(request.encode().as_deref(), Ok(V2_MESSAGE));
        // It is its own verb: `notify` does not read it, and it names a `text` or it is refused.
        assert_ne!(
            Request::parse(V2_MESSAGE),
            Ok(Request::Notify(
                "Done: 3 tests failed, the fix is in".to_owned()
            ))
        );
        assert!(
            usage("bateri 2\nmessage\n").text.contains("needs a `text`"),
            "a message says what it carries"
        );
        assert!(
            usage("bateri 2\nmessage\ntext a\nlevel 3\n")
                .text
                .contains("takes no `level`")
        );
        // A message is not a thing another machine is asked to run: the app of the terminal gets it.
        assert!(!RELAYED.contains(&"message"));
    }

    #[test]
    fn haptic_and_sound_are_read_and_written_byte_for_byte() {
        for (text, request) in [
            (V2_HAPTIC, Request::Haptic(None)),
            (
                V2_HAPTIC_NAMED,
                Request::Haptic(Some("heartbeat".to_owned())),
            ),
            (V2_SOUND, Request::Sound(None)),
            (V2_SOUND_NAMED, Request::Sound(Some("success".to_owned()))),
        ] {
            assert_eq!(Request::parse(text).as_ref(), Ok(&request), "{text:?}");
            assert_eq!(request.encode().as_deref(), Ok(text), "{request:?}");
        }
        // Each is its own verb, and a name is one value on one line: nothing else is taken.
        assert_ne!(Request::parse(V2_HAPTIC), Request::parse(V2_SOUND));
        assert_ne!(
            Request::parse(V2_HAPTIC_NAMED),
            Request::parse("bateri 2\nsound\nname heartbeat\n")
        );
        assert!(
            usage("bateri 2\nhaptic\nname a\nname b\n")
                .text
                .contains("twice")
        );
        assert!(
            usage("bateri 2\nsound\nvolume 3\n")
                .text
                .contains("takes no `volume`")
        );
        assert!(Request::Haptic(Some("a\nb".to_owned())).encode().is_err());
        // They are for the app of the terminal that asks, not for another machine to run.
        assert!(!RELAYED.contains(&"haptic") && !RELAYED.contains(&"sound"));
        // The app that does not know them says so in the words that tell an old bateri.
        assert!(usage("bateri 2\nvibrate\n").text.contains("haptic, sound"));
    }

    /// `hotkey` has five actions, each written as its word and read back as itself; an action
    /// nobody has is usage (the command's 64), and so is none, or two.
    #[test]
    fn hotkey_is_read_and_written_byte_for_byte_and_takes_one_known_action() {
        for action in HotkeyAction::ALL {
            let text = format!("bateri 2\nhotkey\naction {}\n", action.word());
            assert_eq!(
                Request::parse(&text).as_ref(),
                Ok(&Request::Hotkey(action)),
                "{text:?}"
            );
            assert_eq!(
                Request::Hotkey(action).encode().as_deref(),
                Ok(text.as_str())
            );
            assert_eq!(HotkeyAction::parse(action.word()), Some(action));
        }
        assert_eq!(HotkeyAction::default(), HotkeyAction::Toggle);
        assert_eq!(
            Request::parse(V2_HOTKEY_PIN),
            Ok(Request::Hotkey(HotkeyAction::Pin))
        );
        let said = usage("bateri 2\nhotkey\naction fold\n");
        assert_eq!(said.kind, Kind::Usage);
        assert!(
            said.text.contains("`fold` is no action of hotkey"),
            "{}",
            said.text
        );
        assert_eq!(usage("bateri 2\nhotkey\n").kind, Kind::Usage);
        assert!(
            usage("bateri 2\nhotkey\naction show\naction hide\n")
                .text
                .contains("twice")
        );
        assert!(
            usage("bateri 2\nhotkey\naction show\nname x\n")
                .text
                .contains("takes no `name`")
        );
        // The hotkey window is this computer's screen: no other machine runs it.
        assert!(!RELAYED.contains(&"hotkey"));
        // An app that does not know it says so in the words that tell an old bateri.
        assert!(usage("bateri 2\nvibrate\n").text.contains("sound, hotkey"));
    }

    const V2_CLOSE_TAB: &str = "bateri 2\nclose\nsubject tab\nid t3\n";
    const V2_CLOSE_OWN_WINDOW: &str = "bateri 2\nclose\nsubject window\n";
    const V2_RENAME: &str = "bateri 2\nrename\nsubject tab\nid t3\nlabel web\n";
    const V2_RENAME_CLEAR: &str = "bateri 2\nrename\nsubject group\nid g1\n";
    const V2_MOVE_TAB_GROUP: &str = "bateri 2\nmove\nsubject tab\nid t3\ngroup g1\n";
    const V2_MOVE_TAB_WINDOW: &str = "bateri 2\nmove\nsubject tab\nid t3\nwindow w2\n";
    const V2_MOVE_TAB_NEW_GROUP: &str = "bateri 2\nmove\nsubject tab\nid t3\nnew-group api\n";
    const V2_MOVE_TAB_NEW_GROUP_THERE: &str =
        "bateri 2\nmove\nsubject tab\nid t3\nnew-group api\nwindow w2\n";
    const V2_MOVE_TAB_OWN: &str = "bateri 2\nmove\nsubject tab\ngroup g1\n";
    const V2_MOVE_PANE_INTO: &str = "bateri 2\nmove\nterminal p9\ntab t3\n";
    const V2_MOVE_PANE_INTO_SIDE: &str = "bateri 2\nmove\nterminal p9\ntab t3\nside left\n";
    const V2_MOVE_PANE_OUT: &str = "bateri 2\nmove\nterminal p9\nside tab\n";
    const V2_MOVE_PANE_TO_GROUP: &str = "bateri 2\nmove\nterminal p9@prod\nside tab\ngroup g1\n";
    const V2_MOVE_PANE_NEW_GROUP: &str =
        "bateri 2\nmove\nterminal p9\nside tab\nnew-group api\nwindow w2\nlabel web\n";
    const V2_PLACE_IN_TAB: &str = "bateri 2\nplace\nterminal p9\nanchor p4\ntab t3\n";
    const V2_PLACE_IN_GROUP: &str =
        "bateri 2\nplace\nterminal p9\nanchor p4\nside tab\ngroup g1\nlabel web\n";
    const V2_PLACE_NEW_GROUP: &str =
        "bateri 2\nplace\nterminal p9\nanchor p4\nside tab\nnew-group api\nwindow w2\n";
    const V2_PLACE_NEW_WINDOW: &str =
        "bateri 2\nplace\nterminal p9\nanchor p4\nside tab\nwindow new\n";

    #[test]
    fn a_shell_goes_with_a_fresh_pane_and_is_one_bateri_has_an_integration_for() {
        let text =
            "bateri 2\nplace\nterminal p9\nanchor p4\nfresh /Users/ada\nshell /opt/bin/fish\n";
        let Ok(Request::Place(place)) = Request::parse(text) else {
            panic!("{text}");
        };
        assert_eq!(place.shell.as_deref(), Some("/opt/bin/fish"));
        assert_eq!(Request::Place(place.clone()).encode().as_deref(), Ok(text));
        for bad in [
            "bateri 2\nplace\nterminal p9\nanchor p4\nshell /bin/zsh\n",
            "bateri 2\nplace\nterminal p9\nanchor p4\nfresh /tmp\nshell zsh\n",
            "bateri 2\nplace\nterminal p9\nanchor p4\nfresh /tmp\nshell /bin/sh\n",
            "bateri 2\nplace\nterminal p9\nanchor p4\nfresh /tmp\nshell /tmp/evil\n",
        ] {
            assert!(Request::parse(bad).is_err(), "{bad}");
        }
        let unfresh = Place {
            fresh: None,
            ..place
        };
        assert!(Request::Place(unfresh).encode().is_err());
    }

    #[test]
    fn a_move_takes_the_lines_of_where_it_goes_and_no_others() {
        for text in [
            // A pane beside another has no place of a tab; a pane that becomes a tab has no other.
            "bateri 2\nmove\nterminal p9\nbeside p3\nside right\ngroup g1\n",
            "bateri 2\nmove\nterminal p9\nbeside p3\nside right\nlabel web\n",
            "bateri 2\nmove\nterminal p9\nbeside p3\nside tab\n",
            "bateri 2\nmove\nterminal p9\nside tab\ntab t3\n",
            "bateri 2\nmove\nterminal p9\ntab t3\nbeside p3\nside left\n",
            "bateri 2\nmove\nterminal p9\ntab t3\ngroup g1\n",
            "bateri 2\nmove\nterminal p9\ntab t3\nlabel web\n",
            "bateri 2\nmove\nsubject tab\nid t3\ntab t4\ngroup g1\n",
            // What a new tab may not say, nor this.
            "bateri 2\nmove\nterminal p9\nside tab\ngroup g1\nwindow w1\n",
            "bateri 2\nmove\nterminal p9\nside tab\ngroup g1\nnew-group api\n",
            "bateri 2\nmove\nterminal p9\nside tab\nwindow new\n",
            "bateri 2\nmove\nterminal p9\nside tab\ngroup t3\n",
            "bateri 2\nmove\nterminal p9\nside tab\nnew-group  \n",
            // A tab: one place, and its label is a `rename`'s.
            "bateri 2\nmove\nsubject tab\nid t3\n",
            "bateri 2\nmove\nsubject tab\nid t3\nnew-group api\ngroup g1\n",
            "bateri 2\nmove\nsubject tab\nid t3\ngroup g1\nwindow w1\n",
            "bateri 2\nmove\nsubject tab\nid t3\ngroup g1\nlabel web\n",
        ] {
            assert!(Request::parse(text).is_err(), "{text}");
        }
        // The other way round: what cannot be read is not written.
        let pane = Anchor::of(Terminal(9));
        for home in [
            Home {
                window: Some(WindowHome::New),
                ..Home::default()
            },
            Home {
                tab: Id::new(IdKind::Tab, 3),
                ..Home::default()
            },
        ] {
            let moving = Request::Arrange(Arrange::PaneToNewTab {
                pane: pane.clone(),
                home,
            });
            assert!(moving.encode().is_err(), "{moving:?}");
        }
    }

    #[test]
    fn closing_renaming_and_opening_in_a_place_are_read_and_written_byte_for_byte() {
        let tab = |number| Id::new(IdKind::Tab, number);
        let place_with = |side: Option<Side>, home: Home| {
            Request::Place(Place {
                terminal: Terminal(9),
                anchor: Some(pane(4)),
                side,
                ratio: None,
                keep_open: false,
                focus: false,
                float: None,
                fresh: None,
                shell: None,
                server: None,
                home,
            })
        };
        let cases = [
            (
                V2_CLOSE_TAB,
                Request::Arrange(Arrange::Close(Subject::Tab(tab(3)))),
            ),
            (
                V2_CLOSE_OWN_WINDOW,
                Request::Arrange(Arrange::Close(Subject::Window(None))),
            ),
            (
                V2_RENAME,
                Request::Arrange(Arrange::Rename {
                    subject: Subject::Tab(tab(3)),
                    label: Some("web".to_owned()),
                }),
            ),
            (
                V2_RENAME_CLEAR,
                Request::Arrange(Arrange::Rename {
                    subject: Subject::Group(Id::new(IdKind::Group, 1)),
                    label: None,
                }),
            ),
            (
                V2_MOVE_TAB_GROUP,
                Request::Arrange(Arrange::MoveTab {
                    tab: tab(3),
                    to: TabHome::Group(Id::new(IdKind::Group, 1).expect("an id")),
                }),
            ),
            (
                V2_MOVE_TAB_WINDOW,
                Request::Arrange(Arrange::MoveTab {
                    tab: tab(3),
                    to: TabHome::Window(Id::new(IdKind::Window, 2).expect("an id")),
                }),
            ),
            (
                V2_MOVE_TAB_NEW_GROUP,
                Request::Arrange(Arrange::MoveTab {
                    tab: tab(3),
                    to: TabHome::NewGroup {
                        name: "api".to_owned(),
                        window: None,
                    },
                }),
            ),
            (
                V2_MOVE_TAB_NEW_GROUP_THERE,
                Request::Arrange(Arrange::MoveTab {
                    tab: tab(3),
                    to: TabHome::NewGroup {
                        name: "api".to_owned(),
                        window: Id::new(IdKind::Window, 2),
                    },
                }),
            ),
            (
                V2_MOVE_TAB_OWN,
                Request::Arrange(Arrange::MoveTab {
                    tab: None,
                    to: TabHome::Group(Id::new(IdKind::Group, 1).expect("an id")),
                }),
            ),
            (
                V2_MOVE_PANE_INTO,
                Request::Arrange(Arrange::PaneIntoTab {
                    pane: Anchor::of(Terminal(9)),
                    tab: tab(3).expect("an id"),
                    side: None,
                }),
            ),
            (
                V2_MOVE_PANE_INTO_SIDE,
                Request::Arrange(Arrange::PaneIntoTab {
                    pane: Anchor::of(Terminal(9)),
                    tab: tab(3).expect("an id"),
                    side: Some(Side::Left),
                }),
            ),
            (
                V2_MOVE_PANE_OUT,
                Request::Arrange(Arrange::PaneToNewTab {
                    pane: Anchor::of(Terminal(9)),
                    home: Home::default(),
                }),
            ),
            (
                V2_MOVE_PANE_TO_GROUP,
                Request::Arrange(Arrange::PaneToNewTab {
                    pane: Anchor::address("p9@prod").expect("an address"),
                    home: Home {
                        group: Id::new(IdKind::Group, 1),
                        ..Home::default()
                    },
                }),
            ),
            (
                V2_MOVE_PANE_NEW_GROUP,
                Request::Arrange(Arrange::PaneToNewTab {
                    pane: Anchor::of(Terminal(9)),
                    home: Home {
                        new_group: Some("api".to_owned()),
                        window: Id::new(IdKind::Window, 2).map(WindowHome::Existing),
                        label: Some("web".to_owned()),
                        ..Home::default()
                    },
                }),
            ),
            (
                V2_PLACE_IN_TAB,
                place_with(
                    None,
                    Home {
                        tab: tab(3),
                        ..Home::default()
                    },
                ),
            ),
            (
                V2_PLACE_IN_GROUP,
                place_with(
                    Some(Side::Tab),
                    Home {
                        group: Id::new(IdKind::Group, 1),
                        label: Some("web".to_owned()),
                        ..Home::default()
                    },
                ),
            ),
            (
                V2_PLACE_NEW_GROUP,
                place_with(
                    Some(Side::Tab),
                    Home {
                        new_group: Some("api".to_owned()),
                        window: Some(WindowHome::Existing(
                            Id::new(IdKind::Window, 2).expect("an id"),
                        )),
                        ..Home::default()
                    },
                ),
            ),
            (
                V2_PLACE_NEW_WINDOW,
                place_with(
                    Some(Side::Tab),
                    Home {
                        window: Some(WindowHome::New),
                        ..Home::default()
                    },
                ),
            ),
        ];
        for (text, request) in cases {
            assert_eq!(Request::parse(text).as_ref(), Ok(&request), "{text:?}");
            assert_eq!(request.encode().as_deref(), Ok(text), "{request:?}");
        }
    }

    #[test]
    fn what_does_not_go_together_in_a_place_or_a_tab_verb_is_refused_both_ways() {
        let base = "bateri 2\nplace\nterminal p9\nanchor p4\n";
        for (extra, word) in [
            ("tab t3\ngroup g1\nside tab\n", "goes with no group"),
            ("tab t3\nside tab\n", "goes with no group"),
            ("group g1\n", "the side is `tab`"),
            ("side left\nnew-group api\n", "the side is `tab`"),
            ("side tab\ngroup g1\nnew-group api\n", "no new group"),
            (
                "side tab\ngroup g1\nwindow w2\n",
                "no new group and no window",
            ),
            (
                "side tab\nnew-group api\nwindow new\n",
                "goes with no group",
            ),
            ("side tab\ngroup t3\n", "group id"),
            ("tab g1\n", "tab id"),
            ("side tab\nwindow x1\n", "window id"),
            ("side left\nlabel web\n", "label of a tab"),
            ("side tab\nlabel   \n", "1 to 64 bytes"),
        ] {
            let failure = usage(&format!("{base}{extra}"));
            assert_eq!(failure.kind, Kind::Usage, "{extra:?}");
            assert!(failure.text.contains(word), "{extra:?}: {}", failure.text);
        }
        let long = "x".repeat(65);
        assert!(
            usage(&format!("{base}side tab\nlabel {long}\n"))
                .text
                .contains("1 to 64")
        );
        for (text, word) in [
            (
                "bateri 2\nclose\nsubject pane\nid p9\n",
                "by its `terminal`",
            ),
            ("bateri 2\nclose\nterminal p9\nsubject tab\n", "not both"),
            ("bateri 2\nclose\nterminal p9\nid t3\n", "not both"),
            ("bateri 2\nclose\n", "needs a `terminal` or a `subject`"),
            (
                "bateri 2\nrename\nsubject tab\nlabel web\n",
                "needs the `id`",
            ),
            ("bateri 2\nrename\nsubject window\nid w1\n", "no label"),
            (
                "bateri 2\nrename\nsubject pane\nid p9\nlabel x\n",
                "kablo's own",
            ),
            (
                "bateri 2\nmove\nsubject tab\nid t3\n",
                "one `group`, one `window` or one `new-group`",
            ),
            (
                "bateri 2\nmove\nsubject tab\nid t3\ngroup g1\nwindow w1\n",
                "one `group`, one `window` or one `new-group`",
            ),
            (
                "bateri 2\nmove\nsubject group\nid g1\ngroup g2\n",
                "moves a pane or a tab",
            ),
        ] {
            let failure = usage(text);
            assert_eq!(failure.kind, Kind::Usage, "{text:?}");
            assert!(failure.text.contains(word), "{text:?}: {}", failure.text);
        }
        // What this writes is read back, or it is not written.
        let place = Place {
            terminal: Terminal(9),
            anchor: None,
            side: Some(Side::Left),
            ratio: None,
            keep_open: false,
            focus: false,
            float: None,
            fresh: None,
            shell: None,
            server: None,
            home: Home {
                new_group: Some("api".to_owned()),
                ..Home::default()
            },
        };
        assert!(Request::Place(place).encode().is_err());
        assert!(
            Request::Arrange(Arrange::Close(Subject::Pane(Some(pane(9)))))
                .encode()
                .is_err()
        );
    }

    #[test]
    fn a_layout_request_that_is_wrong_says_which_part() {
        // An id of another kind than the subject, not a plain number, a missing part.
        for (text, word) in [
            ("bateri 2\nfocus\nsubject group\nid t3\n", "group id"),
            ("bateri 2\nfocus\nsubject tab\nid t03\n", "tab id"),
            ("bateri 2\nfocus\nsubject tab\nid 3\n", "tab id"),
            (
                "bateri 2\nfocus\nsubject frame\n",
                "pane, tab, group or window",
            ),
            ("bateri 2\nfocus\n", "needs a `subject`"),
            ("bateri 2\nswap\nterminal p9\n", "needs a `other`"),
            ("bateri 2\nmove\nterminal p9\nbeside p3\n", "needs a `side`"),
            (
                "bateri 2\nmove\nterminal p9\nbeside p3\nside tab\n",
                "left, right, above or below",
            ),
            ("bateri 2\nresize\nside left\nsteps 0\n", "from 1 to 50"),
            ("bateri 2\nresize\nside left\nsteps 51\n", "from 1 to 50"),
            ("bateri 2\nresize\nside left\nsteps 03\n", "from 1 to 50"),
            ("bateri 2\nzoom\nside left\n", "takes no `side`"),
            ("bateri 2\nminimize\nside left\n", "takes no `side`"),
        ] {
            let failure = usage(text);
            assert_eq!(failure.kind, Kind::Usage, "{text:?}");
            assert!(failure.text.contains(word), "{text:?}: {}", failure.text);
        }
        // A request this writes that it could not read back is the mistake it would be.
        assert!(
            Request::Arrange(Arrange::Resize {
                pane: None,
                side: Side::Tab,
                steps: 1
            })
            .encode()
            .is_err()
        );
        assert!(
            Request::Arrange(Arrange::Resize {
                pane: None,
                side: Side::Left,
                steps: 0
            })
            .encode()
            .is_err()
        );
    }

    #[test]
    fn version_two_is_read_byte_for_byte() {
        let cases = [
            (V2_PLACE, Request::Place(place())),
            (V2_PLACE_BARE, Request::Place(bare())),
            (V2_LS, Request::Ls(Format::Text)),
            (V2_LS_JSON, Request::Ls(Format::Json)),
            (V2_EVENTS, Request::Events(Format::Text)),
            (V2_EVENTS_JSON, Request::Events(Format::Json)),
            (V2_CLOSE, Request::Close(Anchor::of(Terminal(7)))),
            (
                V2_CLOSE_MADE,
                Request::Close(
                    Anchor::parse("b-0123456789abcdef0123456789abcdef").expect("a name"),
                ),
            ),
            (
                V2_NOTIFY,
                Request::Notify("The build is done: 3 tests failed".to_owned()),
            ),
        ];
        for (text, request) in cases {
            assert_eq!(Request::parse(text).as_ref(), Ok(&request), "{text:?}");
            // And what this writes is what version 2 wrote.
            assert_eq!(request.encode().as_deref(), Ok(text), "{request:?}");
        }
    }

    #[test]
    fn an_anchor_may_be_any_name_kablo_has_and_is_written_as_it_was_read() {
        let made = Anchor::parse("b-0123456789abcdef0123456789abcdef").expect("a name");
        let wanted = Place {
            side: Some(Side::Right),
            anchor: Some(made.clone()),
            ..bare()
        };
        assert_eq!(
            Request::parse(V2_PLACE_MADE),
            Ok(Request::Place(wanted.clone()))
        );
        assert_eq!(
            Request::Place(wanted).encode().as_deref(),
            Ok(V2_PLACE_MADE)
        );
        // A name a person gave a terminal with kablo is as good, and so is an agent's number.
        for name in ["mine", "build.2", "p04", "p4"] {
            let text = format!("bateri 2\nplace\nterminal p9\nanchor {name}\n");
            assert_eq!(
                Request::parse(&text),
                Ok(Request::Place(Place {
                    anchor: Anchor::parse(name),
                    ..bare()
                })),
                "{name}"
            );
        }
        // The reply says the same name back; the terminal being placed stays a plain number.
        let placed = Reply::Placed(Placed {
            landed: Landed::AsAsked,
            next_to: Some(made),
            squeezed: false,
            hidden: false,
            tab: None,
            group: None,
            window: None,
            keyboard_stayed: false,
        });
        assert_eq!(Reply::parse(V2_REPLY_PLACED_MADE).as_ref(), Ok(&placed));
        assert_eq!(placed.encode(), V2_REPLY_PLACED_MADE);
        assert_eq!(
            usage("bateri 2\nplace\nterminal b-0123456789abcdef0123456789abcdef\n").kind,
            Kind::Usage
        );
        // `close` names the terminal the same way, since it may close the one it comes from.
        assert_eq!(
            Request::parse(V2_CLOSE_MADE),
            Ok(Request::Close(
                Anchor::parse("b-0123456789abcdef0123456789abcdef").expect("a name")
            ))
        );
        assert_eq!(
            Request::parse("bateri 2\nclose\nterminal mine\n"),
            Ok(Request::Close(Anchor::parse("mine").expect("a name")))
        );
        assert_eq!(usage("bateri 2\nclose\nterminal a b\n").kind, Kind::Usage);
        assert_eq!(usage("bateri 2\nclose\nterminal ../x\n").kind, Kind::Usage);
    }

    #[test]
    fn events_is_its_own_verb_and_takes_a_format_and_nothing_else() {
        assert_ne!(
            Request::parse(V2_EVENTS),
            Ok(Request::Ls(Format::Text)),
            "not an `ls`"
        );
        assert!(
            usage("bateri 2\nevents\nformat xml\n")
                .text
                .contains("text or json")
        );
        assert_eq!(usage("bateri 2\nevents\nlevel 3\n").kind, Kind::Usage);
        assert_eq!(
            usage("bateri 2\nevents\nformat json\nformat text\n").kind,
            Kind::Usage
        );
    }

    #[test]
    fn a_request_comes_back_the_way_it_went() {
        let requests = [
            Request::Place(place()),
            Request::Place(bare()),
            Request::Place(Place {
                side: Some(Side::Tab),
                ..bare()
            }),
            Request::Ls(Format::Json),
            Request::Events(Format::Text),
            Request::Events(Format::Json),
            Request::Close(Anchor::of(Terminal(120))),
            Request::Close(Anchor::parse("b-0123456789abcdef0123456789abcdef").expect("a name")),
            Request::Notify("two  spaces, and a trailing one ".to_owned()),
            Request::Message("two  spaces, and a trailing one ".to_owned()),
            Request::Haptic(None),
            Request::Haptic(Some("two  spaces ".to_owned())),
            Request::Sound(Some("tap".to_owned())),
            Request::Hotkey(HotkeyAction::Toggle),
            Request::Hotkey(HotkeyAction::Unpin),
        ];
        for request in requests {
            let text = request.encode().expect("a request that can be written");
            assert_eq!(Request::parse(&text), Ok(request), "{text:?}");
        }
    }

    #[test]
    fn a_reader_takes_the_last_newline_or_leaves_it() {
        for text in [V2_PLACE, V2_PLACE.trim_end_matches('\n')] {
            assert_eq!(Request::parse(text), Ok(Request::Place(place())));
        }
        // The flags may be said `no`, and the keys come in any order.
        let text = "bateri 2\nplace\nfocus no\nside left\nterminal p2\nkeep-open no\n";
        assert_eq!(
            Request::parse(text),
            Ok(Request::Place(Place {
                terminal: Terminal(2),
                side: Some(Side::Left),
                ..bare()
            }))
        );
    }

    #[test]
    fn a_value_with_a_line_break_is_refused_both_ways() {
        let wrote = Request::Notify("two\nlines".to_owned()).encode();
        assert_eq!(wrote.expect_err("no line break").kind, Kind::Usage);
        let wrote = Request::Message("two\nlines".to_owned()).encode();
        assert_eq!(wrote.expect_err("no line break").kind, Kind::Usage);
        assert_eq!(
            usage("bateri 2\nmessage\ntext a\u{1b}[31mb\n").kind,
            Kind::Usage
        );
        // Written by hand, the second line is a key of its own.
        let failure = usage("bateri 2\nnotify\ntext two\nlines\n");
        assert_eq!(failure.kind, Kind::Usage);
        assert!(failure.text.contains("`lines`"), "{failure:?}");
        // Another control character is no better than the line break.
        for text in [
            "bateri 2\nnotify\ntext a\rb\n",
            "bateri 2\nnotify\ntext a\tb\n",
            "bateri 2\nnotify\ntext a\u{1b}[31mb\n",
            "bateri 2\nnotify\ntext a\0b\n",
        ] {
            assert_eq!(usage(text).kind, Kind::Usage, "{text:?}");
        }
        assert_eq!(
            Request::Notify(String::new())
                .encode()
                .expect_err("empty")
                .kind,
            Kind::Usage
        );
    }

    #[test]
    fn what_the_format_does_not_say_is_an_error_that_says_which() {
        let cases = [
            ("", "first line"),
            ("hello 1\nls\n", "first line"),
            ("bateri\nls\n", "first line"),
            ("bateri  1\nls\n", "plain number"),
            ("bateri 01\nls\n", "plain number"),
            ("bateri 0\nls\n", "plain number"),
            ("bateri x\nls\n", "plain number"),
            ("bateri 2\n", "no verb"),
            ("bateri 2\nlist\n", "no verb"),
            ("bateri 2\nPLACE\nterminal p1\n", "no verb"),
            ("bateri 2\nplace\n", "needs a `terminal`"),
            ("bateri 2\nclose\n", "needs a `terminal`"),
            ("bateri 2\nnotify\n", "needs a `text`"),
            ("bateri 2\nplace\nterminal p1\nterminal p2\n", "twice"),
            (
                "bateri 2\nplace\nterminal p1\ncolour work\n",
                "takes no `colour`",
            ),
            (
                "bateri 2\nclose\nterminal p1\nside left\n",
                "takes no `side`",
            ),
            ("bateri 2\nplace\nterminal\n", "no value"),
            ("bateri 2\nplace\nterminal \n", "no value"),
            ("bateri 2\nplace\nterminal p1\n\n", "empty"),
            ("bateri 2\nplace\n\nterminal p1\n", "empty"),
            ("bateri 2\nplace\nterminal b-0a1b\n", "names a terminal"),
            ("bateri 2\nplace\nterminal p09\n", "names a terminal"),
            (
                "bateri 2\nplace\nterminal p1\nanchor a/b\n",
                "names a terminal as kablo does",
            ),
            (
                "bateri 2\nplace\nterminal p1\nanchor ../p4\n",
                "names a terminal as kablo does",
            ),
            (
                "bateri 2\nplace\nterminal p1\nanchor not a name\n",
                "names a terminal as kablo does",
            ),
            ("bateri 2\nplace\nterminal p1\nanchor\n", "no value"),
            ("bateri 2\nplace\nterminal p1\nside top\n", "left, right"),
            ("bateri 2\nplace\nterminal p1\nside Left\n", "left, right"),
            ("bateri 2\nplace\nterminal p1\nratio 0\n", "1 to 99"),
            ("bateri 2\nplace\nterminal p1\nratio 100\n", "1 to 99"),
            ("bateri 2\nplace\nterminal p1\nratio 030\n", "1 to 99"),
            ("bateri 2\nplace\nterminal p1\nratio 30%\n", "1 to 99"),
            ("bateri 2\nplace\nterminal p1\nratio -3\n", "1 to 99"),
            (
                "bateri 2\nplace\nterminal p1\nkeep-open true\n",
                "yes or no",
            ),
            ("bateri 2\nls\nformat yaml\n", "text or json"),
            ("bateri 2\nls\nterminal p1\n", "takes no `terminal`"),
        ];
        for (text, mentions) in cases {
            let failure = usage(text);
            assert_eq!(failure.kind, Kind::Usage, "{text:?}");
            assert!(
                failure.text.contains(mentions),
                "{text:?} → {failure:?} should mention {mentions:?}"
            );
        }
        // A message that is too long is refused before it is read.
        let long = format!("bateri 2\nnotify\ntext {}\n", "x".repeat(MAX_BYTES));
        assert!(usage(&long).text.contains("bytes"));
        let long = Request::Notify("x".repeat(MAX_BYTES));
        assert_eq!(long.encode().expect_err("too long").kind, Kind::Usage);
        let long = Request::Message("x".repeat(MAX_BYTES));
        assert_eq!(long.encode().expect_err("too long").kind, Kind::Usage);
        assert_eq!(
            Request::Place(Place {
                ratio: Some(100),
                ..bare()
            })
            .encode()
            .expect_err("1 to 99")
            .kind,
            Kind::Usage
        );
    }

    #[test]
    fn a_version_that_is_not_read_is_its_own_error_that_names_the_one_that_is() {
        // Version 1, the one before this, is not read: nobody used its commands when it went.
        for text in [
            "bateri 1\nplace\nterminal p1\n",
            "bateri 1\nls\n",
            "bateri 3\nplace\nterminal p1\nfuture-key x\n",
            "bateri 4000000000\nls\n",
        ] {
            let failure = usage(text);
            assert_eq!(failure.kind, Kind::Version, "{text:?}");
            assert!(
                failure.text.contains("reads version 2"),
                "{text:?} -> {failure:?}"
            );
        }
        for text in [
            "bateri 1\nok\n",
            "bateri 3\nok\n",
            "bateri 1\nok placed\nlanded as_asked\n",
        ] {
            assert_eq!(
                Reply::parse(text).expect_err(text).kind,
                Kind::Version,
                "{text:?}"
            );
        }
        // A number that does not fit is not a version.
        assert_eq!(usage("bateri 99999999999\nls\n").kind, Kind::Usage);
    }

    #[test]
    fn a_placed_reply_names_the_tab_group_and_window_by_their_kind() {
        // Each line holds an id of its own kind, written plainly.
        for line in [
            "tab g1",
            "tab w1",
            "tab p1",
            "tab 3",
            "tab t03",
            "tab t0",
            "tab T3",
            "group t1",
            "window t1",
            "window g1",
            "tab ",
        ] {
            let text =
                format!("bateri 2\nok placed\nlanded as_asked\nsqueezed no\nhidden no\n{line}\n");
            let failure = Reply::parse(&text).expect_err(&text);
            assert_eq!(failure.kind, Kind::Usage, "{line:?}");
        }
        // A line twice is refused as any key is.
        let twice =
            "bateri 2\nok placed\nlanded as_asked\nsqueezed no\nhidden no\ntab t1\ntab t2\n";
        assert!(Reply::parse(twice).is_err());
        // What the bateri app writes for a pane no window has yet: no line of the three.
        let waiting = Reply::Placed(Placed {
            landed: Landed::Waiting,
            next_to: None,
            squeezed: false,
            hidden: false,
            tab: None,
            group: None,
            window: None,
            keyboard_stayed: false,
        });
        assert_eq!(
            waiting.encode(),
            "bateri 2\nok placed\nlanded waiting\nsqueezed no\nhidden no\n"
        );
    }

    #[test]
    fn no_text_makes_the_reader_panic() {
        let seeds = [
            V2_PLACE,
            V2_LS,
            V2_CLOSE,
            V2_NOTIFY,
            V2_MESSAGE,
            V2_HAPTIC_NAMED,
            V2_SOUND,
            V2_HOTKEY_PIN,
            V2_FOCUS_TAB,
            V2_MOVE,
            V2_RESIZE,
            V2_CLOSE_TAB,
            V2_RENAME,
            V2_MOVE_TAB_GROUP,
            V2_PLACE_IN_GROUP,
            V2_PLACE_NEW_GROUP,
            V2_REPLY_PLACED,
            V2_REPLY_TEXT,
            V2_REPLY_ERROR,
            FLOAT_PLACE_AT,
            FLOAT_MOVE_FRAMED,
            FLOAT_DOCK,
            "bateri 2\nnotify\ntext héllo wörld ✓\n",
        ];
        for seed in seeds {
            // Every prefix on a character boundary, and every character left out.
            for end in (0..=seed.len()).filter(|&end| seed.is_char_boundary(end)) {
                let cut = &seed[..end];
                let _ = Request::parse(cut);
                let _ = Reply::parse(cut);
            }
            for (at, c) in seed.char_indices() {
                let mut without = String::from(&seed[..at]);
                without.push_str(&seed[at + c.len_utf8()..]);
                let _ = Request::parse(&without);
                let _ = Reply::parse(&without);
            }
        }
        for text in [
            "\n",
            "\n\n\n",
            " ",
            "bateri ",
            "bateri 2\n\n",
            "\u{0}",
            "bateri 2\nls\n \n",
        ] {
            let _ = Request::parse(text);
            let _ = Reply::parse(text);
        }
    }

    #[test]
    fn the_reply_of_version_two_is_written_and_read_byte_for_byte() {
        let cases = [
            (V2_REPLY_DONE, Reply::Done),
            (V2_REPLY_START, Reply::Start),
            (
                V2_REPLY_PLACED,
                Reply::Placed(Placed {
                    landed: Landed::BesideGroup,
                    next_to: Some(Anchor::of(Terminal(4))),
                    squeezed: false,
                    hidden: true,
                    tab: None,
                    group: None,
                    window: None,
                    keyboard_stayed: false,
                }),
            ),
            (
                V2_REPLY_PLACED_AT,
                Reply::Placed(Placed {
                    landed: Landed::AsAsked,
                    next_to: None,
                    squeezed: false,
                    hidden: false,
                    tab: Id::new(IdKind::Tab, 3),
                    group: Id::new(IdKind::Group, 1),
                    window: Id::new(IdKind::Window, 1),
                    keyboard_stayed: false,
                }),
            ),
            (
                V2_REPLY_PLACED_LOOSE,
                Reply::Placed(Placed {
                    landed: Landed::AsAsked,
                    next_to: None,
                    squeezed: false,
                    hidden: false,
                    tab: Id::new(IdKind::Tab, 3),
                    group: None,
                    window: Id::new(IdKind::Window, 1),
                    keyboard_stayed: false,
                }),
            ),
            (V2_REPLY_TEXT, Reply::Text("window id:w1\n".to_owned())),
            (
                V2_REPLY_ERROR,
                Reply::Failed(Failure::new(Kind::Refused, "the user said no")),
            ),
        ];
        for (text, reply) in cases {
            assert_eq!(Reply::parse(text).as_ref(), Ok(&reply), "{text:?}");
            assert_eq!(reply.encode(), text, "{reply:?}");
        }
    }

    #[test]
    fn a_reply_that_says_start_has_nothing_after_it_and_an_ssh_reply_is_relay_or_here() {
        assert_eq!(Reply::parse("bateri 2\nok start\nextra\n").ok(), None);
        for reach in [Reach::Relay, Reach::Here] {
            let reply = Reply::Text(reach.text());
            assert_eq!(Reply::parse(&reply.encode()).as_ref(), Ok(&reply));
            assert_eq!(Reach::parse(&reach.text()).as_ref(), Ok(&reach));
        }
        assert_eq!(Reach::Relay.text(), "relay\n");
        assert_eq!(Reach::Here.text(), "here\n");
        // The words of an `ssh` command are no reply any more.
        assert!(Reach::parse("arg ssh\narg -p\n").is_err());
        assert!(Reach::parse("").is_err());
        assert!(Reach::parse("nothing\n").is_err());
    }

    #[test]
    fn a_pane_whose_keyboard_stayed_says_so_and_nothing_else_changes() {
        let placed = Placed {
            landed: Landed::AsAsked,
            next_to: Some(Anchor::of(Terminal(4))),
            squeezed: false,
            hidden: false,
            tab: Id::new(IdKind::Tab, 3),
            group: None,
            window: Id::new(IdKind::Window, 1),
            keyboard_stayed: true,
        };
        let text = Reply::Placed(placed.clone()).encode();
        assert!(text.ends_with("window w1\nkeyboard stayed\n"), "{text}");
        assert_eq!(Reply::parse(&text), Ok(Reply::Placed(placed.clone())));
        // Without the word the keyboard went where it was asked.
        let moved = Reply::Placed(Placed {
            keyboard_stayed: false,
            ..placed
        })
        .encode();
        assert!(!moved.contains("keyboard"), "{moved}");
        assert!(
            Reply::parse(&moved.replace("hidden no\n", "hidden no\nkeyboard moved\n")).is_err()
        );
    }

    #[test]
    fn a_text_reply_is_the_rest_of_the_message_exactly() {
        for body in [
            "",
            "no newline at the end",
            "a\n\nb\n\n",
            "  leading spaces\n",
        ] {
            let reply = Reply::Text(body.to_owned());
            assert_eq!(Reply::parse(&reply.encode()), Ok(reply), "{body:?}");
        }
        // A reply with nobody placed beside, and one that waits.
        let reply = Reply::Placed(Placed {
            landed: Landed::Waiting,
            next_to: None,
            squeezed: false,
            hidden: false,
            tab: None,
            group: None,
            window: None,
            keyboard_stayed: false,
        });
        assert_eq!(Reply::parse(&reply.encode()), Ok(reply));
    }

    #[test]
    fn an_error_is_one_line_whatever_its_words_held() {
        let reply = Reply::Failed(Failure::new(Kind::Failed, "two\nlines\tand a tab"));
        let text = reply.encode();
        assert_eq!(text, "bateri 2\nerror failed two lines and a tab\n");
        assert_eq!(
            Reply::parse(&text),
            Ok(Reply::Failed(Failure::new(
                Kind::Failed,
                "two lines and a tab"
            )))
        );
        for kind in Kind::ALL {
            let reply = Reply::Failed(Failure::new(kind, "x"));
            assert_eq!(Reply::parse(&reply.encode()), Ok(reply));
        }
        assert!(Reply::parse("bateri 2\nerror bad x\n").is_err());
        assert!(Reply::parse("bateri 2\nmaybe\n").is_err());
        assert_eq!(
            Reply::parse("bateri 3\nok\n").expect_err("version").kind,
            Kind::Version
        );
    }

    #[test]
    fn the_share_of_a_ratio_is_its_percent() {
        assert_eq!(place().share(), Some(0.3));
        assert_eq!(bare().share(), None);
    }
    const V2_SSH: &str = "bateri 2\nssh\nserver prod\n";
    const V2_PLACE_ON: &str = "bateri 2\nplace\nterminal p9\nanchor p4\nserver deploy@prod\n";

    /// The words that reach a server and the pane for a terminal that runs on one are written and
    /// read byte for byte, and what `ssh` could take for an option, or for two hosts, is no name.
    const V2_RELAY: &str = "bateri 2\nrelay\nserver prod\nwords x73656e64 x7039 x710a\n";

    /// `bateri config set font.family Kode Mono`, as the format freezes it.
    const V2_CONFIG: &str =
        "bateri 2\nconfig\nwords x736574 x666f6e742e66616d696c79 x4b6f6465204d6f6e6f\n";

    #[test]
    fn the_words_of_config_go_whole_as_hex_so_a_value_with_spaces_stays_one_word() {
        let asked = Request::Config(vec![
            "set".to_owned(),
            "font.family".to_owned(),
            "Kode Mono".to_owned(),
        ]);
        assert_eq!(Request::parse(V2_CONFIG), Ok(asked.clone()));
        assert_eq!(asked.encode().as_deref(), Ok(V2_CONFIG));
        let odd = Request::Config(vec!["set".to_owned(), "a\nb".to_owned(), String::new()]);
        let text = odd.encode().expect("encoded");
        assert_eq!(Request::parse(&text), Ok(odd));
        assert!(Request::Config(Vec::new()).encode().is_err());
        assert!(Request::parse("bateri 2\nconfig\n").is_err());
        assert!(Request::parse("bateri 2\nconfig\nwords set\n").is_err());
    }
    const V2_REPLY_RELAYED: &str =
        "bateri 2\nok relayed\nstatus 3\nstderr 1\nkablo: no such session\nfirst\nsecond\n";

    fn relay(server: &str, words: &[&str]) -> Relay {
        Relay {
            server: server.to_owned(),
            words: words.iter().map(|word| (*word).to_owned()).collect(),
        }
    }

    #[test]
    fn a_command_for_another_machine_is_relayed_with_its_words_as_hex_so_a_line_break_survives() {
        let asked = relay("prod", &["send", "p9", "q\n"]);
        assert_eq!(Request::parse(V2_RELAY), Ok(Request::Relay(asked.clone())));
        assert_eq!(Request::Relay(asked).encode().as_deref(), Ok(V2_RELAY));

        // Everything a word may hold comes back as it went: empty, a quote, a dollar, unicode,
        // a tab and a carriage return.
        let odd = relay(
            "@local",
            &["send", "p9", "", "it's $HOME `x`", "ünï\t\r\n\n", "-"],
        );
        let text = Request::Relay(odd.clone()).encode().expect("encoded");
        assert_eq!(text.matches('\n').count(), 4, "{text:?}");
        assert_eq!(Request::parse(&text), Ok(Request::Relay(odd)));

        // The commands that are relayed are the ones a program needs on the other machine.
        for verb in RELAYED {
            let text = Request::Relay(relay("prod", &[verb, "p9"]))
                .encode()
                .expect("encoded");
            assert!(Request::parse(&text).is_ok(), "{verb}");
        }
        for verb in ["ls", "focus", "rename", "ssh", "sh", "tab", "window", "-c"] {
            assert!(
                Request::Relay(relay("prod", &[verb, "p9"]))
                    .encode()
                    .is_err(),
                "{verb}"
            );
            let hex = hex_word(verb);
            let text = format!("bateri 2\nrelay\nserver prod\nwords {hex}\n");
            assert_eq!(
                Request::parse(&text).map_err(|failure| failure.kind),
                Err(Kind::Usage),
                "{verb}"
            );
        }
    }

    #[test]
    fn a_relay_that_is_not_written_plainly_is_a_usage_error() {
        for bad in [
            "bateri 2\nrelay\nserver prod\n",
            "bateri 2\nrelay\nwords x73656e64\n",
            "bateri 2\nrelay\nserver prod\nwords \n",
            "bateri 2\nrelay\nserver prod\nwords send\n",
            "bateri 2\nrelay\nserver prod\nwords x7365 x6\n",
            "bateri 2\nrelay\nserver prod\nwords x7365  x6e\n",
            "bateri 2\nrelay\nserver prod\nwords x73656e64 xzz\n",
            "bateri 2\nrelay\nserver prod\nwords x73656e64 x00\n",
            "bateri 2\nrelay\nserver prod\nwords x73656e64 xff\n",
            "bateri 2\nrelay\nserver -oProxyCommand=x\nwords x73656e64\n",
            "bateri 2\nrelay\nserver @prod\nwords x73656e64\n",
            "bateri 2\nrelay\nserver prod\nwords x73656e64\nwords x73656e64\n",
            "bateri 2\nrelay\nserver prod\nwords x73656e64\nextra x\n",
        ] {
            assert_eq!(
                Request::parse(bad).map_err(|failure| failure.kind),
                Err(Kind::Usage),
                "{bad:?}"
            );
        }
        // Too many words, and a NUL that no argument can hold.
        let many = vec!["send"; RELAY_WORDS + 1];
        assert!(Request::Relay(relay("prod", &many)).encode().is_err());
        assert!(
            Request::Relay(relay("prod", &["send", "p9", "a\0b"]))
                .encode()
                .is_err()
        );
    }

    #[test]
    fn a_relay_may_be_long_where_every_other_request_may_not() {
        let long = "x".repeat(MAX_BYTES);
        let text = Request::Relay(relay("prod", &["send", "p9", &long]))
            .encode()
            .expect("a long text is relayed");
        assert!(text.len() > MAX_BYTES);
        assert!(Request::parse(&text).is_ok());
        let too_long = "x".repeat(RELAY_MAX_BYTES);
        assert!(
            Request::Relay(relay("prod", &["send", "p9", &too_long]))
                .encode()
                .is_err()
        );
        let text = format!(
            "bateri 2\nrelay\nserver prod\nwords {}\n",
            "x".repeat(RELAY_MAX_BYTES)
        );
        assert_eq!(
            Request::parse(&text).map_err(|failure| failure.kind),
            Err(Kind::Usage)
        );
        // A message of another verb is still held to the small limit.
        let long = format!("bateri 2\nnotify\ntext {}\n", "x".repeat(MAX_BYTES));
        assert!(Request::parse(&long).is_err());
    }

    #[test]
    fn a_relayed_reply_says_how_the_command_ended_and_what_it_said_on_either_channel() {
        let reply = Reply::Relayed(Relayed {
            status: 3,
            stderr: vec!["kablo: no such session".to_owned()],
            stdout: "first\nsecond\n".to_owned(),
        });
        assert_eq!(reply.encode(), V2_REPLY_RELAYED);
        assert_eq!(Reply::parse(V2_REPLY_RELAYED), Ok(reply));

        // Stdout is as it was said: no trailing line break added, none taken away, and a line
        // that looks like the header of a reply is only text.
        for stdout in ["", "no break", "\n\n", "status 9\nstderr 4\n", "a\r\nb"] {
            let reply = Reply::Relayed(Relayed::of(0, "", stdout));
            assert_eq!(Reply::parse(&reply.encode()), Ok(reply), "{stdout:?}");
        }

        // Stderr is cut to a few plain lines.
        let noisy = "a\tb\n\n  \nsecond\u{7}\n".to_owned() + &"x".repeat(1000) + "\n";
        let relayed = Relayed::of(1, &noisy, "");
        assert_eq!(relayed.stderr[0], "a b");
        assert_eq!(relayed.stderr[1], "second ");
        assert_eq!(relayed.stderr[2].len(), 400);
        let many = "l\n".repeat(100);
        assert_eq!(Relayed::of(1, &many, "").stderr.len(), 20);
        let reply = Reply::Relayed(relayed);
        assert_eq!(Reply::parse(&reply.encode()), Ok(reply));

        for bad in [
            "bateri 2\nok relayed\n",
            "bateri 2\nok relayed\nstatus x\nstderr 0\n",
            "bateri 2\nok relayed\nstatus 256\nstderr 0\n",
            "bateri 2\nok relayed\nstatus 01\nstderr 0\n",
            "bateri 2\nok relayed\nstatus 1\n",
            "bateri 2\nok relayed\nstatus 1\nstderr 21\n",
            "bateri 2\nok relayed\nstatus 1\nstderr 2\none\n",
        ] {
            assert!(Reply::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn this_computer_is_named_by_the_word_that_no_host_can_be() {
        assert_eq!(
            Request::parse("bateri 2\nssh\nserver @local\n"),
            Ok(Request::Ssh("@local".to_owned()))
        );
        for bad in ["@locale", "@local@", "@Local", "local@", " @local"] {
            let ask = format!("bateri 2\nssh\nserver {bad}\n");
            assert!(Request::parse(&ask).is_err(), "{bad:?}");
        }
        let Ok(Request::Place(on)) =
            Request::parse("bateri 2\nplace\nterminal p9\nanchor p4\nserver @local\n")
        else {
            panic!("a place");
        };
        assert_eq!(on.server.as_deref(), Some("@local"));
    }

    #[test]
    fn a_server_is_asked_for_by_the_name_ssh_takes_and_a_pane_for_its_terminal_names_it() {
        assert_eq!(Request::parse(V2_SSH), Ok(Request::Ssh("prod".to_owned())));
        assert_eq!(
            Request::Ssh("prod".to_owned()).encode().as_deref(),
            Ok(V2_SSH)
        );
        let Ok(Request::Place(on)) = Request::parse(V2_PLACE_ON) else {
            panic!("a place");
        };
        assert_eq!(on.server.as_deref(), Some("deploy@prod"));
        assert_eq!(Request::Place(on).encode().as_deref(), Ok(V2_PLACE_ON));

        for bad in [
            "",
            "-oProxyCommand=x",
            "-prod",
            "pr od",
            "prod\u{7}",
            "a;b",
            "$(x)",
            "prod@",
            "a@b@c",
            "@prod",
            "ünï",
            &"a".repeat(254),
        ] {
            let ask = format!("bateri 2\nssh\nserver {bad}\n");
            assert_eq!(
                Request::parse(&ask).map_err(|failure| failure.kind),
                Err(Kind::Usage),
                "{bad:?}"
            );
            assert!(Request::Ssh(bad.to_owned()).encode().is_err(), "{bad:?}");
        }
        assert_eq!(
            Request::parse("bateri 2\nssh\n").map_err(|failure| failure.kind),
            Err(Kind::Usage)
        );
        assert_eq!(
            Request::parse("bateri 2\nssh\nserver prod\nextra x\n").map_err(|f| f.kind),
            Err(Kind::Usage)
        );
        // A terminal that is not started and one that runs on a server do not go together.
        assert_eq!(
            Request::parse("bateri 2\nplace\nterminal p9\nanchor p4\nfresh /tmp\nserver prod\n")
                .map_err(|failure| failure.kind),
            Err(Kind::Usage)
        );
        let both = Place {
            fresh: Some("/tmp".to_owned()),
            shell: None,
            server: Some("prod".to_owned()),
            ..place()
        };
        assert!(Request::Place(both).encode().is_err());
    }

    /// A pane of another machine is written after an `@` and read back the same, in every verb
    /// that names a pane to work on; the `anchor` of a `place` is the sender's own and takes none.
    #[test]
    fn a_pane_of_another_machine_is_an_address_in_the_verbs_that_work_on_panes() {
        let address = |text: &str| Anchor::address(text).expect("an address");
        assert_eq!(address("p9@prod").name(), "p9");
        assert_eq!(address("p9@prod").machine(), Some("prod"));
        assert_eq!(address("p9@prod").to_string(), "p9@prod");
        assert_eq!(address("p9").machine(), None);
        assert_eq!(address("p9@local").machine(), Some("local"));
        assert_eq!(address("b-0a1b@10.0.0.5").machine(), Some("10.0.0.5"));
        assert_eq!(address("p9@fe80::1").machine(), Some("fe80::1"));
        for bad in [
            "p9@", "@prod", "p9@-x", "p9@a b", "p9@a@b", "p9@pr/od", "p 9@prod", "p9@é",
        ] {
            assert_eq!(Anchor::address(bad), None, "{bad:?}");
        }
        // A name is not an address and an address is not a name: kablo's alphabet has no `@`.
        assert_eq!(Anchor::parse("p9@prod"), None);

        let verbs = [
            "bateri 2\nclose\nterminal p9@prod\n",
            "bateri 2\nfocus\nsubject pane\nid p9@prod\n",
            "bateri 2\nzoom\nterminal p9@prod\n",
            "bateri 2\nminimize\nterminal p9@prod\n",
            "bateri 2\nswap\nterminal p9@prod\nother p3\n",
            "bateri 2\nmove\nterminal p9@prod\nbeside p3@local\nside right\n",
            "bateri 2\nresize\nterminal p9@prod\nside left\nsteps 2\n",
        ];
        for text in verbs {
            let request = Request::parse(text).expect(text);
            assert_eq!(request.encode().as_deref(), Ok(text), "{text}");
        }
        assert_eq!(
            Request::parse(verbs[0]),
            Ok(Request::Close(address("p9@prod")))
        );
        // Not in a place, where the pane goes beside a terminal of the sender's.
        assert_eq!(
            Request::parse("bateri 2\nplace\nterminal p9\nanchor p4@prod\n")
                .map_err(|failure| failure.kind),
            Err(Kind::Usage)
        );
        let there = Place {
            anchor: Some(address("p4@prod")),
            ..place()
        };
        assert!(Request::Place(there).encode().is_err());
    }

    // The keys that float a pane came after the fixtures above, in the same version; they are
    // frozen the same way and never edited.
    const FLOAT_PLACE: &str = "bateri 2\nplace\nterminal p9\nanchor p4\nfloat yes\n";
    const FLOAT_PLACE_AT: &str = "bateri 2\nplace\nterminal p9\nanchor p4\nfocus yes\nfloat yes\nat 10,20\nsize 50,40\ntab t3\n";
    const FLOAT_MOVE: &str = "bateri 2\nmove\nterminal p9\nfloat yes\n";
    const FLOAT_MOVE_FRAMED: &str =
        "bateri 2\nmove\nterminal p9\nfloat yes\nat 0,100\nsize 30,100\n";
    const FLOAT_DOCK: &str = "bateri 2\nmove\nterminal p9\ndock yes\n";
    const FLOAT_REFRAME_AT: &str = "bateri 2\nmove\nterminal p9@prod\nat 5,5\n";
    const FLOAT_REFRAME_SIZE: &str = "bateri 2\nmove\nterminal p9\nsize 60,70\n";

    // `minimized` came after the keys above, in the same version; frozen the same way.
    const FLOAT_PLACE_MINIMIZED: &str =
        "bateri 2\nplace\nterminal p9\nanchor p4\nkeep-open yes\nfloat yes\nminimized yes\n";
    const FLOAT_PLACE_MINIMIZED_AT: &str = "bateri 2\nplace\nterminal p9\nanchor p4\nfloat yes\nat 10,20\nsize 50,40\nminimized yes\ntab t3\n";

    /// A card that is seen, where `frame` says.
    fn card(frame: Frame) -> Floating {
        Floating {
            frame,
            minimized: false,
        }
    }

    /// A capsule whose card would be where `frame` says.
    fn capsule(frame: Frame) -> Floating {
        Floating {
            frame,
            minimized: true,
        }
    }

    fn floating(at: Option<(u8, u8)>, size: Option<(u8, u8)>) -> Frame {
        Frame {
            at: at.map(|(x, y)| Spot { x, y }),
            size: size.map(|(width, height)| Extent { width, height }),
        }
    }

    #[test]
    fn a_pane_that_floats_is_read_and_written_byte_for_byte() {
        let cases = [
            (
                FLOAT_PLACE,
                Request::Place(Place {
                    float: Some(Floating::default()),
                    ..bare_with_anchor()
                }),
            ),
            (
                FLOAT_PLACE_AT,
                Request::Place(Place {
                    focus: true,
                    float: Some(card(floating(Some((10, 20)), Some((50, 40))))),
                    home: Home {
                        tab: Id::parse("t3"),
                        ..Home::default()
                    },
                    ..bare_with_anchor()
                }),
            ),
            (
                FLOAT_MOVE,
                Request::Arrange(Arrange::Float {
                    pane: pane(9),
                    frame: Frame::default(),
                }),
            ),
            (
                FLOAT_MOVE_FRAMED,
                Request::Arrange(Arrange::Float {
                    pane: pane(9),
                    frame: floating(Some((0, 100)), Some((30, 100))),
                }),
            ),
            (FLOAT_DOCK, Request::Arrange(Arrange::Dock(pane(9)))),
            (
                FLOAT_REFRAME_AT,
                Request::Arrange(Arrange::Reframe {
                    pane: Anchor::address("p9@prod").expect("an address"),
                    frame: floating(Some((5, 5)), None),
                }),
            ),
            (
                FLOAT_REFRAME_SIZE,
                Request::Arrange(Arrange::Reframe {
                    pane: pane(9),
                    frame: floating(None, Some((60, 70))),
                }),
            ),
        ];
        for (text, request) in cases {
            assert_eq!(Request::parse(text).as_ref(), Ok(&request), "{text}");
            assert_eq!(request.encode().as_deref(), Ok(text), "{text}");
        }
        // `no` is the same as no line, as it is for the flags there already are.
        assert_eq!(
            Request::parse("bateri 2\nplace\nterminal p9\nanchor p4\nfloat no\n"),
            Ok(Request::Place(bare_with_anchor()))
        );
        assert_eq!(
            Request::parse("bateri 2\nmove\nterminal p9\ndock no\nfloat yes\n"),
            Request::parse(FLOAT_MOVE)
        );
    }

    #[test]
    fn a_pane_born_as_a_capsule_is_read_and_written_byte_for_byte() {
        let cases = [
            (
                FLOAT_PLACE_MINIMIZED,
                Place {
                    keep_open: true,
                    float: Some(capsule(Frame::default())),
                    ..bare_with_anchor()
                },
            ),
            (
                FLOAT_PLACE_MINIMIZED_AT,
                Place {
                    float: Some(capsule(floating(Some((10, 20)), Some((50, 40))))),
                    home: Home {
                        tab: Id::parse("t3"),
                        ..Home::default()
                    },
                    ..bare_with_anchor()
                },
            ),
        ];
        for (text, place) in cases {
            let request = Request::Place(place);
            assert_eq!(Request::parse(text).as_ref(), Ok(&request), "{text}");
            assert_eq!(request.encode().as_deref(), Ok(text), "{text}");
        }
        // `no` is the same as no line, and a card that is seen is what a float was before the key.
        assert_eq!(
            Request::parse("bateri 2\nplace\nterminal p9\nanchor p4\nfloat yes\nminimized no\n"),
            Request::parse(FLOAT_PLACE)
        );
    }

    #[test]
    fn a_capsule_goes_with_a_float_and_no_focus() {
        let place = "bateri 2\nplace\nterminal p9\nanchor p4\n";
        for (extra, word) in [
            ("minimized yes\n", "goes with `float`"),
            ("float no\nminimized yes\n", "goes with `float`"),
            ("float yes\nminimized maybe\n", "yes or no"),
            ("float yes\nminimized yes\nminimized yes\n", "given twice"),
            ("float yes\nfocus yes\nminimized yes\n", "no `focus`"),
        ] {
            let failure = usage(&format!("{place}{extra}"));
            assert_eq!(failure.kind, Kind::Usage, "{extra:?}");
            assert!(failure.text.contains(word), "{extra:?}: {}", failure.text);
        }
        // `minimized no` is no line, with a float or without, and a card that is seen may take the focus.
        assert_eq!(
            Request::parse("bateri 2\nplace\nterminal p9\nanchor p4\nminimized no\n"),
            Ok(Request::Place(bare_with_anchor()))
        );
        assert_eq!(
            Request::parse(
                "bateri 2\nplace\nterminal p9\nanchor p4\nfocus yes\nfloat yes\nminimized no\n"
            ),
            Ok(Request::Place(Place {
                focus: true,
                float: Some(Floating::default()),
                ..bare_with_anchor()
            }))
        );
        // Other verbs take no `minimized`.
        for verb in ["move\nterminal p9\nfloat yes\n", "minimize\n", "zoom\n"] {
            let failure = usage(&format!("bateri 2\n{verb}minimized yes\n"));
            assert!(
                failure.text.contains("takes no `minimized`"),
                "{verb:?}: {}",
                failure.text
            );
        }
        // What the other end could not read back is not written.
        let focused = Place {
            focus: true,
            float: Some(capsule(Frame::default())),
            ..bare_with_anchor()
        };
        assert!(Request::Place(focused).encode().is_err());
    }

    #[test]
    fn a_corner_and_a_size_are_whole_percents_written_plainly() {
        assert_eq!(Spot::parse("0,100"), Some(Spot { x: 0, y: 100 }));
        assert_eq!(
            Extent::parse("55,60"),
            Some(Extent {
                width: 55,
                height: 60
            })
        );
        assert_eq!(Spot { x: 7, y: 80 }.to_string(), "7,80");
        for bad in [
            "", "5", "5,", ",5", "5,5,5", "101,0", "0,101", "256,1", "-1,2", "+1,2", "01,2",
            "1,02", "1, 2", " 1,2", "1,2 ", "1.5,2", "a,b", "1;2", "1x2",
        ] {
            assert_eq!(Spot::parse(bad), None, "{bad:?}");
            assert_eq!(Extent::parse(bad), None, "{bad:?}");
        }
        for bad in ["101,0", "10", "01,2", "1, 2", "-1,2"] {
            for key in ["at", "size"] {
                let text = format!("bateri 2\nmove\nterminal p9\nfloat yes\n{key} {bad}\n");
                let failure = usage(&text);
                assert_eq!(failure.kind, Kind::Usage, "{text:?}");
                assert!(
                    failure.text.contains(&format!("`{key}` is")),
                    "{text:?}: {}",
                    failure.text
                );
            }
        }
    }

    #[test]
    fn what_floats_goes_with_no_split_and_no_other_place() {
        let place = "bateri 2\nplace\nterminal p9\nanchor p4\n";
        let moving = "bateri 2\nmove\nterminal p9\n";
        for (base, extra, word) in [
            (place, "at 10,20\n", "go with `float`"),
            (place, "size 50,40\n", "go with `float`"),
            (place, "float no\nat 10,20\n", "go with `float`"),
            (place, "float yes\nside left\n", "no split"),
            (place, "float yes\nside tab\n", "no split"),
            (place, "float yes\nratio 30\n", "no split"),
            (place, "float yes\ngroup g1\n", "the side is `tab`"),
            (place, "float yes\nnew-group api\n", "the side is `tab`"),
            (place, "float yes\nwindow w1\n", "the side is `tab`"),
            (place, "float yes\nlabel web\n", "label of a tab"),
            (place, "float maybe\n", "yes or no"),
            (place, "float yes\nat 10,20\nat 1,1\n", "given twice"),
            (moving, "float yes\ndock yes\n", "do not go together"),
            (moving, "dock yes\nat 1,1\n", "no `at` and no `size`"),
            (moving, "dock yes\nsize 1,1\n", "no `at` and no `size`"),
            (
                moving,
                "float yes\nbeside p3\nside right\n",
                "nothing that says",
            ),
            (moving, "float yes\nside right\n", "nothing that says"),
            (moving, "float yes\ntab t3\n", "nothing that says"),
            (moving, "dock yes\ntab t3\n", "nothing that says"),
            (
                moving,
                "float yes\nside tab\nnew-group api\n",
                "nothing that says",
            ),
            (
                moving,
                "at 1,1\nbeside p3\nside left\n",
                "nothing that says",
            ),
            (
                moving,
                "size 1,1\nside tab\nlabel web\n",
                "nothing that says",
            ),
            (
                "bateri 2\nmove\nsubject tab\nid t3\ngroup g1\n",
                "float yes\n",
                "for a pane, not a tab",
            ),
            (
                "bateri 2\nmove\nsubject tab\nid t3\ngroup g1\n",
                "at 1,1\n",
                "for a pane, not a tab",
            ),
            ("bateri 2\nzoom\n", "float yes\n", "takes no `float`"),
            ("bateri 2\nminimize\n", "float yes\n", "takes no `float`"),
            ("bateri 2\nresize\nside left\n", "at 1,1\n", "takes no `at`"),
            (
                "bateri 2\nclose\nterminal p9\n",
                "dock yes\n",
                "takes no `dock`",
            ),
        ] {
            let failure = usage(&format!("{base}{extra}"));
            assert_eq!(failure.kind, Kind::Usage, "{extra:?}");
            assert!(failure.text.contains(word), "{extra:?}: {}", failure.text);
        }
        // A move with no pane to move is no move.
        assert!(
            usage("bateri 2\nmove\nfloat yes\n")
                .text
                .contains("needs a `terminal`")
        );
        assert!(
            usage("bateri 2\nmove\ndock yes\n")
                .text
                .contains("needs a `terminal`")
        );
        // A move with neither a place nor a float asks for a place, as it did.
        assert!(
            usage("bateri 2\nmove\nterminal p9\nfloat no\n")
                .text
                .contains("needs a `beside`")
        );
    }

    #[test]
    fn what_cannot_be_read_back_is_not_written() {
        let split_and_float = Place {
            side: Some(Side::Right),
            float: Some(Floating::default()),
            ..bare_with_anchor()
        };
        assert!(Request::Place(split_and_float).encode().is_err());
        let sized_and_ratioed = Place {
            ratio: Some(30),
            float: Some(Floating::default()),
            ..bare_with_anchor()
        };
        assert!(Request::Place(sized_and_ratioed).encode().is_err());
        let in_a_group = Place {
            float: Some(Floating::default()),
            home: Home {
                group: Id::parse("g1"),
                ..Home::default()
            },
            ..bare_with_anchor()
        };
        assert!(Request::Place(in_a_group).encode().is_err());
        for frame in [
            floating(Some((101, 0)), None),
            floating(Some((0, 101)), None),
            floating(None, Some((101, 5))),
            floating(None, Some((5, 255))),
        ] {
            assert!(
                Request::Place(Place {
                    float: Some(card(frame)),
                    ..bare_with_anchor()
                })
                .encode()
                .is_err(),
                "{frame:?}"
            );
            assert!(
                Request::Arrange(Arrange::Float {
                    pane: pane(9),
                    frame
                })
                .encode()
                .is_err(),
                "{frame:?}"
            );
            assert!(
                Request::Arrange(Arrange::Reframe {
                    pane: pane(9),
                    frame
                })
                .encode()
                .is_err(),
                "{frame:?}"
            );
        }
        // A pane that is moved or resized in place is moved or resized by something.
        assert!(
            Request::Arrange(Arrange::Reframe {
                pane: pane(9),
                frame: Frame::default()
            })
            .encode()
            .is_err()
        );
    }
}
