//! The program status protocol (`OSC 7501`): a program tells the terminal what it
//! is doing (at rest, working, blocked on the user, finished, failed) and the
//! terminal keeps one record per id. This module is the one set of rules for
//! those records: what a report may say, how a report is read, and how long a
//! record lives. The relay's screen (`kablo-screen`) and the terminal application
//! both keep records with it, so the same bytes are never read by two rules.
//!
//! **A report is read whole or not at all.** The payload is `key=value` pairs
//! separated by `:`. A pair without `=` and a key that is not known are skipped, the
//! last of a repeated key wins, and a report that breaks a limit, fails to decode,
//! names an unknown `state` or `kind`, or carries a control character in a text is
//! dropped whole, never half applied. `title` and `msg` are base64 of UTF-8 text.
//!
//! **A record is what the last report said.** A report for an id replaces its
//! record: a report that names no `app`, `title` or `msg` leaves the record without
//! them (the application's presentation may carry a name from the report before; the
//! record does not). A record keeps the update's number and the number of the
//! update that put it in its present state, so a repeat of the state (a progress
//! update) does not restart "how long". The records read no clock: whoever reads
//! the time stamps the numbers.
//!
//! **How long a record lives.** `state=clear` takes the record and the ones
//! below it (`build` takes `build/test`; no id takes all). A shell prompt, and the end
//! of a command, take the records of a program that is still there (idle, working,
//! blocked) and keep the results nobody has seen yet (done, failed). A terminal
//! reset takes all. Past [`MAX_RECORDS`] the record updated longest ago goes.
//!
//! **`OSC 9 ; 4` stands in for the root record** until the first `OSC 7501` report
//! arrives ([`progress`]): ConEmu's progress sequence (what `cargo`, `zig` and `winget`
//! print) says "working" and "failed" and nothing else, and a program that speaks the
//! richer protocol must not be second-guessed by the poorer one.
//!
//! **`effective_app`** is the name a record answers to: its own `app`, else the
//! nearest ancestor's that has one ([`Records::effective_app`]).

use std::collections::BTreeMap;

/// The OSC number. Not our choice: the protocol's.
pub const STATUS_OSC: u32 = 7501;

/// The upper bound of the `ESC ] 7501 ;` payload, in bytes: the protocol's limit for the
/// whole sequence, taken whole (the introducer and terminator it counts are a few bytes).
/// A report over it is dropped and the scanner skips to the terminator.
pub const STATUS_PAYLOAD_LIMIT: usize = 4096;

/// The progress sequence's OSC number: iTerm2's `OSC 9` is a notification and ConEmu's
/// `OSC 9 ; 4 ; state ; percent` a progress bar, told apart by the `4;`.
pub const PROGRESS_OSC: u32 = 9;

/// How many records are kept; the least recently updated goes first. The protocol asks
/// for at least 64 and allows 256.
pub const MAX_RECORDS: usize = 256;
/// `id`: total bytes, bytes per segment, levels.
pub const MAX_ID: usize = 128;
/// Bytes of one segment of an `id`.
pub const MAX_SEGMENT: usize = 32;
/// Levels of an `id`.
pub const MAX_DEPTH: usize = 8;
/// `app`, bytes.
pub const MAX_APP: usize = 32;
/// `title`, bytes decoded.
pub const MAX_TITLE: usize = 192;
/// `msg`, bytes decoded.
pub const MAX_MSG: usize = 2048;

/// A record's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// At rest, waiting for the user's next instruction.
    Idle,
    /// Working.
    Working,
    /// Cannot continue until the user acts.
    Blocked,
    /// Finished, with a result the user has not seen.
    Done,
    /// Failed and stopped.
    Error,
}

impl State {
    fn parse(value: &[u8]) -> Option<Self> {
        Some(match value {
            b"idle" => Self::Idle,
            b"working" => Self::Working,
            b"blocked" => Self::Blocked,
            b"done" => Self::Done,
            b"error" => Self::Error,
            _ => return None,
        })
    }

    /// The word the protocol uses for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Error => "error",
        }
    }

    /// The program is still there: it is not a result waiting to be seen.
    pub fn live(self) -> bool {
        matches!(self, Self::Idle | Self::Working | Self::Blocked)
    }
}

/// What a blocked program waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A permission to do something.
    Permission,
    /// An answer to a question.
    Question,
    /// A sign-in.
    Auth,
}

impl Kind {
    fn parse(value: &[u8]) -> Option<Self> {
        Some(match value {
            b"permission" => Self::Permission,
            b"question" => Self::Question,
            b"auth" => Self::Auth,
            _ => return None,
        })
    }

    /// The word the protocol uses for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Question => "question",
            Self::Auth => "auth",
        }
    }
}

/// What a report that sets a record says. The fields are validated: `app` is a
/// restricted name, `title` and `msg` are decoded text without control characters,
/// an empty one is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Set {
    /// The record's id; the root is the empty string.
    pub id: String,
    /// The state the record is put in.
    pub state: State,
    /// What a blocked program waits for.
    pub kind: Option<Kind>,
    /// Progress in percent, 0 to 100.
    pub progress: Option<u8>,
    /// The program's name: letters, digits and `_ . + -`, at most [`MAX_APP`] bytes.
    pub app: Option<String>,
    /// What the program calls the work.
    pub title: Option<String>,
    /// What a blocked program asks the user.
    pub msg: Option<String>,
}

impl Set {
    /// A report that sets `state` on `id` and nothing else.
    pub fn new(id: &str, state: State) -> Self {
        Self {
            id: id.to_owned(),
            state,
            kind: None,
            progress: None,
            app: None,
            title: None,
            msg: None,
        }
    }
}

/// A parsed report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    /// `OSC 7501 ; ?`: the program asks whether the terminal reads reports.
    Query,
    /// `state=clear`: the addressed record and its children go; no id is all.
    Clear {
        /// The record's id; the root is the empty string.
        id: String,
    },
    /// A record, replaced whole.
    Set(Set),
}

/// Reads the payload after `7501;`; `None` for what must be ignored. `decoded` is a
/// scratch buffer the caller keeps between reports.
pub fn parse(payload: &[u8], decoded: &mut Vec<u8>) -> Option<Report> {
    if payload.starts_with(b"?") {
        return Some(Report::Query);
    }
    let mut state: Option<&[u8]> = None;
    let mut id: Option<&[u8]> = None;
    let mut kind: Option<&[u8]> = None;
    let mut progress: Option<&[u8]> = None;
    let mut app: Option<&[u8]> = None;
    let mut title: Option<&[u8]> = None;
    let mut msg: Option<&[u8]> = None;
    for pair in payload.split(|&byte| byte == b':') {
        let Some(at) = pair.iter().position(|&byte| byte == b'=') else {
            continue;
        };
        let (key, rest) = pair.split_at(at);
        let value = rest.get(1..).unwrap_or_default();
        match key {
            b"state" => state = Some(value),
            b"id" => id = Some(value),
            b"kind" => kind = Some(value),
            b"progress" => progress = Some(value),
            b"app" => app = Some(value),
            b"title" => title = Some(value),
            b"msg" => msg = Some(value),
            _ => {}
        }
    }
    let state = state?;
    let id = match id {
        Some(value) => path(value)?,
        None => String::new(),
    };
    let kind = match kind {
        Some(value) => Some(Kind::parse(value)?),
        None => None,
    };
    let progress = match progress {
        Some(value) => Some(percent(value)?),
        None => None,
    };
    let app = match app {
        Some(value) if !(value.len() <= MAX_APP && value.iter().copied().all(name_byte)) => {
            return None;
        }
        // Every byte is ASCII by the check above.
        Some(value) if !value.is_empty() => String::from_utf8(value.to_vec()).ok(),
        _ => None,
    };
    // A text that is there must be valid, or the report drops: both are read before
    // `clear`, which takes neither.
    let mut read_text = |value: Option<&[u8]>, limit| match value {
        Some(value) => {
            text(value, limit, decoded)?;
            Some(Some(String::from_utf8_lossy(decoded).into_owned()))
        }
        None => Some(None),
    };
    let title = read_text(title, MAX_TITLE)?;
    let msg = read_text(msg, MAX_MSG)?;
    if state == b"clear" {
        return Some(Report::Clear { id });
    }
    Some(Report::Set(Set {
        id,
        state: State::parse(state)?,
        kind,
        progress,
        app,
        title: title.filter(|title| !title.is_empty()),
        msg: msg.filter(|msg| !msg.is_empty()),
    }))
}

/// `progress`: an integer from 0 to 100; `None` for anything else.
fn percent(value: &[u8]) -> Option<u8> {
    if !(1..=3).contains(&value.len()) || !value.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(value)
        .ok()?
        .parse::<u8>()
        .ok()
        .filter(|&number| number <= 100)
}

/// Reads the payload after `9;` as ConEmu's progress report and maps it onto the root
/// record: `0` clears it; `1` (a value), `3` (indeterminate) and `4` (paused, with or
/// without a value) are work; `2` (the red bar) is a failure. The value becomes the
/// record's `progress` when it is a percentage; one out of range does not drop the bar.
/// `None` for what is not a progress report: a notification's text, an unknown state, a
/// missing one.
pub fn progress(payload: &[u8]) -> Option<Report> {
    let mut fields = payload.split(|&byte| byte == b';');
    if fields.next()? != b"4" {
        return None;
    }
    let state = match fields.next()? {
        b"0" => {
            return Some(Report::Clear { id: String::new() });
        }
        b"1" | b"3" | b"4" => State::Working,
        b"2" => State::Error,
        _ => return None,
    };
    let mut set = Set::new("", state);
    set.progress = fields.next().and_then(percent);
    Some(Report::Set(set))
}

/// A byte of a restricted name (an `app`, an id's segment).
fn name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'+' | b'-')
}

/// A slash-separated id within the protocol's limits; the root is the empty string.
fn path(value: &[u8]) -> Option<String> {
    if value.len() > MAX_ID {
        return None;
    }
    let mut depth = 0;
    for segment in value.split(|&byte| byte == b'/') {
        depth += 1;
        if depth > MAX_DEPTH
            || segment.is_empty()
            || segment.len() > MAX_SEGMENT
            || !segment.iter().copied().all(name_byte)
        {
            return None;
        }
    }
    // Every byte is ASCII by the checks above.
    String::from_utf8(value.to_vec()).ok()
}

/// A base64 text within `limit` decoded bytes, valid UTF-8 and free of control
/// characters; `None` otherwise. The decoded bytes are left in `decoded`.
fn text(value: &[u8], limit: usize, decoded: &mut Vec<u8>) -> Option<()> {
    decoded.clear();
    base64_decode(value, decoded)?;
    if decoded.len() > limit {
        return None;
    }
    let text = std::str::from_utf8(decoded).ok()?;
    (!text.chars().any(char::is_control)).then_some(())
}

/// Reads standard base64, padding optional, no whitespace, into `out`; `None` for anything
/// else. The longest text this module reads is a couple of kilobytes, so there is no fast
/// path.
pub fn base64_decode(input: &[u8], out: &mut Vec<u8>) -> Option<()> {
    let body = match input {
        [rest @ .., b'=', b'='] => rest,
        [rest @ .., b'='] => rest,
        rest => rest,
    };
    let value = |byte: u8| -> Option<u32> {
        Some(u32::from(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    };
    let (chunks, remainder) = body.as_chunks::<4>();
    for chunk in chunks {
        let [a, b, c, d] = chunk.map(&value);
        let bits = (a? << 18) | (b? << 12) | (c? << 6) | d?;
        let [_, first, second, third] = bits.to_be_bytes();
        out.extend_from_slice(&[first, second, third]);
    }
    match remainder {
        [] => Some(()),
        [a, b] => {
            let bits = (value(*a)? << 18) | (value(*b)? << 12);
            let [_, first, _, _] = bits.to_be_bytes();
            out.push(first);
            Some(())
        }
        [a, b, c] => {
            let bits = (value(*a)? << 18) | (value(*b)? << 12) | (value(*c)? << 6);
            let [_, first, second, _] = bits.to_be_bytes();
            out.extend_from_slice(&[first, second]);
            Some(())
        }
        // A single leftover is not base64: six bits do not make a byte.
        _ => None,
    }
}

/// One record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The record's id; the root is the empty string.
    pub id: String,
    /// The state the last report put it in.
    pub state: State,
    /// What a blocked program waits for.
    pub kind: Option<Kind>,
    /// Progress in percent.
    pub progress: Option<u8>,
    /// The program's name as the last report gave it.
    pub app: Option<String>,
    /// What the program calls the work.
    pub title: Option<String>,
    /// What a blocked program asks.
    pub msg: Option<String>,
    /// The number of the last update ([`Records::clock`] at that moment); the least
    /// is evicted first.
    pub updated: u64,
    /// The number of the update that put the record in its present state: a report
    /// that repeats the state keeps it.
    pub entered: u64,
}

impl Record {
    /// The record a report sets, numbered as the caller says: one that reads a record back
    /// from where it was written down ([`Record::payload`]) knows the numbers it had.
    pub fn from_set(set: Set, updated: u64, entered: u64) -> Self {
        Self {
            id: set.id,
            state: set.state,
            kind: set.kind,
            progress: set.progress,
            app: set.app,
            title: set.title,
            msg: set.msg,
            updated,
            entered,
        }
    }

    /// The payload of the `OSC 7501` report that sets this record as it is, for [`parse`] to
    /// read back. It is written whole, as a report replaces a record whole.
    pub fn payload(&self) -> String {
        let mut text = format!("state={}", self.state.as_str());
        if !self.id.is_empty() {
            text.push_str(":id=");
            text.push_str(&self.id);
        }
        if let Some(kind) = self.kind {
            text.push_str(":kind=");
            text.push_str(kind.as_str());
        }
        if let Some(progress) = self.progress {
            text.push_str(&format!(":progress={progress}"));
        }
        if let Some(app) = &self.app {
            text.push_str(":app=");
            text.push_str(app);
        }
        for (key, value) in [("title", &self.title), ("msg", &self.msg)] {
            if let Some(value) = value {
                text.push(':');
                text.push_str(key);
                text.push('=');
                text.push_str(&base64_encode(value.as_bytes()));
            }
        }
        text
    }
}

/// Standard base64 with padding: how a text travels in a report, and in the note a
/// relay leaves for the one that takes its place.
pub fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|at| chunk.get(at).copied());
        let bits = (u32::from(a.unwrap_or(0)) << 16)
            | (u32::from(b.unwrap_or(0)) << 8)
            | u32::from(c.unwrap_or(0));
        let sextet = |shift: u32| {
            let index = usize::try_from((bits >> shift) & 63).unwrap_or(0);
            char::from(ALPHABET.get(index).copied().unwrap_or(b'A'))
        };
        out.push(sextet(18));
        out.push(sextet(12));
        out.push(if b.is_some() { sextet(6) } else { '=' });
        out.push(if c.is_some() { sextet(0) } else { '=' });
    }
    out
}

/// A terminal's records, by id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Records {
    records: BTreeMap<String, Record>,
    /// The update counter ([`Record::updated`]); only grows, a reset does not take it back.
    clock: u64,
    /// An `OSC 7501` report arrived: the program speaks the protocol and the progress
    /// sequence is no longer read ([`Self::apply_progress`]).
    native: bool,
    /// How many times a record **entered** `done` / `error`: counts that only grow.
    done: u64,
    failed: u64,
}

impl Records {
    /// Applies a report from `OSC 7501`; `true` if the records changed (a repeat of
    /// a report counts: its update number moved).
    pub fn apply(&mut self, report: Report) -> bool {
        if !matches!(report, Report::Query) {
            self.native = true;
        }
        self.apply_report(report)
    }

    /// Applies a report from `OSC 9 ; 4` ([`progress`]) unless the terminal has met
    /// `OSC 7501` since.
    pub fn apply_progress(&mut self, report: Report) -> bool {
        !self.native && self.apply_report(report)
    }

    fn apply_report(&mut self, report: Report) -> bool {
        match report {
            Report::Query => false,
            Report::Clear { id } => self.clear(&id),
            Report::Set(set) => {
                self.clock = self.clock.saturating_add(1);
                let entered = match self.records.get(&set.id) {
                    Some(record) if record.state == set.state => record.entered,
                    _ => {
                        match set.state {
                            State::Done => self.done = self.done.saturating_add(1),
                            State::Error => self.failed = self.failed.saturating_add(1),
                            State::Idle | State::Working | State::Blocked => {}
                        }
                        self.clock
                    }
                };
                self.records.insert(
                    set.id.clone(),
                    Record {
                        id: set.id,
                        state: set.state,
                        kind: set.kind,
                        progress: set.progress,
                        app: set.app,
                        title: set.title,
                        msg: set.msg,
                        updated: self.clock,
                        entered,
                    },
                );
                self.evict();
                true
            }
        }
    }

    /// A new shell prompt began or a command ended: what was running there is over.
    /// Idle, working and blocked records go; `done` and `error` stay, they are results
    /// nobody has seen. `true` if anything went.
    pub fn prompt(&mut self) -> bool {
        let before = self.records.len();
        self.records.retain(|_, record| !record.state.live());
        self.records.len() != before
    }

    /// The terminal was reset (`RIS`): every record goes, and the progress sequence is
    /// read again. The update counter does not go back. `true` if anything went.
    pub fn reset(&mut self) -> bool {
        self.native = false;
        let any = !self.records.is_empty();
        self.records.clear();
        any
    }

    /// What the terminal knows of the records is not known any more (a screen that did not read
    /// the stream between): every record goes, and the progress sequence is not read again, since
    /// the program that said it speaks the other one still. `true` if anything went.
    pub fn forget(&mut self) -> bool {
        let any = !self.records.is_empty();
        self.records.clear();
        any
    }

    /// `state=clear`: the record and its children (`build` takes `build/test`), or all
    /// of them for the empty id.
    fn clear(&mut self, id: &str) -> bool {
        let before = self.records.len();
        if id.is_empty() {
            self.records.clear();
        } else {
            self.records.retain(|key, _| {
                key != id
                    && !key
                        .strip_prefix(id)
                        .is_some_and(|rest| rest.starts_with('/'))
            });
        }
        self.records.len() != before
    }

    fn evict(&mut self) {
        while self.records.len() > MAX_RECORDS {
            let Some(oldest) = self
                .records
                .values()
                .min_by_key(|record| record.updated)
                .map(|record| record.id.clone())
            else {
                return;
            };
            self.records.remove(&oldest);
        }
    }

    /// The record of `id`.
    pub fn get(&self, id: &str) -> Option<&Record> {
        self.records.get(id)
    }

    /// The records in id order (the root first).
    pub fn iter(&self) -> impl Iterator<Item = &Record> {
        self.records.values()
    }

    /// How many records there are.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether there is none.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The number of the last update; it moves whenever a report set a record.
    pub fn clock(&self) -> u64 {
        self.clock
    }

    /// Whether an `OSC 7501` report has arrived since the terminal began or was reset, which
    /// is when the progress sequence stops standing in for the root record.
    pub fn native(&self) -> bool {
        self.native
    }

    /// Puts `record` back as it was written down, numbers and all (an update it carries
    /// moves the clock past it). For a reader that carries records from one screen to the
    /// next; a report goes through [`Records::apply`].
    pub fn insert(&mut self, record: Record) {
        self.clock = self.clock.max(record.updated);
        self.records.insert(record.id.clone(), record);
        self.evict();
    }

    /// Puts the counters back as they were written down: the update counter (never lower
    /// than the records put back need), whether a program has reported, and how many times a
    /// record entered `done` and `error`.
    pub fn restore(&mut self, clock: u64, native: bool, done: u64, failed: u64) {
        self.clock = self.clock.max(clock);
        self.native = native;
        self.done = done;
        self.failed = failed;
    }

    /// How many times a record entered `done`.
    pub fn done(&self) -> u64 {
        self.done
    }

    /// How many times a record entered `error`.
    pub fn failed(&self) -> u64 {
        self.failed
    }

    /// The name the record of `id` answers to: its own `app`, else the nearest ancestor's
    /// that has one (`a/b/c` asks `a/b`, `a`, then the root).
    pub fn effective_app(&self, id: &str) -> Option<&str> {
        let mut at = id;
        loop {
            if let Some(app) = self
                .records
                .get(at)
                .and_then(|record| record.app.as_deref())
            {
                return Some(app);
            }
            if at.is_empty() {
                return None;
            }
            at = at.rfind('/').map_or("", |cut| at.get(..cut).unwrap_or(""));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(body: &str) -> Option<Report> {
        parse(body.as_bytes(), &mut Vec::new())
    }

    fn set(id: &str, state: State) -> Report {
        Report::Set(Set::new(id, state))
    }

    fn named(id: &str, state: State, app: &str) -> Report {
        let mut set = Set::new(id, state);
        set.app = Some(app.to_owned());
        Report::Set(set)
    }

    fn state_of(records: &Records, id: &str) -> Option<State> {
        records.get(id).map(|record| record.state)
    }

    #[test]
    fn the_query_is_a_question_mark() {
        assert_eq!(read("?"), Some(Report::Query));
        assert_eq!(read("?junk"), Some(Report::Query));
    }

    #[test]
    fn a_report_needs_a_state_and_the_root_has_no_id() {
        assert_eq!(read("state=working"), Some(set("", State::Working)));
        assert_eq!(read("app=cargo"), None, "no state");
        assert_eq!(read("state=sleeping"), None, "an unknown state drops it");
        assert_eq!(read(""), None);
    }

    #[test]
    fn unknown_keys_and_pairs_without_a_value_are_skipped() {
        assert_eq!(
            read("state=idle:future=1:junk:app=claude-code"),
            Some(named("", State::Idle, "claude-code"))
        );
        assert_eq!(read("state=idle:future=1:junk"), Some(set("", State::Idle)));
    }

    #[test]
    fn the_last_of_a_repeated_key_wins() {
        assert_eq!(read("state=idle:state=done"), Some(set("", State::Done)));
    }

    #[test]
    fn an_id_is_a_bounded_path() {
        assert_eq!(
            read("state=working:id=build/test"),
            Some(set("build/test", State::Working))
        );
        assert_eq!(read("state=working:id=a//b"), None, "an empty segment");
        assert_eq!(read("state=working:id=/a"), None);
        assert_eq!(read("state=working:id=a/"), None);
        assert_eq!(read("state=working:id=a b"), None, "outside the charset");
        let deep = ["a"; MAX_DEPTH + 1].join("/");
        assert_eq!(read(&format!("state=working:id={deep}")), None, "9 levels");
        let fine = ["a"; MAX_DEPTH].join("/");
        assert!(
            read(&format!("state=working:id={fine}")).is_some(),
            "8 levels"
        );
        let long = "x".repeat(MAX_SEGMENT + 1);
        assert_eq!(read(&format!("state=working:id={long}")), None);
        let wide = vec!["x".repeat(MAX_SEGMENT); 5].join("/");
        assert_eq!(
            read(&format!("state=working:id={wide}")),
            None,
            "over 128 bytes"
        );
    }

    #[test]
    fn the_app_is_read_whole_and_an_empty_one_is_none() {
        assert_eq!(
            read("state=working:app=Claude.Code_2+x"),
            Some(named("", State::Working, "Claude.Code_2+x"))
        );
        assert_eq!(read("state=working:app="), Some(set("", State::Working)));
        let longest = "a".repeat(MAX_APP);
        assert_eq!(
            read(&format!("state=working:app={longest}")),
            Some(named("", State::Working, &longest))
        );
        assert_eq!(read("state=working:app=a b"), None, "outside the charset");
        assert_eq!(read("state=working:app=a/b"), None, "no path");
    }

    #[test]
    fn kind_and_progress_are_kept_and_checked() {
        let Some(Report::Set(blocked)) = read("state=blocked:kind=permission:progress=40") else {
            panic!("a report");
        };
        assert_eq!(blocked.kind, Some(Kind::Permission));
        assert_eq!(blocked.progress, Some(40));
        assert_eq!(read("state=blocked:kind=nap"), None);
        assert_eq!(read("state=working:progress=101"), None);
        assert_eq!(read("state=working:progress=-1"), None);
        assert_eq!(read("state=working:progress=x"), None);
        assert_eq!(read("state=working:progress="), None);
        assert_eq!(
            read("state=working:progress=0").map(|report| matches!(
                report,
                Report::Set(Set {
                    progress: Some(0),
                    ..
                })
            )),
            Some(true)
        );
        let app = "a".repeat(MAX_APP + 1);
        assert_eq!(read(&format!("state=idle:app={app}")), None);
    }

    #[test]
    fn free_text_is_base64_without_control_characters() {
        // "hi there" / "a\nb" / invalid UTF-8 (0xff).
        assert!(read("state=blocked:msg=aGkgdGhlcmU=").is_some());
        assert_eq!(read("state=blocked:msg=YQpi"), None, "a newline");
        assert_eq!(read("state=blocked:msg=/w=="), None, "not UTF-8");
        assert_eq!(read("state=blocked:msg=!!!!"), None, "not base64");
        assert_eq!(read("state=blocked:msg=A"), None, "a single leftover");
        assert!(read("state=idle:title=QQ==").is_some(), "one byte is fine");
        assert!(read("state=idle:title=QQ").is_some(), "padding is optional");
        let big = "QUFB".repeat(MAX_MSG / 3 + 2);
        assert_eq!(
            read(&format!("state=idle:msg={big}")),
            None,
            "over 2048 decoded"
        );
        let Some(Report::Set(report)) = read("state=blocked:msg=QWxsb3cgZWRpdD8=") else {
            panic!("a report");
        };
        assert_eq!(report.msg.as_deref(), Some("Allow edit?"));
        // A bad text drops a `clear` too: both texts are read before it.
        assert_eq!(read("state=clear:msg=!!!!"), None);
    }

    #[test]
    fn base64_decodes_every_length_and_refuses_the_rest() {
        let decode = |text: &str| {
            let mut out = Vec::new();
            base64_decode(text.as_bytes(), &mut out).map(|()| out)
        };
        assert_eq!(decode(""), Some(Vec::new()));
        assert_eq!(decode("TQ=="), Some(b"M".to_vec()));
        assert_eq!(decode("TWE="), Some(b"Ma".to_vec()));
        assert_eq!(decode("TWFu"), Some(b"Man".to_vec()));
        assert_eq!(decode("TWFuTQ=="), Some(b"ManM".to_vec()));
        assert_eq!(decode("+/+/"), Some(vec![0xfb, 0xff, 0xbf]));
        assert_eq!(decode("TW Fu"), None, "whitespace");
        assert_eq!(decode("TWF-"), None, "the url alphabet");
        assert_eq!(decode("T"), None);
    }

    #[test]
    fn the_progress_sequence_maps_onto_the_root_record() {
        let root = |state, progress| {
            let mut set = Set::new("", state);
            set.progress = progress;
            Some(Report::Set(set))
        };
        assert_eq!(progress(b"4;1;50"), root(State::Working, Some(50)));
        assert_eq!(
            progress(b"4;3"),
            root(State::Working, None),
            "indeterminate"
        );
        assert_eq!(
            progress(b"4;4;30"),
            root(State::Working, Some(30)),
            "paused is not over"
        );
        assert_eq!(
            progress(b"4;2;80"),
            root(State::Error, Some(80)),
            "the red bar"
        );
        assert_eq!(
            progress(b"4;1;150"),
            root(State::Working, None),
            "a value out of range does not drop the bar"
        );
        assert_eq!(progress(b"4;1"), root(State::Working, None));
        assert_eq!(progress(b"4;0"), Some(Report::Clear { id: String::new() }));
        assert_eq!(progress(b"4"), None, "no state");
        assert_eq!(progress(b"4;9"), None, "an unknown state");
        assert_eq!(progress(b"build finished"), None, "a notification's text");
        assert_eq!(progress(b"40;1"), None, "not the `4` field");
    }

    #[test]
    fn the_progress_sequence_stands_in_only_until_a_program_reports() {
        let mut records = Records::default();
        let work = progress(b"4;1;10").expect("a report");
        assert!(records.apply_progress(work.clone()));
        assert_eq!(state_of(&records, ""), Some(State::Working));
        assert_eq!(records.get("").and_then(|record| record.progress), Some(10));
        assert!(records.apply_progress(progress(b"4;0").expect("a report")));
        assert!(records.is_empty(), "the bar was hidden");
        records.apply(Report::Query);
        assert!(
            records.apply_progress(work.clone()),
            "a question is no report"
        );
        records.apply(set("", State::Idle));
        assert!(
            !records.apply_progress(work.clone()),
            "the program speaks for itself"
        );
        assert_eq!(state_of(&records, ""), Some(State::Idle));
        // A reset brings the stand-in back.
        records.reset();
        assert!(records.apply_progress(work));
    }

    #[test]
    fn a_report_replaces_its_record_whole() {
        let mut records = Records::default();
        let mut first = Set::new("", State::Working);
        first.app = Some("claude".into());
        first.title = Some("Refactor".into());
        first.progress = Some(40);
        records.apply(Report::Set(first));
        // A report that names nothing leaves nothing: the record is what it said.
        records.apply(set("", State::Working));
        let record = records.get("").expect("a record");
        assert_eq!(
            (&record.app, &record.title, record.progress),
            (&None, &None, None)
        );
        // A text is not carried out of the state it was said in either.
        let mut ask = Set::new("", State::Blocked);
        ask.msg = Some("Allow edit?".into());
        ask.kind = Some(Kind::Permission);
        records.apply(Report::Set(ask));
        let record = records.get("").expect("a record");
        assert_eq!(record.msg.as_deref(), Some("Allow edit?"));
        assert_eq!(record.kind, Some(Kind::Permission));
        records.apply(set("", State::Working));
        let record = records.get("").expect("a record");
        assert_eq!((&record.msg, record.kind), (&None, None));
    }

    #[test]
    fn a_repeated_state_keeps_when_it_was_entered() {
        let mut records = Records::default();
        records.apply(set("", State::Working));
        let entered = records.get("").expect("a record").entered;
        records.apply(set("", State::Working));
        let record = records.get("").expect("a record");
        assert_eq!(record.entered, entered, "a progress update keeps the clock");
        assert!(record.updated > entered, "but it is an update");
        records.apply(set("", State::Blocked));
        records.apply(set("", State::Working));
        let record = records.get("").expect("a record");
        assert_eq!(record.entered, record.updated, "a new stretch of work");
        assert!(record.entered > entered);
        assert_eq!(records.clock(), record.updated);
    }

    #[test]
    fn clear_takes_the_record_and_its_children() {
        let mut records = Records::default();
        for (id, state) in [
            ("", State::Working),
            ("build", State::Working),
            ("build/test", State::Blocked),
            ("builder", State::Working),
        ] {
            records.apply(set(id, state));
        }
        assert!(records.apply(Report::Clear { id: "build".into() }));
        assert!(records.get("").is_some());
        assert!(records.get("builder").is_some(), "a prefix is not a parent");
        assert!(records.get("build").is_none());
        assert!(records.get("build/test").is_none());
        assert!(records.apply(Report::Clear { id: String::new() }));
        assert!(records.is_empty());
        assert!(
            !records.apply(Report::Clear { id: String::new() }),
            "nothing to clear"
        );
    }

    #[test]
    fn a_prompt_ends_what_was_running_and_keeps_the_results() {
        let mut records = Records::default();
        records.apply(set("a", State::Working));
        records.apply(set("b", State::Blocked));
        records.apply(set("c", State::Idle));
        records.apply(set("d", State::Done));
        records.apply(set("e", State::Error));
        assert!(records.prompt());
        assert_eq!(records.len(), 2);
        assert!(!records.prompt(), "nothing left to end");
    }

    #[test]
    fn a_reset_takes_everything_but_not_the_count() {
        let mut records = Records::default();
        records.apply(set("a", State::Done));
        records.apply(set("b", State::Working));
        let clock = records.clock();
        assert!(records.reset());
        assert!(records.is_empty());
        assert!(!records.reset(), "nothing to take");
        assert_eq!(records.clock(), clock);
        records.apply(set("", State::Working));
        assert!(records.clock() > clock);
    }

    #[test]
    fn done_and_error_are_counted_once_each_time_they_are_entered() {
        let mut records = Records::default();
        records.apply(set("", State::Done));
        records.apply(set("", State::Done));
        assert_eq!(
            (records.done(), records.failed()),
            (1, 0),
            "a repeat is not an end"
        );
        records.apply(set("", State::Working));
        records.apply(set("", State::Error));
        records.apply(set("", State::Done));
        assert_eq!((records.done(), records.failed()), (2, 1));
    }

    #[test]
    fn the_oldest_update_is_evicted_past_the_cap() {
        let mut records = Records::default();
        for index in 0..=MAX_RECORDS {
            records.apply(set(&format!("r{index}"), State::Working));
        }
        assert_eq!(records.len(), MAX_RECORDS);
        assert!(records.get("r0").is_none());
        assert!(records.get(&format!("r{MAX_RECORDS}")).is_some());
        // An update is what keeps a record: touch the oldest and another goes.
        records.apply(set("r1", State::Working));
        records.apply(set("new", State::Working));
        assert!(records.get("r1").is_some());
        assert!(records.get("r2").is_none());
    }

    #[test]
    fn the_reports_of_a_title_and_a_question_are_read_as_bateri_reads_them() {
        // "Refactor" / "Allow edit?" / "Next".
        let mut records = Records::default();
        let report = |body: &str| read(body).expect("a report");
        records.apply(report("state=working:title=UmVmYWN0b3I="));
        let record = records.get("").expect("a record");
        assert_eq!(
            (record.state, record.title.as_deref()),
            (State::Working, Some("Refactor"))
        );
        records.apply(report("state=blocked:msg=QWxsb3cgZWRpdD8="));
        let record = records.get("").expect("a record");
        assert_eq!(record.state, State::Blocked);
        assert_eq!(record.msg.as_deref(), Some("Allow edit?"));
        assert_eq!(record.title, None, "a report replaces its record whole");
        records.apply(report("state=working:msg=QWxsb3cgZWRpdD8="));
        assert_eq!(
            records.get("").and_then(|record| record.msg.as_deref()),
            Some("Allow edit?"),
            "what the report said is kept; showing it only while blocked is the presenter's"
        );
        records.apply(report("state=idle:title=TmV4dA=="));
        assert_eq!(
            records.get("").and_then(|record| record.title.as_deref()),
            Some("Next")
        );
        records.apply(report("state=blocked:id=sub"));
        assert_eq!(state_of(&records, "sub"), Some(State::Blocked));
        records.apply(report("state=clear"));
        assert!(records.is_empty());
    }

    #[test]
    fn a_record_written_down_reads_back_as_it_was() {
        let mut set = Set::new("build/test", State::Blocked);
        set.kind = Some(Kind::Auth);
        set.progress = Some(7);
        set.app = Some("claude-code".into());
        set.title = Some("T\u{e9}st \u{20ac}".into());
        set.msg = Some("Allow it? ".into());
        let record = Record::from_set(set.clone(), 9, 4);
        let Some(Report::Set(back)) = read(&record.payload()) else {
            panic!("a report: {}", record.payload());
        };
        assert_eq!(back, set);
        let plain = Record::from_set(Set::new("", State::Idle), 1, 1);
        assert_eq!(plain.payload(), "state=idle");
        // Every length of text survives the encoder.
        for length in 0..8 {
            let mut set = Set::new("", State::Idle);
            set.title = Some("x".repeat(length)).filter(|title| !title.is_empty());
            let record = Record::from_set(set.clone(), 1, 1);
            assert_eq!(read(&record.payload()), Some(Report::Set(set)));
        }
    }

    #[test]
    fn records_put_back_keep_their_numbers_and_the_counters_they_were_written_with() {
        let mut records = Records::default();
        records.apply(set("a", State::Working));
        records.apply(set("a", State::Working));
        records.apply(set("b", State::Done));
        let mut back = Records::default();
        for record in records.iter() {
            back.insert(record.clone());
        }
        back.restore(
            records.clock(),
            records.native(),
            records.done(),
            records.failed(),
        );
        assert_eq!(back, records);
        back.apply(set("a", State::Working));
        assert_eq!(
            back.get("a").map(|record| record.updated),
            Some(records.clock() + 1)
        );
    }

    #[test]
    fn a_record_answers_to_its_own_app_else_the_nearest_ancestors() {
        let mut records = Records::default();
        assert_eq!(records.effective_app("a"), None, "nothing reported");
        records.apply(named("", State::Idle, "root"));
        records.apply(set("a", State::Working));
        records.apply(named("a/b", State::Working, "mid"));
        records.apply(set("a/b/c", State::Working));
        records.apply(named("x/y", State::Working, "orphan"));
        assert_eq!(records.effective_app("a/b/c"), Some("mid"));
        assert_eq!(records.effective_app("a/b"), Some("mid"));
        assert_eq!(records.effective_app("a"), Some("root"));
        assert_eq!(records.effective_app(""), Some("root"));
        assert_eq!(
            records.effective_app("x/y"),
            Some("orphan"),
            "its own name first"
        );
        assert_eq!(
            records.effective_app("x/y/z"),
            Some("orphan"),
            "a record that is not there still has a parent"
        );
        records.apply(Report::Clear { id: String::new() });
        assert_eq!(records.effective_app("a/b/c"), None);
    }
}
