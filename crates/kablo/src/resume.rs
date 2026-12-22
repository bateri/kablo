//! The Program Resume Protocol (`OSC 7577`): a program says how it is to be brought back, and
//! kablo keeps that with a kept terminal.
//!
//! A report is believed for what it can show. Its `mac` is the SHA-256 of its body and a token
//! only the terminal's first program is given (`OSC7577_TOKEN`), so text on the screen (a `cat`,
//! a log, a remote host) cannot make one; its time is close to now; and the process it names
//! lives, is this user's and has this terminal as its controlling terminal. What fails the first
//! two is ignored, as whoever sent it is unknown; what fails later is rejected and takes the
//! record of the process it names with it, as that program's command has changed.
//!
//! A terminal has one record, the last accepted. The record goes when the program says so, and
//! a moment after its owner exits while the terminal lives on.

use std::io::Read as _;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::time::{Duration, Instant};

use kablo_proto::program_status::{base64_decode, base64_encode};
use kablo_proto::sha256::{self, Sha256};
use kablo_proto::tlv;

use crate::{procinfo, sys};

/// The variable that names the file with the command a shell brings back, when the request
/// said its shell takes it.
pub(crate) const RUN_FILE_VAR: &str = "KABLO_RUN_FILE";

/// The variable the first program of a terminal is given the token in.
pub(crate) const TOKEN_VAR: &str = "OSC7577_TOKEN";

/// The variable a test sets to give a terminal of root a token all the same: the Linux gate runs
/// as root in its container.
const AS_ROOT_VAR: &str = "KABLO_TEST_RESUME_AS_ROOT";

/// How long after the owner of a record exited the record goes, when the terminal lives on:
/// a shutdown can end a program just before its terminal, and nothing would be left to bring back.
pub(crate) const OWNER_GONE_AFTER: Duration = Duration::from_secs(2);

/// How far a report's time may be from this machine's clock, in seconds.
const TIME_WINDOW: u64 = 60;
/// The most arguments a command may have.
const ARGV_LIMIT: usize = 256;
/// The most owners whose last accepted time is remembered.
const SEEN_LIMIT: usize = 64;
/// The keys this build implements: a report that needs another is refused.
const KEYS: [&[u8]; 7] = [b"pid", b"time", b"mac", b"argv", b"cwd", b"clear", b"need"];

/// The secret a terminal's first program is given to sign its reports. It is never written to
/// disk and never printed: the debug form says nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

impl Token {
    /// The token of a terminal that starts now. One of root has none: a program that kept the
    /// token and has fewer rights than root (a tool that switches user and keeps the
    /// environment) could otherwise leave a command that runs as root after a restart. The
    /// protocol asks for the same.
    pub(crate) fn for_terminal() -> Option<Token> {
        let root = sys::effective_uid() == 0;
        if root && std::env::var_os(AS_ROOT_VAR).is_none() {
            return None;
        }
        Token::new()
    }

    /// A new token of 32 random bytes, 43 characters; `None` when there is no randomness to
    /// be had, and then the terminal has none.
    pub(crate) fn new() -> Option<Token> {
        let mut bytes = [0u8; 32];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(&mut bytes))
            .ok()?;
        let text = base64_encode(&bytes)
            .trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_");
        Token::from_bytes(text.as_bytes())
    }

    /// The token `bytes` say: 22 to 64 characters of `[A-Za-z0-9_-]`.
    pub fn from_bytes(bytes: &[u8]) -> Option<Token> {
        let fits = (22..=64).contains(&bytes.len())
            && bytes
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        fits.then(|| Token(String::from_utf8_lossy(bytes).into_owned()))
    }

    /// The token as text, for the program's environment and the wire between the keeper and
    /// the relay.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a report asks.
#[derive(Debug, PartialEq, Eq)]
enum Ask {
    /// Bring this command back.
    Set {
        argv: Vec<Vec<u8>>,
        cwd: Option<Vec<u8>>,
    },
    /// Bring the owner's command back no more.
    Clear,
}

/// What a report that was verified says.
#[derive(Debug, PartialEq, Eq)]
struct Report {
    pid: u32,
    time: u64,
    ask: Ask,
}

/// What became of a report's body.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// Not from a sender that knows the token, or old: nothing happens.
    Ignored,
    /// From one that does, and not accepted: what is kept for the owner it names goes.
    Rejected(Option<u32>, u64),
    Accepted(Report),
}

/// Reads the body of one report, the bytes after `7577;`, against `token` at `now`.
fn read(body: &[u8], token: &Token, now: u64) -> Verdict {
    // The `mac` is last, `:mac=` and 64 lowercase hex digits.
    let Some(at) = body.len().checked_sub(5 + 64) else {
        return Verdict::Ignored;
    };
    let (signed, tail) = body.split_at(at);
    let Some(mac) = tail.strip_prefix(b":mac=") else {
        return Verdict::Ignored;
    };
    if !mac
        .iter()
        .all(|&b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Verdict::Ignored;
    }
    let mut hash = Sha256::new();
    hash.update(signed);
    hash.update(b":");
    hash.update(token.as_str().as_bytes());
    if sha256::hex(&hash.finish()).as_bytes() != mac {
        return Verdict::Ignored;
    }
    let value_of = |key: &[u8]| {
        signed
            .split(|&b| b == b':')
            .find_map(|pair| pair.strip_prefix(key)?.strip_prefix(b"="))
    };
    let Some(time) = value_of(b"time").and_then(number) else {
        return Verdict::Ignored;
    };
    if time.abs_diff(now) > TIME_WINDOW {
        return Verdict::Ignored;
    }
    // The owner, if it can be told: what is rejected takes its record.
    let owner = value_of(b"pid")
        .and_then(number)
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|&pid| pid <= i32::MAX as u32);
    match parse(signed, owner, time) {
        Some(report) => Verdict::Accepted(report),
        None => Verdict::Rejected(owner, time),
    }
}

/// `[1-9][0-9]*` that a `u64` holds.
fn number(text: &[u8]) -> Option<u64> {
    let [first, rest @ ..] = text else {
        return None;
    };
    if !(b'1'..=b'9').contains(first) || !rest.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

/// The strict reading of the pairs before the `mac`; `None` for any that does not fit.
fn parse(signed: &[u8], owner: Option<u32>, time: u64) -> Option<Report> {
    let mut pairs: Vec<(&[u8], &[u8])> = Vec::new();
    for pair in signed.split(|&b| b == b':') {
        let eq = pair.iter().position(|&b| b == b'=')?;
        let (key, value) = (pair.get(..eq)?, pair.get(eq + 1..)?);
        let key_fits = !key.is_empty() && key.iter().all(u8::is_ascii_lowercase);
        let value_fits = value
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b));
        // The `mac` that ends the body is one already.
        if !key_fits || !value_fits || key == b"mac" || pairs.iter().any(|&(k, _)| k == key) {
            return None;
        }
        pairs.push((key, value));
    }
    let value_of = |key: &[u8]| pairs.iter().find(|&&(k, _)| k == key).map(|&(_, v)| v);
    if let Some(need) = value_of(b"need")
        && !need.split(|&b| b == b',').all(|name| KEYS.contains(&name))
    {
        return None;
    }
    let ask = match (value_of(b"argv"), value_of(b"clear")) {
        (Some(argv), None) => {
            let argv = arguments(argv)?;
            let cwd = match value_of(b"cwd") {
                Some(value) => {
                    let cwd = text(value)?;
                    if !cwd.starts_with(b"/") {
                        return None;
                    }
                    Some(cwd)
                }
                None => None,
            };
            Ask::Set { argv, cwd }
        }
        (None, Some(b"1")) => Ask::Clear,
        _ => return None,
    };
    Some(Report {
        pid: owner?,
        time,
        ask,
    })
}

/// The command `argv` names: at least one element, the first a bare name or an absolute path.
fn arguments(value: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut argv = Vec::new();
    for element in value.split(|&b| b == b',') {
        if argv.len() == ARGV_LIMIT {
            return None;
        }
        argv.push(text(element)?);
    }
    let program: &[u8] = argv.first()?;
    let named = !program.is_empty() && !program.starts_with(b"-") && !program.contains(&b'/');
    (named || program.starts_with(b"/")).then_some(argv)
}

/// The text of one base64 value: UTF-8 with no control character, padding right if it has any.
fn text(value: &[u8]) -> Option<Vec<u8>> {
    if value.ends_with(b"=") && !value.len().is_multiple_of(4) {
        return None;
    }
    let mut decoded = Vec::new();
    base64_decode(value, &mut decoded)?;
    let fits = std::str::from_utf8(&decoded).is_ok_and(|text| !text.chars().any(char::is_control));
    fits.then_some(decoded)
}

/// What is kept of the last report accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) pid: u32,
    /// When the owner started (Unix seconds): a pid is given to another process later.
    pub(crate) started: u64,
    /// The name of the owner, as `list` says it.
    pub(crate) name: Vec<u8>,
    pub(crate) argv: Vec<Vec<u8>>,
    /// Where it is to run; `None` when neither the report nor the system said.
    pub(crate) cwd: Option<Vec<u8>>,
    /// The report named the directory: the program does not come back without it.
    pub(crate) cwd_said: bool,
    /// The report's time (Unix seconds).
    pub(crate) time: u64,
}

/// The first bytes of a record on disk, and its version.
const RECORD_MAGIC: [u8; 4] = *b"KBKP";
const RECORD_VERSION: u8 = 1;

mod key {
    pub const PID: u16 = 1;
    pub const STARTED: u16 = 2;
    pub const NAME: u16 = 3;
    pub const ARG: u16 = 4;
    pub const CWD: u16 = 5;
    pub const CWD_SAID: u16 = 6;
    pub const TIME: u16 = 7;
}

impl Record {
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        w.put_u32(key::PID, self.pid);
        w.put_u64(key::STARTED, self.started);
        w.put(key::NAME, &self.name);
        for arg in &self.argv {
            w.put(key::ARG, arg);
        }
        if let Some(cwd) = &self.cwd {
            w.put(key::CWD, cwd);
        }
        w.put_u8(key::CWD_SAID, u8::from(self.cwd_said));
        w.put_u64(key::TIME, self.time);
        let mut bytes = RECORD_MAGIC.to_vec();
        bytes.push(RECORD_VERSION);
        bytes.extend_from_slice(&w.finish());
        bytes
    }

    /// The record `bytes` are. `Err(true)` for one a later kablo wrote, which is left as it
    /// is, `Err(false)` for one that is not a record.
    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Record, bool> {
        let body = bytes.strip_prefix(&RECORD_MAGIC).ok_or(false)?;
        let (&version, body) = body.split_first().ok_or(false)?;
        if version > RECORD_VERSION {
            return Err(true);
        }
        let mut record = Record {
            pid: 0,
            started: 0,
            name: Vec::new(),
            argv: Vec::new(),
            cwd: None,
            cwd_said: false,
            time: 0,
        };
        for entry in tlv::entries(body) {
            let (k, value) = entry.map_err(|_| false)?;
            match k {
                key::PID => record.pid = tlv::read_u32(value, "resume pid").map_err(|_| false)?,
                key::STARTED => {
                    record.started = tlv::read_u64(value, "resume start").map_err(|_| false)?;
                }
                key::NAME => record.name = value.to_vec(),
                key::ARG => record.argv.push(value.to_vec()),
                key::CWD => record.cwd = Some(value.to_vec()),
                key::CWD_SAID => {
                    record.cwd_said = tlv::read_u8(value, "resume said").map_err(|_| false)? != 0;
                }
                key::TIME => {
                    record.time = tlv::read_u64(value, "resume time").map_err(|_| false)?
                }
                _ => {}
            }
        }
        if record.pid == 0 || record.argv.is_empty() {
            return Err(false);
        }
        Ok(record)
    }
}

/// Whether two start times are of one process. Linux counts a start from the boot time, which a
/// clock that is corrected moves by a second.
fn same_start(a: u64, b: u64) -> bool {
    a.abs_diff(b) <= 2
}

/// When `pid` started, if it is a process of this user's that has `terminal` as its
/// controlling terminal.
fn owner(pid: u32, terminal: Option<u64>) -> Option<u64> {
    let terminal = terminal?;
    if sys::lineage(pid)?.terminal != Some(terminal) {
        return None;
    }
    let own = sys::effective_uid();
    if sys::uids(pid)? != (own, own) {
        return None;
    }
    sys::started_at(pid)
}

/// Whether the process a watch is of has exited.
fn has_fired(watch: &OwnedFd) -> bool {
    let mut set = [sys::want(watch.as_raw_fd(), libc::POLLIN)];
    sys::poll(&mut set, Some(Duration::ZERO)).is_ok_and(|ready| ready > 0)
}

/// The record of one terminal and what is waited for around it.
pub(crate) struct Resume {
    token: Option<Token>,
    /// The device number of the terminal, as [`sys::lineage`] spells it.
    terminal: Option<u64>,
    record: Option<Record>,
    /// The latest time accepted for each owner, while it can still matter.
    seen: Vec<(u32, u64)>,
    /// Readable when the owner of the record exits.
    watch: Option<OwnedFd>,
    /// When the record goes, as its owner is gone.
    gone_at: Option<Instant>,
}

impl Resume {
    pub(crate) fn new(token: Option<Token>, terminal: Option<u64>) -> Resume {
        Resume {
            token,
            terminal,
            record: None,
            seen: Vec::new(),
            watch: None,
            gone_at: None,
        }
    }

    pub(crate) fn record(&self) -> Option<&Record> {
        self.record.as_ref()
    }

    /// Reads the owner's name again while it lives: one that reported before it became the
    /// program it is (a wrapper that then `exec`s) is named for the program. `true` when the
    /// record changed.
    pub(crate) fn rename(&mut self) -> bool {
        let Some(record) = self.record.as_mut().filter(|_| self.watch.is_some()) else {
            return false;
        };
        match procinfo::program_of(record.pid) {
            Some(name) if name != record.name => {
                record.name = name;
                true
            }
            _ => false,
        }
    }

    /// Reads one report, `now` being the clock's seconds and `ended` that the terminal's
    /// program has ended. `true` when the record changed.
    pub(crate) fn report(&mut self, body: &[u8], now: u64, ended: bool) -> bool {
        let Some(token) = &self.token else {
            return false;
        };
        let verdict = read(body, token, now);
        let (pid, time) = match &verdict {
            Verdict::Accepted(report) => (report.pid, report.time),
            Verdict::Rejected(Some(pid), time) => (*pid, *time),
            Verdict::Ignored | Verdict::Rejected(None, _) => return false,
        };
        // Earlier than what was accepted for this owner: ignored, not rejected.
        if self.seen.iter().any(|&(p, at)| p == pid && time < at) {
            return false;
        }
        if ended && self.record.as_ref().is_none_or(|record| record.pid != pid) {
            return false;
        }
        let Verdict::Accepted(report) = verdict else {
            return self.drop_of(pid);
        };
        let Some(started) = owner(report.pid, self.terminal) else {
            // Read after its sender went: what the owner said while it was there.
            if self.is_gone(report.pid) {
                return self.last_word(report, now);
            }
            return self.drop_of(report.pid);
        };
        self.note(report.pid, report.time, now);
        let Ask::Set { argv, cwd } = report.ask else {
            return self.drop_of(report.pid);
        };
        let name = procinfo::program_of(report.pid).unwrap_or_else(|| {
            let program = argv.first().map_or(&[][..], Vec::as_slice);
            let name = program.rsplit(|&b| b == b'/').next().unwrap_or(program);
            name.to_vec()
        });
        let cwd_said = cwd.is_some();
        self.record = Some(Record {
            pid: report.pid,
            started,
            name,
            argv,
            cwd: cwd.or_else(|| procinfo::directory_of(report.pid)),
            cwd_said,
            time: report.time,
        });
        self.watch_owner(report.pid);
        true
    }

    /// Whether `pid` is the record's owner and it has exited.
    fn is_gone(&self, pid: u32) -> bool {
        self.record.as_ref().is_some_and(|record| record.pid == pid)
            && (self.gone_at.is_some()
                || match &self.watch {
                    Some(watch) => has_fired(watch),
                    None => !sys::process_exists(pid),
                })
    }

    /// Takes a report of an owner that exited since it sent it. The record goes a moment
    /// later as it would have, unless the terminal ends first.
    fn last_word(&mut self, report: Report, now: u64) -> bool {
        self.note(report.pid, report.time, now);
        let Ask::Set { argv, cwd } = report.ask else {
            return self.drop_of(report.pid);
        };
        let Some(record) = &mut self.record else {
            return false;
        };
        record.cwd_said = cwd.is_some();
        if cwd.is_some() {
            record.cwd = cwd;
        }
        record.argv = argv;
        record.time = report.time;
        self.watch = None;
        self.gone_at
            .get_or_insert_with(|| Instant::now() + OWNER_GONE_AFTER);
        true
    }

    /// Takes back the record that was kept on disk, when there is none here: an owner that is
    /// gone takes it with it a moment later.
    pub(crate) fn recall(&mut self, record: Record) {
        if self.record.is_some() {
            return;
        }
        self.seen.push((record.pid, record.time));
        if sys::started_at(record.pid).is_some_and(|at| same_start(at, record.started)) {
            self.watch_owner(record.pid);
        } else {
            self.watch = None;
            self.gone_at = Some(Instant::now() + OWNER_GONE_AFTER);
        }
        self.record = Some(record);
    }

    /// Waits for the owner `pid` of a record to exit.
    fn watch_owner(&mut self, pid: u32) {
        self.gone_at = None;
        match sys::exit_watch(pid) {
            Ok(watch) => self.watch = Some(watch),
            Err(error) => {
                self.watch = None;
                // Gone already. A kernel that cannot watch keeps the record until another
                // relay looks.
                if error.raw_os_error() == Some(libc::ESRCH) {
                    self.gone_at = Some(Instant::now() + OWNER_GONE_AFTER);
                }
            }
        }
    }

    /// Takes the record of the owner `pid` away, if that is whose it is.
    fn drop_of(&mut self, pid: u32) -> bool {
        if self.record.as_ref().is_none_or(|record| record.pid != pid) {
            return false;
        }
        self.record = None;
        self.watch = None;
        self.gone_at = None;
        true
    }

    fn note(&mut self, pid: u32, time: u64, now: u64) {
        let old = now.saturating_sub(TIME_WINDOW);
        self.seen.retain(|&(p, at)| p != pid && at >= old);
        if self.seen.len() == SEEN_LIMIT {
            self.seen.remove(0);
        }
        self.seen.push((pid, time));
    }

    /// Readable when the owner exits.
    pub(crate) fn watch(&self) -> Option<BorrowedFd<'_>> {
        self.watch.as_ref().map(AsFd::as_fd)
    }

    /// The watch said the owner exited. The record may have another owner since the watch
    /// was waited on, so it is asked again.
    pub(crate) fn owner_exited(&mut self) {
        if !self.watch.as_ref().is_some_and(has_fired) {
            return;
        }
        self.watch = None;
        self.gone_at = Some(Instant::now() + OWNER_GONE_AFTER);
    }

    /// How long a `poll` may wait at `now`.
    pub(crate) fn timeout(&self, now: Instant) -> Option<Duration> {
        self.gone_at.map(|at| at.saturating_duration_since(now))
    }

    /// The record goes when its time has come and the terminal is `alive`; one that ends
    /// keeps what it has. `true` when the record went.
    pub(crate) fn fire(&mut self, now: Instant, alive: bool) -> bool {
        if self.gone_at.is_none_or(|at| at > now) {
            return false;
        }
        self.gone_at = None;
        if !alive {
            return false;
        }
        self.record.take().is_some()
    }
}

#[cfg(test)]
mod tests;
