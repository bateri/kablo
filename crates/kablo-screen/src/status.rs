//! What the stream says of the program running in the terminal: the records it keeps with
//! `OSC 7501` (and `OSC 9 ; 4` before it speaks that), the bell, the notifications it asks
//! for, and whether a command is running.
//!
//! **The screen reads no clock.** A record carries the number of the update that made it
//! ([`kablo_proto::program_status::Record::updated`]) and the counters only grow, so whoever
//! looks at the screen stamps the time of what it sees change; [`Status::changes`] moves when
//! anything below does.
//!
//! **A notification is a bounded text, not a cleaned one.** Its limits and what makes it one
//! are the terminal's (an `OSC 9` whose first field is a number is a command of ConEmu's, an
//! `OSC 777` is one only with `notify`); stripping the characters that make text read as
//! something else is the job of whatever shows it.
//!
//! **Known and unknown.** A screen that has read the stream from its start knows the records.
//! One that took the place of another from the part of the stream the ring still held does
//! not know what was reported before, and says so ([`Status::known`]) until a program
//! reports again; it is not an empty list. What a relay leaves for the one that takes its
//! place carries the answer along ([`Status::write`]).
//!
//! **The tail replays the marks and must not count them twice.** An image and the marks left
//! to the next relay tell the shell's marks again; this state is never in an image (a client
//! fed one would act on a notification again) and the screen puts it back after it rebuilds
//! itself from one.

use kablo_proto::program_status::{self, Record, Records, Report, STATUS_PAYLOAD_LIMIT};

/// The upper bound of the `ESC ] 777 ;` payload, in bytes, and of `ESC ] 9 ;`'s, whose arm
/// also reads ConEmu's progress bar. A notification is a line or two, far below it; past it
/// the sequence says nothing.
const NOTICE_PAYLOAD_LIMIT: usize = 1024;

/// A notification's title and body, in bytes.
const MAX_TITLE: usize = 256;
const MAX_BODY: usize = 1024;

/// The most a note of this state to the next relay reads of one sequence.
const CARRY_LIMIT: usize = 8 * 1024;

/// A name no terminal's sequence has, the first field of what is written for the next relay.
pub(crate) const CARRY: &[u8] = b"kablo";

/// `OSC 133`'s fields that name the shell: bateri's local shell tags its prompt and command
/// end with a block, its remote shell tags every mark with its own identity.
const BLOCK_FIELD: &[u8] = b"bt_block=";
const REMOTE_FIELD: &[u8] = b"bt_remote=";

/// A notification a program asked for (`OSC 9`, `OSC 777`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// `OSC 777`'s title; `OSC 9` has none.
    pub title: Option<String>,
    /// What it says.
    pub body: String,
}

/// What the stream says of the program running in the terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    records: Records,
    /// Whether the records are what the stream said; see the module's note.
    known: bool,
    bells: u64,
    notices: u64,
    notice: Option<Notice>,
    /// A command started (`OSC 133 ; C`) and has not ended.
    running: bool,
    ended: u64,
    exit: Option<i32>,
    /// A shell that tags its marks with a block has been heard: marks that are not tagged are
    /// another shell's (one behind ssh).
    ours: bool,
    changes: u64,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            records: Records::default(),
            known: true,
            bells: 0,
            notices: 0,
            notice: None,
            running: false,
            ended: 0,
            exit: None,
            ours: false,
            changes: 0,
        }
    }
}

impl Status {
    /// The records the program keeps, by id.
    pub fn records(&self) -> &Records {
        &self.records
    }

    /// Whether the records are known: `false` for a screen that took the place of another
    /// without being told what was reported before, until a program reports.
    pub fn known(&self) -> bool {
        self.known
    }

    /// How many times the terminal rang (a `BEL` that ends no sequence).
    pub fn bells(&self) -> u64 {
        self.bells
    }

    /// How many notifications programs asked for.
    pub fn notices(&self) -> u64 {
        self.notices
    }

    /// The last notification asked for.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// Whether a command is running: the shell said it started and has not said it ended.
    pub fn running(&self) -> bool {
        self.running
    }

    /// How many commands ended.
    pub fn ended(&self) -> u64 {
        self.ended
    }

    /// The exit code the last ended command reported, when it did.
    pub fn exit(&self) -> Option<i32> {
        self.exit
    }

    /// A number that moves whenever anything above does (and whenever what is known of it
    /// changes). Equal numbers of one screen are equal states.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    fn changed(&mut self) {
        self.changes = self.changes.wrapping_add(1);
    }

    /// An `OSC 7501` report; `rest` is the payload after the number.
    pub(crate) fn report(&mut self, rest: &[u8]) {
        if rest.len() > STATUS_PAYLOAD_LIMIT {
            return;
        }
        match program_status::parse(rest, &mut Vec::new()) {
            None | Some(Report::Query) => {}
            Some(report) => {
                self.records.apply(report);
                self.known = true;
                self.changed();
            }
        }
    }

    /// An `OSC 9`; `rest` is the payload after the number: ConEmu's progress bar, which
    /// stands in for the root record, or iTerm2's notification.
    pub(crate) fn nine(&mut self, rest: &[u8]) {
        if rest.len() > NOTICE_PAYLOAD_LIMIT {
            return;
        }
        if let Some(report) = program_status::progress(rest) {
            if !self.records.native() {
                self.records.apply_progress(report);
                self.known = true;
                self.changed();
            }
        } else if let Some(notice) = osc9(rest) {
            self.notify(notice);
        }
    }

    /// An `OSC 777`; `rest` is the payload after the number.
    pub(crate) fn rxvt(&mut self, rest: &[u8]) {
        if rest.len() > NOTICE_PAYLOAD_LIMIT {
            return;
        }
        if let Some(notice) = osc777(rest) {
            self.notify(notice);
        }
    }

    fn notify(&mut self, notice: Notice) {
        self.notices = self.notices.wrapping_add(1);
        self.notice = Some(notice);
        self.changed();
    }

    /// A `BEL` the parser executes.
    pub(crate) fn bell(&mut self) {
        self.bells = self.bells.wrapping_add(1);
        self.changed();
    }

    /// A full reset: what the program told the terminal is gone, and so is the doubt about
    /// it. The shell's state is the shell's and stays.
    pub(crate) fn reset(&mut self) {
        let emptied = self.records.reset();
        if emptied || !self.known {
            self.known = true;
            self.changed();
        }
    }

    /// The screen does not know what was reported before: what it kept of it is not kept, since
    /// the part of the stream it did not read may have taken any of it away, and the report
    /// that makes the records known again is not to bring those back with it. The counters go on.
    pub(crate) fn forget(&mut self) {
        let emptied = self.records.forget();
        if self.known || emptied {
            self.known = false;
            self.changed();
        }
    }

    /// An `OSC 133` mark; `payload` is the whole of it, number included.
    ///
    /// A command that starts is running until a mark says it ended. A prompt and the end of a
    /// command end what programs told the terminal ([`Records::prompt`]) — the end of a
    /// command that never said it ended too, which is what a prompt after it is. The marks of
    /// the shell behind ssh (tagged with `bt_remote=`) are not those of the command this
    /// terminal started, and once a shell that tags its marks with a block has been heard,
    /// a prompt or an end without one is another shell's.
    pub(crate) fn mark(&mut self, payload: &[u8]) {
        let mut fields = payload.split(|&byte| byte == b';').skip(1);
        let Some(letter) = fields.next() else {
            return;
        };
        let (mut tagged, mut remote, mut code) = (false, false, None);
        for (index, field) in fields.enumerate() {
            if field.starts_with(REMOTE_FIELD) {
                remote = true;
            } else if field.starts_with(BLOCK_FIELD) {
                tagged = true;
            } else if index == 0 {
                code = std::str::from_utf8(field)
                    .ok()
                    .and_then(|text| text.parse().ok());
            }
        }
        if remote {
            return;
        }
        if tagged && !self.ours {
            self.ours = true;
            self.changed();
        }
        let ours = tagged || !self.ours;
        match letter {
            b"C" => {
                if !self.running {
                    self.running = true;
                    self.changed();
                }
            }
            // The end of a command that was not running is no end of a command: a shell that
            // says it at every prompt (the first one, and one after an empty line) ends none.
            b"D" if ours => {
                if self.running {
                    self.running = false;
                    self.ended = self.ended.wrapping_add(1);
                    self.exit = code;
                    self.changed();
                }
                if self.records.prompt() {
                    self.changed();
                }
            }
            b"A" if ours => {
                if self.running {
                    self.running = false;
                    self.ended = self.ended.wrapping_add(1);
                    self.exit = None;
                    self.changed();
                }
                if self.records.prompt() {
                    self.changed();
                }
            }
            _ => {}
        }
    }

    /// Writes what the next relay is told, as sequences it takes for no terminal's: the
    /// records, then the rest. Told after the marks of a shell, which come first and which an
    /// old relay reads while it passes over these.
    pub(crate) fn write(&self, out: &mut Vec<u8>) {
        let mut records: Vec<&Record> = self.records.iter().collect();
        records.sort_by_key(|record| record.updated);
        for record in records {
            sequence(
                out,
                &[
                    b"r",
                    record.updated.to_string().as_bytes(),
                    record.entered.to_string().as_bytes(),
                    record.payload().as_bytes(),
                ],
            );
        }
        let mut state = format!(
            "known={};native={};clock={};done={};failed={};bells={};notices={};ended={};exit={};running={};ours={}",
            u8::from(self.known),
            u8::from(self.records.native()),
            self.records.clock(),
            self.records.done(),
            self.records.failed(),
            self.bells,
            self.notices,
            self.ended,
            self.exit.map(|code| code.to_string()).unwrap_or_default(),
            u8::from(self.running),
            u8::from(self.ours),
        );
        if let Some(notice) = &self.notice {
            if let Some(title) = &notice.title {
                state.push_str(";ntitle=");
                state.push_str(&program_status::base64_encode(title.as_bytes()));
            }
            state.push_str(";nbody=");
            state.push_str(&program_status::base64_encode(notice.body.as_bytes()));
        }
        sequence(out, &[b"s", state.as_bytes()]);
    }

    /// One sequence [`Status::write`] wrote, read back; `rest` is what follows `kablo;`. What
    /// does not read is left out, and what a later version adds is skipped.
    pub(crate) fn carry(&mut self, rest: &[u8]) {
        if rest.len() > CARRY_LIMIT {
            return;
        }
        let mut parts = rest.splitn(2, |&byte| byte == b';');
        match (parts.next(), parts.next()) {
            (Some(b"r"), Some(record)) => self.carry_record(record),
            (Some(b"s"), Some(state)) => self.carry_state(state),
            _ => {}
        }
    }

    fn carry_record(&mut self, rest: &[u8]) {
        let mut fields = rest.splitn(3, |&byte| byte == b';');
        let number = |field: Option<&[u8]>| -> Option<u64> {
            std::str::from_utf8(field?).ok()?.parse().ok()
        };
        let (Some(updated), Some(entered), Some(payload)) =
            (number(fields.next()), number(fields.next()), fields.next())
        else {
            return;
        };
        if let Some(Report::Set(set)) = program_status::parse(payload, &mut Vec::new()) {
            self.records.insert(Record::from_set(set, updated, entered));
        }
    }

    fn carry_state(&mut self, rest: &[u8]) {
        let (mut clock, mut native, mut done, mut failed) = (0, false, 0, 0);
        let (mut ntitle, mut nbody) = (None, None);
        for field in rest.split(|&byte| byte == b';') {
            let Some(at) = field.iter().position(|&byte| byte == b'=') else {
                continue;
            };
            let (key, value) = field.split_at(at);
            let value = value.get(1..).unwrap_or_default();
            let text = std::str::from_utf8(value).unwrap_or_default();
            let flag = text == "1";
            match key {
                b"known" => self.known = flag,
                b"native" => native = flag,
                b"clock" => clock = text.parse().unwrap_or(0),
                b"done" => done = text.parse().unwrap_or(0),
                b"failed" => failed = text.parse().unwrap_or(0),
                b"bells" => self.bells = text.parse().unwrap_or(0),
                b"notices" => self.notices = text.parse().unwrap_or(0),
                b"ended" => self.ended = text.parse().unwrap_or(0),
                b"exit" => self.exit = text.parse().ok(),
                b"running" => self.running = flag,
                b"ours" => self.ours = flag,
                b"ntitle" => ntitle = Some(value),
                b"nbody" => nbody = Some(value),
                _ => {}
            }
        }
        self.records.restore(clock, native, done, failed);
        self.notice = nbody.and_then(|body| {
            Some(Notice {
                title: ntitle.and_then(decode_text),
                body: decode_text(body)?,
            })
        });
        self.changed();
    }

    /// Makes `changes` say that something changed since a screen that had `before` was
    /// replaced by this one.
    pub(crate) fn follow(&mut self, before: u64) {
        self.changes = self.changes.max(before).wrapping_add(1);
    }
}

/// A sequence of the fields [`Status::carry`] reads.
fn sequence(out: &mut Vec<u8>, fields: &[&[u8]]) {
    out.extend_from_slice(b"\x1b]");
    out.extend_from_slice(CARRY);
    for field in fields {
        out.push(b';');
        out.extend_from_slice(field);
    }
    out.push(0x07);
}

fn decode_text(encoded: &[u8]) -> Option<String> {
    let mut bytes = Vec::new();
    program_status::base64_decode(encoded, &mut bytes)?;
    String::from_utf8(bytes).ok()
}

/// `OSC 9 ; text`: iTerm2's notification, unless the payload is one of ConEmu's commands (a
/// number and a `;`, or only a number).
fn osc9(payload: &[u8]) -> Option<Notice> {
    let digits = payload
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits > 0 && matches!(payload.get(digits), None | Some(b';')) {
        return None;
    }
    let body = text(payload, MAX_BODY)?;
    Some(Notice { title: None, body })
}

/// `OSC 777 ; notify ; title ; body`: urxvt's notification. Its other commands are not ours.
/// The body is everything after the title, `;` included.
fn osc777(payload: &[u8]) -> Option<Notice> {
    let mut fields = payload.splitn(3, |&byte| byte == b';');
    if fields.next()? != b"notify" {
        return None;
    }
    let title = fields.next().and_then(|title| text(title, MAX_TITLE));
    let body = fields.next().and_then(|body| text(body, MAX_BODY));
    match (title, body) {
        (None, None) => None,
        (title, Some(body)) => Some(Notice { title, body }),
        (Some(title), None) => Some(Notice {
            title: None,
            body: title,
        }),
    }
}

/// `bytes` as UTF-8 (a broken byte becomes U+FFFD), trimmed and cut to `limit` bytes at a
/// character boundary; `None` when nothing is left.
fn text(bytes: &[u8], limit: usize) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let text = text.get(..end).unwrap_or_default().trim_end();
    (!text.is_empty()).then(|| text.to_owned())
}
