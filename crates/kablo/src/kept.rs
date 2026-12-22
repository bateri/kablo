//! What kablo keeps on disk of a terminal that a `keep` named, so that it can be started again
//! after the computer restarts: `~/.local/share/bateri/kept/<id>/`, with `request` (how it is
//! to be started, its directory included) and `screen` (what its primary screen and history
//! showed, `kablo_screen::Screen::keep`).
//!
//! `screen` is a header and records, each saying `drop so many lines at the front, so many at
//! the back, add these`, closed by a checksum. A record is appended when the screen changed;
//! one that was cut short is ignored with whatever follows it, and the file is written anew
//! (under another name, then renamed) when the dead bytes pass the live ones. Both files start
//! with their version: one a later kablo wrote is left as it is.
//!
//! Only the person and the program end a record (`Terminate`, the program's own exit). No
//! failure does: not a signal, not a warden or a relay that dies, not a lost connection.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use kablo_proto::SessionId;
use kablo_proto::v1::{Message, NewSession, Packet, State, Status, read_packet};
use kablo_screen::{Change, Keeper};

use crate::{resume, sockdir, sys};

/// The most bytes of lines one terminal's `screen` keeps.
pub const SCREEN_LIMIT: usize = 8 * 1024 * 1024;

/// The bytes all terminals' screens aim to stay under together; a writer that finds them over
/// cuts its own to an equal share.
pub const TOTAL_LIMIT: u64 = 64 * 1024 * 1024;

/// A record nothing wrote for this long, of a terminal that is not running, is removed when a
/// bridge starts.
pub const STALE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// How long after output the screen is written: once, however much follows.
pub(crate) const WRITE_AFTER: Duration = Duration::from_secs(10);

/// The variable a test sets to make [`WRITE_AFTER`] shorter.
const WRITE_AFTER_VAR: &str = "KABLO_TEST_KEPT_AFTER_MS";

/// How long after the program ended its record goes. A shutdown ends the shell and the relay
/// in no set order; a relay that is told to stop inside this wait keeps the record.
pub const FORGET_AFTER: Duration = Duration::from_secs(2);

const REQUEST: &str = "request";
const SCREEN: &str = "screen";
/// The program resume record (`resume::Record`), when the terminal's program reported one.
const RESUME: &str = "resume";
const REQUEST_MAGIC: [u8; 4] = *b"KBKR";
const SCREEN_MAGIC: [u8; 4] = *b"KBKS";
const VERSION: u8 = 1;
/// The magic and the version.
const HEADER: usize = 5;
/// A record's length before it and its checksum after.
const FRAME: usize = 4 + 8;
/// The size, the two drops and the count of a record.
const RECORD_HEAD: usize = 2 + 2 + 4 + 4 + 4;
/// A screen file below this is not worth writing anew for its dead bytes.
const REWRITE_FLOOR: u64 = 64 * 1024;

/// Why a file that is there says nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// A later kablo wrote it: it is not to be written over.
    Newer,
    /// Not such a file, or cut before anything whole.
    Broken,
}

/// How a kept terminal is to be started again.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The socket directory the terminal lives in: two of them share a home, and a number of
    /// one says nothing in the other.
    pub sockets: PathBuf,
    /// The process of the shell it was said of: a terminal that later takes the same number is
    /// another one.
    pub pid: u32,
    /// Where the terminal's stream goes on from: 0 until it is started again from here, and
    /// then where the relay that started it began.
    pub base: u64,
    /// The request, its directory the one the shell was last seen in.
    pub request: NewSession,
}

/// A kept screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// The size the screen was when it was last written.
    pub columns: u16,
    /// The size the screen was when it was last written.
    pub rows: u16,
    /// The logical lines, oldest first, each as its own VT bytes.
    pub lines: Vec<Vec<u8>>,
}

/// What a kept terminal that does not run is told as: no process, and what was last known of
/// it.
fn asleep(id: SessionId, record: &Record) -> Status {
    let mut status = Status::new(id);
    status.state = State::SLEEPING;
    status.cwd = record.request.cwd.clone();
    status.label = record.request.label.clone();
    if let Some(size) = record.request.size {
        status.size = size;
    }
    status
}

/// The kept terminals of this user.
#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// The store under the home directory; `None` when there is no home to keep it in.
    pub fn open() -> Option<Store> {
        // This library's own unit tests run with the person's home and never look there.
        if cfg!(test) {
            return None;
        }
        let home = PathBuf::from(std::env::var_os("HOME")?);
        if !home.is_absolute() {
            return None;
        }
        // A debug build told of a socket directory of its own, with the person's real home, is
        // a test or a trial that did not set the home apart: it sees no record, so that it can
        // neither write over nor remove what is kept of the person's terminals.
        if cfg!(debug_assertions)
            && std::env::var_os(sockdir::ENV_DIR).is_some_and(|dir| !dir.is_empty())
            && is_real_home(&home)
        {
            return None;
        }
        Some(Store::at(
            home.join(kablo_bateri::paths::DIR)
                .join(kablo_bateri::paths::KEPT),
        ))
    }

    /// The store whose root is `root`.
    pub fn at(root: PathBuf) -> Store {
        Store { root }
    }

    /// The directory of terminal `id`; `None` for a name that would not stay under the root.
    pub fn dir(&self, id: &SessionId) -> Option<PathBuf> {
        let id = id.to_string();
        (!id.starts_with('.')).then(|| self.root.join(id))
    }

    /// The terminals something is kept of.
    pub fn ids(&self) -> Vec<SessionId> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .filter_map(|entry| SessionId::new(entry.file_name().to_str()?).ok())
            .filter(|id| !id.to_string().starts_with('.'))
            .collect()
    }

    /// The record of how terminal `id` is to be started; `Ok(None)` when there is none.
    pub fn request(&self, id: &SessionId) -> Result<Option<Record>, Unreadable> {
        let Some(bytes) = self.read(id, REQUEST)? else {
            return Ok(None);
        };
        let body = header(&bytes, REQUEST_MAGIC)?;
        decode_record(id, body).map(Some).ok_or(Unreadable::Broken)
    }

    /// Writes the record of how terminal `id` is to be started; one a later kablo wrote stays.
    pub fn put_request(&self, id: &SessionId, record: &Record) -> io::Result<()> {
        if self.request(id) == Err(Unreadable::Newer) {
            return Err(newer());
        }
        let mut bytes = REQUEST_MAGIC.to_vec();
        bytes.push(VERSION);
        bytes.extend_from_slice(&record.pid.to_le_bytes());
        bytes.extend_from_slice(&record.base.to_le_bytes());
        let sockets = record.sockets.as_os_str().as_encoded_bytes();
        bytes.extend_from_slice(&length(sockets.len()).to_le_bytes());
        bytes.extend_from_slice(sockets);
        // The request in the form it has on the wire, which every later kablo reads.
        Packet::about(id.clone(), Message::Keep(record.request.clone()))
            .encode(&mut bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.to_string()))?;
        let dir = self.ensure(id)?;
        // A client says how its terminal is started each time it attaches: mostly the same.
        if std::fs::read(dir.join(REQUEST)).is_ok_and(|there| there == bytes) {
            return Ok(());
        }
        write_whole(&dir, REQUEST, &bytes)
    }

    /// Marks the record of terminal `id` as in use now: [`Store::sweep`] goes by the last
    /// time, and a terminal that says nothing for weeks has written nothing.
    fn touch(&self, id: &SessionId) {
        let Some(dir) = self.dir(id) else {
            return;
        };
        if let Ok(file) = std::fs::File::options().write(true).open(dir.join(REQUEST)) {
            let _ = file.set_modified(SystemTime::now());
        }
    }

    /// The kept screen of terminal `id`; `Ok(None)` when there is none.
    pub fn screen(&self, id: &SessionId) -> Result<Option<Kept>, Unreadable> {
        let Some(bytes) = self.read(id, SCREEN)? else {
            return Ok(None);
        };
        let mut body = header(&bytes, SCREEN_MAGIC)?;
        let mut kept = Kept::default();
        while let Some((record, rest)) = next_record(body) {
            if apply(&mut kept, record).is_none() {
                break;
            }
            body = rest;
        }
        Ok(Some(kept))
    }

    /// What is kept of the terminal `id` of the socket directory `sockets`.
    pub(crate) fn of(&self, sockets: &Path, id: &SessionId) -> Result<Option<Record>, Unreadable> {
        Ok(self.request(id)?.filter(|record| record.sockets == sockets))
    }

    /// What is told of the terminal `id` that sleeps, kept as `record` says.
    pub(crate) fn status_of_sleeping(&self, id: SessionId, record: &Record) -> Status {
        let resume = self.recent_resume(&id);
        let mut status = asleep(id, record);
        status.resume = resume.map(|resume| resume.name);
        status
    }

    /// Takes the turn to start terminal `id` again or to remove what is kept of it: whoever
    /// else asks waits until the file is dropped. `NotFound` when nothing is kept of it.
    pub(crate) fn lock(&self, id: &SessionId) -> io::Result<File> {
        let dir = self
            .dir(id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not a terminal's name"))?;
        let file = File::open(dir)?;
        sys::flock(file.as_raw_fd(), true)?;
        Ok(file)
    }

    /// The terminals of the socket directory `sockets` that are kept and do not run: not
    /// among `listed`, and nothing answers on their socket.
    pub(crate) fn sleeping(&self, sockets: &Path, listed: &[Status]) -> Vec<Status> {
        self.ids()
            .into_iter()
            .filter(|id| !listed.iter().any(|status| &status.id == id))
            .filter_map(|id| {
                let record = self.of(sockets, &id).ok()??;
                if !self.lists(&id, &record) {
                    return None;
                }
                UnixStream::connect(sockdir::socket_path(sockets, &id))
                    .is_err()
                    .then(|| self.status_of_sleeping(id, &record))
            })
            .collect()
    }

    /// Ends the terminal `id` of the socket directory `sockets` when it is kept and does not
    /// run: its record goes. `false` when it is no such terminal; one that was being started
    /// meanwhile runs, and is ended as a terminal that runs is.
    pub(crate) fn end_sleeping(&self, sockets: &Path, id: &SessionId) -> bool {
        if !matches!(self.of(sockets, id), Ok(Some(_))) {
            return false;
        }
        let Ok(_turn) = self.lock(id) else {
            return false;
        };
        let asleep = UnixStream::connect(sockdir::socket_path(sockets, id)).is_err();
        if asleep {
            self.remove(id);
        }
        asleep
    }

    /// The program that comes back when terminal `id` is started again: its resume record,
    /// unless it is old or the report named a directory that is gone.
    pub(crate) fn comes_back(&self, id: &SessionId) -> Option<resume::Record> {
        self.recent_resume(id).filter(|program| {
            !program.cwd_said || program.cwd.as_deref().is_some_and(sys::is_enterable)
        })
    }

    /// The resume record of terminal `id`, unless neither the report nor the terminal is
    /// newer than [`STALE`]. What a list says: it does not look at the program's directory,
    /// which can be on a filesystem that does not answer.
    pub(crate) fn recent_resume(&self, id: &SessionId) -> Option<resume::Record> {
        let program = self.resume_record(id).ok()??;
        // A program that reported long ago in a terminal that was written to lately is not
        // old.
        let reported = SystemTime::UNIX_EPOCH + Duration::from_secs(program.time);
        let last = self.written(id).map_or(reported, |at| at.max(reported));
        (!is_stale(last, SystemTime::now())).then_some(program)
    }

    /// Whether the sleeping terminal of `record` is one a client is told of: one that is kept
    /// for its program only is not there without a record to bring it back.
    pub(crate) fn lists(&self, id: &SessionId, record: &Record) -> bool {
        !record.request.only_resume || self.recent_resume(id).is_some()
    }

    /// Takes the resume record of terminal `id` away, so that it is used once. `false` when
    /// it could not be: it is not used then.
    pub(crate) fn take_resume(&self, id: &SessionId) -> bool {
        self.dir(id)
            .is_some_and(|dir| std::fs::remove_file(dir.join(RESUME)).is_ok())
    }

    /// The resume record of terminal `id`; `Ok(None)` when there is none.
    pub(crate) fn resume_record(
        &self,
        id: &SessionId,
    ) -> Result<Option<resume::Record>, Unreadable> {
        let Some(bytes) = self.read(id, RESUME)? else {
            return Ok(None);
        };
        resume::Record::from_bytes(&bytes)
            .map(Some)
            .map_err(|newer| {
                if newer {
                    Unreadable::Newer
                } else {
                    Unreadable::Broken
                }
            })
    }

    /// Writes the resume record of terminal `id`, which is kept, or takes it away. One a
    /// later kablo wrote stays.
    fn put_resume(&self, id: &SessionId, record: Option<&resume::Record>) -> io::Result<()> {
        if self.resume_record(id) == Err(Unreadable::Newer) {
            return Err(newer());
        }
        let Some(dir) = self.dir(id) else {
            return Ok(());
        };
        let Some(record) = record else {
            return match std::fs::remove_file(dir.join(RESUME)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        };
        write_whole(&self.ensure(id)?, RESUME, &record.to_bytes())
    }

    /// Removes what is kept of terminal `id`.
    pub fn remove(&self, id: &SessionId) {
        let Some(dir) = self.dir(id) else {
            return;
        };
        // Only the files of a record are removed, by name, and what a writer that was stopped
        // left under another name.
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.filter_map(Result::ok) {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name == REQUEST
                    || name == SCREEN
                    || name == RESUME
                    || name.starts_with(".request.")
                    || name.starts_with(".screen.")
                    || name.starts_with(".resume.")
                {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        let _ = std::fs::remove_dir(&dir);
    }

    /// Removes the records of the terminals that are not running and that nothing wrote for
    /// [`STALE`].
    pub fn sweep(&self, now: SystemTime) {
        for id in self.ids() {
            // The age first: a terminal that runs is asked nothing before its record is old.
            if !self.written(&id).is_some_and(|at| is_stale(at, now)) {
                continue;
            }
            let sockets = match self.request(&id) {
                Ok(Some(record)) => Some(record.sockets),
                Err(Unreadable::Newer) => continue,
                Ok(None) | Err(Unreadable::Broken) => None,
            };
            // A terminal that runs keeps its record however old it is. One that is being
            // started again holds the turn.
            let Ok(_turn) = self.lock(&id) else {
                continue;
            };
            let answers = sockets.is_some_and(|sockets| {
                UnixStream::connect(sockdir::socket_path(&sockets, &id)).is_ok()
            });
            if answers {
                self.touch(&id);
            } else {
                self.remove(&id);
            }
        }
    }

    /// When the files of terminal `id` were last written, or the directory itself when it has
    /// none.
    fn written(&self, id: &SessionId) -> Option<SystemTime> {
        let dir = self.dir(id)?;
        let modified = |path: PathBuf| std::fs::metadata(path).and_then(|m| m.modified()).ok();
        [modified(dir.join(REQUEST)), modified(dir.join(SCREEN))]
            .into_iter()
            .flatten()
            .max()
            .or_else(|| modified(dir))
    }

    /// The bytes all screens but `id`'s take, and how many of them there are.
    fn others(&self, id: &SessionId) -> (u64, u64) {
        let mut total = 0;
        let mut count = 0;
        for other in self.ids().iter().filter(|other| *other != id) {
            let size = self
                .dir(other)
                .and_then(|dir| std::fs::metadata(dir.join(SCREEN)).ok())
                .map(|metadata| metadata.len());
            if let Some(size) = size {
                total += size;
                count += 1;
            }
        }
        (total, count)
    }

    fn read(&self, id: &SessionId, name: &str) -> Result<Option<Vec<u8>>, Unreadable> {
        let Some(dir) = self.dir(id) else {
            return Ok(None);
        };
        match std::fs::read(dir.join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(Unreadable::Broken),
        }
    }

    /// The directory of terminal `id`, made if it is not there, open to this user alone.
    fn ensure(&self, id: &SessionId) -> io::Result<PathBuf> {
        let dir = self
            .dir(id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a terminal's name"))?;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        for dir in [&self.root, &dir] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(dir)
    }
}

/// Whether `home` is the home the passwd database gives this user.
fn is_real_home(home: &Path) -> bool {
    use std::os::unix::ffi::OsStringExt;
    let Some(entry) = sys::passwd() else {
        return false;
    };
    let real = PathBuf::from(std::ffi::OsString::from_vec(entry.home));
    let canonical = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    canonical(home) == canonical(&real)
}

fn is_stale(at: SystemTime, now: SystemTime) -> bool {
    now.duration_since(at).is_ok_and(|age| age >= STALE)
}

/// How many of the lines of `kept`, from the front, are from before anything `shown` has:
/// where the two meet. All of them when they meet nowhere, so that nothing is lost; a line
/// kept twice is the price of a screen that changed since the file was written.
fn older_than(kept: &[Vec<u8>], shown: &[Vec<u8>]) -> usize {
    /// How many lines must agree, when the file has that many left.
    const MEET: usize = 8;
    let kept: Vec<Vec<u8>> = kept.iter().map(|line| text_of(line)).collect();
    // The first lines of a screen built from the middle of a stream may be cut short.
    for skip in 0..shown.len().min(3) {
        let head: Vec<Vec<u8>> = shown
            .iter()
            .skip(skip)
            .take(MEET)
            .map(|line| text_of(line))
            .collect();
        if head.iter().all(|line| line.trim_ascii().is_empty()) {
            continue;
        }
        // The longest agreement, and of those the latest.
        let best = (0..kept.len())
            .filter_map(|at| {
                let count = head.len().min(kept.len() - at);
                (kept.get(at..at + count) == head.get(..count)).then_some((count, at))
            })
            .max();
        if let Some((_, at)) = best {
            return at.saturating_sub(skip);
        }
    }
    // The file may begin further on than the screen, cut by its limit: then none of it is
    // from before what the screen has.
    let head = kept.get(..kept.len().min(MEET)).unwrap_or_default();
    let shown: Vec<Vec<u8>> = shown.iter().map(|line| text_of(line)).collect();
    let within = !head.iter().all(|line| line.trim_ascii().is_empty())
        && (0..shown.len()).any(|at| {
            let count = head.len().min(shown.len() - at);
            shown.get(at..at + count) == head.get(..count)
        });
    if within { 0 } else { kept.len() }
}

/// The text of a kept line without what dresses it: two writers of one line may colour or
/// link it differently.
fn text_of(line: &[u8]) -> Vec<u8> {
    let mut text = Vec::with_capacity(line.len());
    let mut bytes = line.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte != 0x1b {
            text.push(byte);
            continue;
        }
        match bytes.next() {
            // A control sequence, to its final byte.
            Some(b'[') => {
                bytes.by_ref().find(|byte| (0x40..=0x7e).contains(byte));
            }
            // A link, to its terminator.
            Some(b']') => {
                let mut last = 0;
                bytes.by_ref().find(|&byte| {
                    let ends = byte == 0x07 || (last == 0x1b && byte == b'\\');
                    last = byte;
                    ends
                });
            }
            _ => {}
        }
    }
    text
}

fn newer() -> io::Error {
    io::Error::other("a later kablo wrote this record")
}

/// What follows the header of a file of this kind.
fn header(bytes: &[u8], magic: [u8; 4]) -> Result<&[u8], Unreadable> {
    let (head, body) = bytes.split_at_checked(HEADER).ok_or(Unreadable::Broken)?;
    match head {
        [a, b, c, d, version] if [*a, *b, *c, *d] == magic => match *version {
            VERSION => Ok(body),
            later if later > VERSION => Err(Unreadable::Newer),
            _ => Err(Unreadable::Broken),
        },
        _ => Err(Unreadable::Broken),
    }
}

fn decode_record(id: &SessionId, body: &[u8]) -> Option<Record> {
    use std::os::unix::ffi::OsStringExt;
    let (pid, body) = take_u32(body)?;
    let (base, body) = body.split_first_chunk::<8>()?;
    let (len, body) = take_u32(body)?;
    let (sockets, mut body) = body.split_at_checked(usize::try_from(len).ok()?)?;
    let packet = read_packet(&mut body).ok()??;
    if packet.session.as_ref() != Some(id) {
        return None;
    }
    let Message::Keep(request) = packet.message else {
        return None;
    };
    Some(Record {
        sockets: PathBuf::from(std::ffi::OsString::from_vec(sockets.to_vec())),
        pid,
        base: u64::from_le_bytes(*base),
        request,
    })
}

fn take_u32(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (head, rest) = bytes.split_first_chunk::<4>()?;
    Some((u32::from_le_bytes(*head), rest))
}

fn take_u16(bytes: &[u8]) -> Option<(u16, &[u8])> {
    let (head, rest) = bytes.split_first_chunk::<2>()?;
    Some((u16::from_le_bytes(*head), rest))
}

/// The body of the first record of `bytes` when it is whole, and what follows it.
fn next_record(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, rest) = take_u32(bytes)?;
    let (body, rest) = rest.split_at_checked(usize::try_from(len).ok()?)?;
    let (sum, rest) = rest.split_first_chunk::<8>()?;
    (u64::from_le_bytes(*sum) == checksum(body)).then_some((body, rest))
}

fn take_line(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, rest) = take_u32(bytes)?;
    rest.split_at_checked(usize::try_from(len).ok()?)
}

/// Applies a record's body; `None` when it does not fit what is there.
fn apply(kept: &mut Kept, body: &[u8]) -> Option<()> {
    let (columns, body) = take_u16(body)?;
    let (rows, body) = take_u16(body)?;
    let (front, body) = take_u32(body)?;
    let (back, body) = take_u32(body)?;
    let (count, mut body) = take_u32(body)?;
    let front = usize::try_from(front).ok()?;
    let back = usize::try_from(back).ok()?;
    let left = kept.lines.len().checked_sub(front.checked_add(back)?)?;
    let mut added = Vec::new();
    for _ in 0..count {
        let (line, rest) = take_line(body)?;
        added.push(line.to_vec());
        body = rest;
    }
    // Then the lines that are not what they were, when there are any: how many, and each
    // with its place among those that stay.
    let mut patched = Vec::new();
    if !body.is_empty() {
        let (count, rest) = take_u32(body)?;
        body = rest;
        for _ in 0..count {
            let (at, rest) = take_u32(body)?;
            let (line, rest) = take_line(rest)?;
            let at = usize::try_from(at).ok().filter(|&at| at < left)?;
            patched.push((at, line.to_vec()));
            body = rest;
        }
    }
    kept.lines.drain(..front);
    kept.lines.truncate(left);
    for (at, line) in patched {
        *kept.lines.get_mut(at)? = line;
    }
    kept.lines.append(&mut added);
    kept.columns = columns;
    kept.rows = rows;
    Some(())
}

/// FNV-1a, 64 bits: a line's mark and a record's sum.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |sum, &byte| {
        (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn length(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// A framed record.
fn record<L: AsRef<[u8]>>(
    size: (u16, u16),
    front: usize,
    back: usize,
    lines: &[L],
    patched: &[(usize, &[u8])],
) -> Vec<u8> {
    let patches = patched
        .iter()
        .map(|(_, line)| 8 + line.len())
        .sum::<usize>();
    let patches = if patched.is_empty() { 0 } else { 4 + patches };
    let body_len = RECORD_HEAD
        + lines
            .iter()
            .map(|line| 4 + line.as_ref().len())
            .sum::<usize>()
        + patches;
    let mut out = Vec::with_capacity(body_len + FRAME);
    out.extend_from_slice(&length(body_len).to_le_bytes());
    out.extend_from_slice(&size.0.to_le_bytes());
    out.extend_from_slice(&size.1.to_le_bytes());
    out.extend_from_slice(&length(front).to_le_bytes());
    out.extend_from_slice(&length(back).to_le_bytes());
    out.extend_from_slice(&length(lines.len()).to_le_bytes());
    for line in lines {
        let line = line.as_ref();
        out.extend_from_slice(&length(line.len()).to_le_bytes());
        out.extend_from_slice(line);
    }
    if !patched.is_empty() {
        out.extend_from_slice(&length(patched.len()).to_le_bytes());
        for &(at, line) in patched {
            out.extend_from_slice(&length(at).to_le_bytes());
            out.extend_from_slice(&length(line.len()).to_le_bytes());
            out.extend_from_slice(line);
        }
    }
    let sum = checksum(out.get(4..).unwrap_or_default());
    out.extend_from_slice(&sum.to_le_bytes());
    out
}

/// The `screen` file of `kept`, written whole.
pub fn screen_bytes(kept: &Kept) -> Vec<u8> {
    let mut bytes = SCREEN_MAGIC.to_vec();
    bytes.push(VERSION);
    let size = (kept.columns, kept.rows);
    bytes.extend_from_slice(&record(size, 0, 0, &kept.lines, &[]));
    bytes
}

/// Writes `bytes` as `dir/name`: under another name first, on disk before it takes the place of
/// what was there, so that a full disk or a power cut leaves the old file whole.
fn write_whole(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let scratch = dir.join(format!(".{name}.{}", std::process::id()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&scratch)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_data()
        })
        .and_then(|()| std::fs::rename(&scratch, dir.join(name)));
    if written.is_err() {
        let _ = std::fs::remove_file(&scratch);
    }
    written
}

/// How many lines of `old` to drop at the front for the most of `new`'s first lines to be what
/// is there, and how many those are (Z-function over `new`, a mark neither has, and `old`).
fn overlap(old: &[u64], new: &[u64]) -> (usize, usize) {
    let text: Vec<Option<u64>> = new
        .iter()
        .copied()
        .map(Some)
        .chain([None])
        .chain(old.iter().copied().map(Some))
        .collect();
    let mut z = vec![0; text.len()];
    let (mut from, mut to) = (0, 0);
    for i in 1..text.len() {
        let mut matched = if i < to {
            z.get(i - from)
                .map_or(0, |&known: &usize| known.min(to - i))
        } else {
            0
        };
        while i + matched < text.len() && text.get(matched) == text.get(i + matched) {
            matched += 1;
        }
        if let Some(slot) = z.get_mut(i) {
            *slot = matched;
        }
        if i + matched > to {
            (from, to) = (i, i + matched);
        }
    }
    let best = z
        .iter()
        .skip(new.len() + 1)
        .enumerate()
        .max_by(|(a, x), (b, y)| x.cmp(y).then(b.cmp(a)));
    match best {
        Some((front, &matched)) if matched > 0 => (front, matched),
        _ => (0, 0),
    }
}

/// Drops the oldest of `lines` until what they take in a record is at most `limit`.
fn cap(lines: &mut Vec<Vec<u8>>, limit: usize) {
    let mut total = 0;
    let keep = lines
        .iter()
        .rev()
        .take_while(|line| {
            total += line.len() + 4;
            total <= limit
        })
        .count();
    lines.drain(..lines.len() - keep);
}

/// What is in the `screen` file of one terminal, as its writer knows it.
#[derive(Debug)]
struct OnDisk {
    len: u64,
    size: (u16, u16),
    /// The mark of each line of the file and what it takes in it.
    lines: Vec<(u64, u32)>,
    /// How many of the writer's own lines come before the file's first: they are over the
    /// limit.
    skipped: usize,
}

/// A line's mark and what it takes in the file.
fn measure(line: &[u8]) -> (u64, u32) {
    (checksum(line), length(line.len() + 4))
}

/// What all of `lines` take.
fn sum(lines: &[(u64, u32)]) -> u64 {
    lines.iter().map(|&(_, takes)| u64::from(takes)).sum()
}

/// What the lines of terminal `id` may take, when all of them take `live`: the limit of one
/// terminal, or an equal share when they and the others' are over the total.
fn limit_of(store: &Store, id: &SessionId, live: u64) -> u64 {
    let (others, count) = store.others(id);
    let one = SCREEN_LIMIT as u64;
    if others + live.min(one) > TOTAL_LIMIT {
        (TOTAL_LIMIT / (count + 1)).min(one)
    } else {
        one
    }
}

/// The writer of one terminal's `screen` file.
#[derive(Debug, Default)]
pub struct ScreenFile {
    on_disk: Option<OnDisk>,
}

impl ScreenFile {
    /// Makes the file of `id` say `lines` at `size`: what changed is appended, or the file is
    /// written anew. The oldest lines go past the limits of one terminal and of all.
    pub fn write(
        &mut self,
        store: &Store,
        id: &SessionId,
        size: (u16, u16),
        mut lines: Vec<Vec<u8>>,
    ) -> io::Result<()> {
        let given = lines.len();
        cap(&mut lines, SCREEN_LIMIT);
        let all: u64 = lines.iter().map(|line| line.len() as u64 + 4).sum();
        cap(
            &mut lines,
            usize::try_from(limit_of(store, id, all)).unwrap_or(SCREEN_LIMIT),
        );
        let skipped = given - lines.len();
        let measures: Vec<(u64, u32)> = lines.iter().map(|line| measure(line)).collect();
        let Some(dir) = store.dir(id) else {
            return Ok(());
        };
        let path = dir.join(SCREEN);
        let there = std::fs::metadata(&path).ok().map(|metadata| metadata.len());
        let known = self.on_disk.take().filter(|known| there == Some(known.len));
        if let Some(known) = known {
            let marks = |lines: &[(u64, u32)]| lines.iter().map(|&(mark, _)| mark).collect();
            let (old, new): (Vec<u64>, Vec<u64>) = (marks(&known.lines), marks(&measures));
            if known.size == size && old == new {
                self.on_disk = Some(OnDisk { skipped, ..known });
                return Ok(());
            }
            let (front, same) = overlap(&old, &new);
            let back = old.len() - front - same;
            let added = lines.get(same..).unwrap_or_default();
            let bytes = record(size, front, back, added, &[]);
            let len = known.len + bytes.len() as u64;
            if len <= REWRITE_FLOOR.max(2 * sum(&measures)) {
                append(&path, &bytes, known.len)?;
                self.on_disk = Some(OnDisk {
                    len,
                    size,
                    lines: measures,
                    skipped,
                });
                return Ok(());
            }
        }
        if matches!(store.screen(id), Err(Unreadable::Newer)) {
            return Err(newer());
        }
        let bytes = screen_bytes(&Kept {
            columns: size.0,
            rows: size.1,
            lines,
        });
        let dir = store.ensure(id)?;
        write_whole(&dir, SCREEN, &bytes)?;
        self.on_disk = Some(OnDisk {
            len: bytes.len() as u64,
            size,
            lines: measures,
            skipped,
        });
        Ok(())
    }

    /// Makes the file of `id` say what `keeper` holds at `size`, as far as the limits let it.
    /// While the file is what was last written here, only what `change` tells of is gone
    /// through and appended.
    pub(crate) fn update(
        &mut self,
        store: &Store,
        id: &SessionId,
        size: (u16, u16),
        change: &Change,
        keeper: &Keeper,
    ) -> io::Result<()> {
        let Some(dir) = store.dir(id) else {
            return Ok(());
        };
        let path = dir.join(SCREEN);
        let there = std::fs::metadata(&path).ok().map(|metadata| metadata.len());
        self.on_disk = self.on_disk.take().filter(|known| there == Some(known.len));
        let all = || keeper.lines().map(<[u8]>::to_vec).collect();
        let now = keeper.len();
        // The change is one to what the file says: the counts agree, and no line of the file
        // left from both ends.
        let follows = |known: &OnDisk| {
            let had = known.skipped + known.lines.len();
            !change.whole
                && had + change.added == now + change.front + change.back
                && change.front.saturating_sub(known.skipped) + change.back <= known.lines.len()
        };
        let Some(mut known) = self.on_disk.take_if(|known| follows(known)) else {
            return self.write(store, id, size, all());
        };
        let left = change.front.saturating_sub(known.skipped);
        let skipped = known.skipped.saturating_sub(change.front);
        known.lines.truncate(known.lines.len() - change.back);
        known.lines.drain(..left);
        let kept = known.lines.len();
        for &at in &change.patched {
            if let Some(line) = keeper.line(at)
                && let Some(of_file) = at.checked_sub(skipped).and_then(|i| known.lines.get_mut(i))
            {
                *of_file = measure(line);
            }
        }
        let new = (now - change.added..now).filter_map(|at| keeper.line(at));
        known.lines.extend(new.map(measure));
        // What is over the limit goes from the oldest.
        let limit = limit_of(store, id, keeper.bytes() as u64);
        let mut live = sum(&known.lines);
        let mut over = 0;
        for &(_, takes) in &known.lines {
            if live <= limit {
                break;
            }
            live -= u64::from(takes);
            over += 1;
        }
        known.lines.drain(..over);
        let front = left + over.min(kept);
        let first = now - change.added + over.saturating_sub(kept);
        let added: Vec<&[u8]> = (first..now).filter_map(|at| keeper.line(at)).collect();
        let stayed = kept - over.min(kept);
        let skipped = skipped + over;
        let patched: Vec<(usize, &[u8])> = change
            .patched
            .iter()
            .filter_map(|&at| {
                let of_file = at.checked_sub(skipped).filter(|&i| i < stayed)?;
                Some((of_file, keeper.line(at)?))
            })
            .collect();
        let unchanged = front == 0 && change.back == 0 && added.is_empty() && patched.is_empty();
        if unchanged && known.size == size {
            self.on_disk = Some(OnDisk { skipped, ..known });
            return Ok(());
        }
        let bytes = record(size, front, change.back, &added, &patched);
        let len = known.len + bytes.len() as u64;
        if len > REWRITE_FLOOR.max(2 * live) {
            return self.write(store, id, size, all());
        }
        append(&path, &bytes, known.len)?;
        self.on_disk = Some(OnDisk {
            len,
            size,
            lines: known.lines,
            skipped,
        });
        Ok(())
    }

    /// Writes the file of `id` anew with nothing in it: the person forgot the past.
    pub fn forget(&mut self, store: &Store, id: &SessionId, size: (u16, u16)) -> io::Result<()> {
        self.on_disk = None;
        self.write(store, id, size, Vec::new())
    }
}

/// Adds a record to the file of `len` bytes at `path`.
fn append(path: &Path, bytes: &[u8], len: u64) -> io::Result<()> {
    let mut file = std::fs::OpenOptions::new().append(true).open(path)?;
    file.write_all(bytes).inspect_err(|_| {
        // What got written of a record would hide every later one.
        let _ = file.set_len(len);
    })
}

/// The directory on this machine that the newest of the shell's OSC 7 URLs names (`host` is
/// this machine's name).
pub(crate) fn directory_said(urls: &[Vec<u8>], host: &[u8]) -> Option<Vec<u8>> {
    urls.iter().find_map(|url| {
        let rest = url.strip_prefix(b"file://")?;
        let slash = rest.iter().position(|&byte| byte == b'/')?;
        let (named, path) = rest.split_at_checked(slash)?;
        let here = named.is_empty()
            || named.eq_ignore_ascii_case(b"localhost")
            || named.eq_ignore_ascii_case(host);
        here.then(|| percent_decoded(path))
    })
}

fn percent_decoded(path: &[u8]) -> Vec<u8> {
    let hex = |byte: u8| char::from(byte).to_digit(16);
    let mut out = Vec::with_capacity(path.len());
    let mut rest = path;
    while let Some((&byte, after)) = rest.split_first() {
        if byte == b'%'
            && let Some((&[high, low], after)) = after.split_first_chunk::<2>()
            && let (Some(high), Some(low)) = (hex(high), hex(low))
        {
            out.push((high * 16 + low) as u8);
            rest = after;
            continue;
        }
        out.push(byte);
        rest = after;
    }
    out
}

/// What a relay keeps of its terminal once a `keep` named it, and when it writes it.
#[derive(Debug)]
pub(crate) struct Keeping {
    store: Store,
    id: SessionId,
    record: Record,
    file: ScreenFile,
    keeper: Keeper,
    /// The screen is to be written then.
    due: Option<Instant>,
    /// The program ended: the record goes then.
    gone_at: Option<Instant>,
    after: Duration,
    /// The screen may have less of the past than the file: the next write looks for where
    /// the two meet, and keeps what is before.
    seek_older: bool,
    /// The record on disk is behind this one: a write of it failed.
    unsaid: bool,
}

impl Keeping {
    pub(crate) fn new(store: Store, id: SessionId, record: Record) -> Keeping {
        Keeping {
            store,
            id,
            record,
            file: ScreenFile::default(),
            keeper: Keeper::default(),
            due: None,
            gone_at: None,
            after: std::env::var(WRITE_AFTER_VAR)
                .ok()
                .and_then(|millis| millis.parse().ok())
                .map_or(WRITE_AFTER, Duration::from_millis),
            seek_older: false,
            unsaid: false,
        }
    }

    /// The terminal of `id` in `sockets` was said to be kept while its shell was `pid`, and
    /// this relay comes to it after another: it keeps it on. `base` is where its stream
    /// began.
    pub(crate) fn resume(id: &SessionId, sockets: &Path, pid: u32, base: u64) -> Option<Keeping> {
        let store = Store::open()?;
        let mut record = store.request(id).ok()??;
        if record.sockets != sockets || record.pid != pid {
            return None;
        }
        record.base = base;
        Some(Keeping::new(store, id.clone(), record))
    }

    /// The terminal of `id` in `sockets` was started again from its record, its shell now
    /// `pid` and its stream beginning at `base`: the record says so, and it is kept on.
    pub(crate) fn revived(id: &SessionId, sockets: &Path, pid: u32, base: u64) -> Option<Keeping> {
        let store = Store::open()?;
        let mut record = store.of(sockets, id).ok()??;
        record.pid = pid;
        record.base = base;
        // Kept on even when the record cannot be written just now: a later write says where
        // the stream began, and the next start must not begin there again.
        let unsaid = store.put_request(id, &record).is_err();
        let mut keeping = Keeping::new(store, id.clone(), record);
        keeping.unsaid = unsaid;
        Some(keeping)
    }

    /// A `keep`: `request` is how the terminal of `id` in `sockets`, whose shell is `pid` and
    /// whose stream began at `base`, is to be started again. `directory` is where the shell
    /// is, when that can be told. A record already being written goes on with the new
    /// request; one that cannot be written at all is not kept.
    pub(crate) fn say(
        this: &mut Option<Keeping>,
        id: &SessionId,
        sockets: &Path,
        (pid, base): (u32, u64),
        mut request: NewSession,
        directory: Option<Vec<u8>>,
    ) -> io::Result<()> {
        let fresh = this.is_none();
        let keeping = match this.take() {
            Some(keeping) => this.insert(keeping),
            None => {
                let Some(store) = Store::open() else {
                    return Ok(());
                };
                let known = store.request(id).ok().flatten();
                let record = Record {
                    sockets: sockets.to_owned(),
                    pid,
                    base,
                    request: known.map(|record| record.request).unwrap_or_default(),
                };
                this.insert(Keeping::new(store, id.clone(), record))
            }
        };
        // The directory and the label are kablo's to know: what the request names is not
        // taken.
        request.cwd = directory.or_else(|| keeping.record.request.cwd.take());
        request.label = sockdir::read_label(sockets, id);
        keeping.record = Record {
            sockets: sockets.to_owned(),
            pid,
            base,
            request,
        };
        let written = keeping.store.put_request(&keeping.id, &keeping.record);
        keeping.unsaid = written.is_err();
        keeping.store.touch(&keeping.id);
        // A full disk, or a record a later kablo wrote: nothing of it is to be written or
        // removed by this one.
        if fresh && written.is_err() {
            *this = None;
        }
        written
    }

    /// The next write keeps what the file has from before the screen's past: the screen has
    /// forgotten in memory alone, or comes from the journal and not from the relay before.
    pub(crate) fn hold_older(&mut self) {
        self.seek_older = true;
    }

    /// Output arrived: write once, a while from now.
    pub(crate) fn arm(&mut self, now: Instant) {
        if self.gone_at.is_none() {
            self.due.get_or_insert(now + self.after);
        }
    }

    /// The program ended.
    pub(crate) fn ended(&mut self, now: Instant) {
        self.due = None;
        self.gone_at.get_or_insert(now + FORGET_AFTER);
    }

    /// Whether the program ended and its record is still to go.
    pub(crate) fn is_ending(&self) -> bool {
        self.gone_at.is_some()
    }

    /// How long a `poll` may wait at `now`: for ever unless something is due.
    pub(crate) fn timeout(&self, now: Instant) -> Option<Duration> {
        [self.due, self.gone_at]
            .into_iter()
            .flatten()
            .min()
            .map(|at| at.saturating_duration_since(now))
    }

    /// Whether the screen is due to be written at `now`; due once.
    pub(crate) fn fire(&mut self, now: Instant) -> bool {
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
            return true;
        }
        false
    }

    /// Whether the program ended long enough ago for its record to go.
    pub(crate) fn is_gone(&self, now: Instant) -> bool {
        self.gone_at.is_some_and(|at| at <= now)
    }

    /// The resume record kept with the terminal.
    pub(crate) fn resume_record(&self) -> Option<resume::Record> {
        self.store.resume_record(&self.id).ok()?
    }

    /// Keeps `record` with the terminal, or takes away the one there, at once. A terminal
    /// whose program ended is not written any more.
    pub(crate) fn put_resume(&mut self, record: Option<&resume::Record>) {
        if self.gone_at.is_some() {
            return;
        }
        // A write that fails leaves what was there; the next report tries again.
        let _ = self.store.put_resume(&self.id, record);
    }

    /// Removes the record.
    pub(crate) fn remove(self) {
        self.store.remove(&self.id);
    }

    /// Writes `screen` as it is now, and the record if the shell moved to another directory
    /// or the terminal's label changed. A terminal that ended is not written any more. A
    /// write that fails leaves what was there; the next one tries again.
    pub(crate) fn write(&mut self, screen: &kablo_screen::Screen, directory: Option<Vec<u8>>) {
        self.due = None;
        if self.gone_at.is_some() {
            return;
        }
        let mut changed = self.unsaid;
        if let Some(directory) = directory
            && self.record.request.cwd.as_ref() != Some(&directory)
        {
            self.record.request.cwd = Some(directory);
            changed = true;
        }
        let label = sockdir::read_label(&self.record.sockets, &self.id);
        if self.record.request.label != label {
            self.record.request.label = label;
            changed = true;
        }
        if changed {
            self.unsaid = self.store.put_request(&self.id, &self.record).is_err();
        }
        self.store.touch(&self.id);
        let mut change = screen.keep(&mut self.keeper, SCREEN_LIMIT);
        if std::mem::take(&mut self.seek_older)
            && let Ok(Some(mut kept)) = self.store.screen(&self.id)
        {
            let shown: Vec<Vec<u8>> = self.keeper.terminal_lines().map(<[u8]>::to_vec).collect();
            kept.lines.truncate(older_than(&kept.lines, &shown));
            self.keeper.hold(kept.lines);
            self.keeper.trim(&mut change, SCREEN_LIMIT);
            change.whole = true;
        }
        let size = screen.size();
        let _ = self
            .file
            .update(&self.store, &self.id, size, &change, &self.keeper);
    }

    /// The person forgot the past: the file says nothing at once.
    pub(crate) fn forget(&mut self, size: (u16, u16)) {
        self.keeper.clear();
        self.seek_older = false;
        let _ = self.file.forget(&self.store, &self.id, size);
    }
}

#[cfg(test)]
mod tests;
