//! Where sessions live: the socket directory and the sockets in it.
//!
//! Every session is a Unix socket, `<dir>/<id>.sock`, in one directory that
//! belongs to the user: `/tmp/kablo-<uid>/` unless `KABLO_DIR` names another.
//! The directory is created with mode 0700 and **checked** every time it is
//! used: it must be a directory (not a link to one), owned by the user this
//! process acts as, with exactly mode 0700. A directory that is not is
//! refused, not repaired: someone else may have made it so on purpose, and
//! putting a session socket in it would let them connect to the shell.
//! `$XDG_RUNTIME_DIR` is deliberately not used; it is removed when the user's
//! last login session ends, and sessions are meant to outlive that.

use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use kablo_proto::SessionId;
use kablo_proto::v1::{MAX_COLS, MAX_LABEL, MAX_ROWS};

use crate::sys;

/// The environment variable that names the socket directory.
pub const ENV_DIR: &str = "KABLO_DIR";

/// The longest socket path, in bytes, that `sockaddr_un` holds (with its NUL):
/// 104 on macOS, 108 on Linux.
#[cfg(target_os = "linux")]
pub const SUN_PATH: usize = 108;
/// The longest socket path, in bytes, that `sockaddr_un` holds (with its NUL):
/// 104 on macOS, 108 on Linux.
#[cfg(not(target_os = "linux"))]
pub const SUN_PATH: usize = 104;

/// The socket directory in force: `KABLO_DIR` when set and non-empty (it must
/// be absolute), else `/tmp/kablo-<uid>`.
pub fn socket_dir() -> io::Result<PathBuf> {
    match std::env::var_os(ENV_DIR) {
        Some(dir) if !dir.is_empty() => {
            let dir = PathBuf::from(dir);
            if dir.is_absolute() {
                Ok(dir)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{ENV_DIR} must be an absolute path"),
                ))
            }
        }
        _ => Ok(PathBuf::from(format!(
            "/tmp/kablo-{}",
            sys::effective_uid()
        ))),
    }
}

/// Creates `dir` with mode 0700 if it does not exist, then checks it.
pub fn ensure_dir(dir: &Path) -> io::Result<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    check_dir(dir)
}

/// Refuses a directory that is not a real directory, not ours, or not 0700.
pub fn check_dir(dir: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(dir)?;
    let refuse = |why: &str| {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the socket directory {} {why}", dir.display()),
        ))
    };
    if !meta.file_type().is_dir() {
        return refuse("is not a directory");
    }
    if meta.uid() != sys::effective_uid() {
        return refuse("belongs to another user");
    }
    if meta.mode() & 0o777 != 0o700 {
        return refuse("is not mode 0700");
    }
    Ok(())
}

/// The path of the socket of session `id` in `dir`.
pub fn socket_path(dir: &Path, id: &SessionId) -> PathBuf {
    dir.join(format!("{id}.sock"))
}

/// The sessions in `dir`: the ids of the `*.sock` files, sorted.
pub fn session_ids(dir: &Path) -> io::Result<Vec<SessionId>> {
    let mut ids = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(id) = name.strip_suffix(".sock")
            && let Ok(id) = SessionId::new(id)
        {
            ids.push(id);
        }
    }
    ids.sort();
    Ok(ids)
}

/// The path of the file that holds the label of session `id` in `dir`.
///
/// The file is the whole truth about a label: the relay keeps none of its own
/// and reads the file whenever it says how the session stands, so a label that
/// is changed, or that is there when the relay is replaced, is seen at once and
/// stays. It is made when a session is (see [`crate::launch::launch`]) and removed
/// when the session goes (the relay's last act), and its name does not end in
/// `.sock`, so [`session_ids`] does not take it for a session.
pub fn label_path(dir: &Path, id: &SessionId) -> PathBuf {
    dir.join(format!("{id}.label"))
}

/// The label of session `id` in `dir`: what the file says, cut at
/// [`kablo_proto::v1::MAX_LABEL`] bytes where a character ends and with what is
/// not UTF-8 replaced; `None` when there is no file, it cannot be read or it is
/// empty. A label that is missing is not an error, and neither is one that cannot
/// be read: the session is there all the same and `list` must show it.
pub fn read_label(dir: &Path, id: &SessionId) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(label_path(dir, id)).ok()?;
    // Longer than a label can be, whatever the file holds: it may have been
    // made by anyone who can write to the directory, which is the user.
    let mut bytes = Vec::new();
    file.take(4 * MAX_LABEL as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut end = text.len().min(MAX_LABEL);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let label = text.get(..end).unwrap_or_default();
    (!label.is_empty()).then(|| label.to_owned())
}

/// Gives session `id` in `dir` this label, replacing the one it has; an empty
/// label takes it away. The file is written under another name and renamed, so
/// that a relay that reads it at any moment finds a whole label, the old or the
/// new.
pub fn write_label(dir: &Path, id: &SessionId, label: &str) -> io::Result<()> {
    if label.is_empty() {
        return remove_label(dir, id);
    }
    if label.len() > MAX_LABEL {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("a label is at most {MAX_LABEL} bytes"),
        ));
    }
    write_whole(dir, &label_path(dir, id), "label", id, label.as_bytes())
}

/// `bytes` as the file `path`: written under another name in `dir` and renamed, so that whoever
/// reads it finds it whole, and readable by this user alone.
fn write_whole(
    dir: &Path,
    path: &Path,
    kind: &str,
    id: &SessionId,
    bytes: &[u8],
) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let scratch = dir.join(format!(".{id}.{kind}.{}", std::process::id()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&scratch)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| std::fs::rename(&scratch, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&scratch);
    }
    written
}

/// The file a shell reads the command it brings back from.
pub fn run_path(dir: &Path, id: &SessionId) -> PathBuf {
    dir.join(format!("{id}.run"))
}

/// Writes the command `argv`, one argument a line (none has a control character in it), for
/// the shell of session `id` to read and remove.
pub fn write_run(dir: &Path, id: &SessionId, argv: &[Vec<u8>]) -> io::Result<PathBuf> {
    let mut bytes = Vec::new();
    for word in argv {
        bytes.extend_from_slice(word);
        bytes.push(b'\n');
    }
    let path = run_path(dir, id);
    write_whole(dir, &path, "run", id, &bytes)?;
    Ok(path)
}

/// Takes away a command that was not read.
pub fn remove_run(dir: &Path, id: &SessionId) {
    let _ = std::fs::remove_file(run_path(dir, id));
}

/// Takes away the label of session `id` in `dir`; one that is not there is
/// taken away already.
pub fn remove_label(dir: &Path, id: &SessionId) -> io::Result<()> {
    match std::fs::remove_file(label_path(dir, id)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The most a file of marks is read of: more than a relay's marks can be, whatever the file holds.
const MARKS_LIMIT: u64 = 4 * 1024 * 1024;

/// The file a relay that is replaced leaves the shell's marks in, for the relay that takes over
/// (`kablo_screen::Screen::marks_left`). It holds where in the stream the marks reach, a line in
/// decimal, then the marks. It stands from the moment the first relay lets go until the next is
/// told to go on; its name does not end in `.sock`, so [`session_ids`] does not take it for a
/// session.
pub fn marks_path(dir: &Path, id: &SessionId) -> PathBuf {
    dir.join(format!("{id}.marks"))
}

/// Leaves `marks`, which reach `offset` of the stream, for the relay that takes over session `id`.
pub fn write_marks(dir: &Path, id: &SessionId, offset: u64, marks: &[u8]) -> io::Result<()> {
    let mut bytes = format!("{offset}\n").into_bytes();
    bytes.extend_from_slice(marks);
    write_whole(dir, &marks_path(dir, id), "marks", id, &bytes)
}

/// Takes what a relay left for this one: where the marks reach and the marks. The file goes
/// whatever it holds; one that is not what [`write_marks`] writes says nothing.
pub fn take_marks(dir: &Path, id: &SessionId) -> Option<(u64, Vec<u8>)> {
    use std::io::Read;
    let path = marks_path(dir, id);
    let file = std::fs::File::open(&path).ok()?;
    let mut bytes = Vec::new();
    let read = file.take(MARKS_LIMIT).read_to_end(&mut bytes);
    let _ = std::fs::remove_file(&path);
    read.ok()?;
    let end = bytes.iter().position(|&byte| byte == b'\n')?;
    let offset = std::str::from_utf8(bytes.get(..end)?).ok()?.parse().ok()?;
    Some((offset, bytes.get(end + 1..)?.to_vec()))
}

/// The most of a screen a relay leaves, and the most a file of one is believed to hold: a screen
/// with more in it is not left, and the next relay builds its own from what the journal holds.
/// A full scrollback of the default 2 000 rows, 160 columns wide, is a third of a megabyte.
pub const SCREEN_LIMIT: usize = 64 * 1024 * 1024;

/// How a file of a screen begins: what it is, and the version of what follows.
const SCREEN_MAGIC: &str = "kablo-screen 1";

/// The longest first line of a file of a screen: the magic and six numbers.
const SCREEN_HEADER: usize = 128;

/// The screen a relay that is replaced leaves for the relay that takes over
/// (`kablo_screen::Screen::leave`), and where in the stream it stood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftScreen {
    /// The offset after the last byte of the stream the screen had been given.
    pub offset: u64,
    /// The size the screen was, which `bytes` are written for.
    pub columns: u16,
    /// The size the screen was, which `bytes` are written for.
    pub rows: u16,
    /// A forget of the scrollback waits for the program to leave the alternate screen.
    pub forgetting: bool,
    /// The end of the last stretch of the stream, up to `offset`, that held a question the
    /// terminal had an answer for: the next relay does not read that part again to find it.
    pub last_reply: u64,
    /// The screen as bytes that build it, without the shell's marks.
    pub bytes: Vec<u8>,
    /// Left of a terminal that is started again, not by a relay that is replaced: the new
    /// relay's journal is empty and its stream begins at `offset`.
    pub revived: bool,
}

/// The file a relay that is replaced leaves its screen in, beside its marks ([`marks_path`]):
/// what the stream the next relay can still read may no longer say (the alternate screen a
/// program moved to, the modes it set and the title it gave long ago). It holds one line (what
/// it is, the offset, the size, whether a forget waits, where the last answered question ended
/// and how many bytes follow) and then the screen. It stands from the moment the first relay lets go until the next is told to go
/// on, and holds what the terminal shows and its scrollback, never the line the person is typing:
/// that is a mark, and marks are not in it. Its name does not end in `.sock`.
pub fn screen_path(dir: &Path, id: &SessionId) -> PathBuf {
    dir.join(format!("{id}.screen"))
}

/// Leaves `left` for the relay that takes over session `id`. A screen over [`SCREEN_LIMIT`] is
/// not left.
pub fn write_screen(dir: &Path, id: &SessionId, left: &LeftScreen) -> io::Result<()> {
    if left.bytes.len() > SCREEN_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the screen is more than a file of one holds",
        ));
    }
    let revived = if left.revived { " revived" } else { "" };
    let mut bytes = format!(
        "{SCREEN_MAGIC} {} {} {} {} {} {}{revived}\n",
        left.offset,
        left.columns,
        left.rows,
        u8::from(left.forgetting),
        left.last_reply,
        left.bytes.len()
    )
    .into_bytes();
    bytes.extend_from_slice(&left.bytes);
    write_whole(dir, &screen_path(dir, id), "screen", id, &bytes)
}

/// Takes the screen a relay left for this one. The file goes whatever it holds, and so does
/// what a relay that was stopped while it wrote one left under another name; a file that is not
/// what [`write_screen`] writes, whole, says nothing.
pub fn take_screen(dir: &Path, id: &SessionId) -> Option<LeftScreen> {
    use std::io::Read;
    let path = screen_path(dir, id);
    let opened = std::fs::File::open(&path);
    let mut bytes = Vec::new();
    let read = opened.and_then(|file| {
        file.take((SCREEN_LIMIT + SCREEN_HEADER + 1) as u64)
            .read_to_end(&mut bytes)
    });
    remove_screen(dir, id);
    read.ok()?;
    let end = bytes.iter().position(|&byte| byte == b'\n')?;
    let header = std::str::from_utf8(bytes.get(..end)?).ok()?;
    let mut fields = header.strip_prefix(SCREEN_MAGIC)?.split(' ');
    // The magic is followed by a space: what `split` gives first is empty.
    if fields.next() != Some("") {
        return None;
    }
    let offset = fields.next()?.parse().ok()?;
    let columns: u16 = fields.next()?.parse().ok()?;
    let rows: u16 = fields.next()?.parse().ok()?;
    let forgetting = match fields.next()? {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    let last_reply = fields.next()?.parse().ok()?;
    let length: usize = fields.next()?.parse().ok()?;
    let screen = bytes.get(end + 1..)?;
    let sized = (1..=MAX_COLS).contains(&columns) && (1..=MAX_ROWS).contains(&rows);
    let revived = match fields.next() {
        None => false,
        Some("revived") => true,
        Some(_) => return None,
    };
    if fields.next().is_some() || !sized || length > SCREEN_LIMIT || screen.len() != length {
        return None;
    }
    Some(LeftScreen {
        offset,
        columns,
        rows,
        forgetting,
        last_reply,
        bytes: screen.to_vec(),
        revived,
    })
}

/// Takes away the screen a relay left for session `id`, and what a relay that was stopped
/// while it wrote one left under another name ([`write_whole`]): nobody comes for either.
pub fn remove_screen(dir: &Path, id: &SessionId) {
    let _ = std::fs::remove_file(screen_path(dir, id));
    let unfinished = format!(".{id}.screen.");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(&unfinished))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The name every mailbox starts with. The rest is the pid of the bridge that
/// keeps it, and there is no `.sock` at the end: [`session_ids`] reads that
/// ending as a session, and a mailbox is not one.
const MAILBOX_PREFIX: &str = "mail-";

/// The path of the mailbox of the bridge `pid` in `dir`: the socket a program
/// on the server connects to in order to talk to the app that bridge carries.
pub fn mailbox_path(dir: &Path, pid: u32) -> PathBuf {
    dir.join(format!("{MAILBOX_PREFIX}{pid}"))
}

/// A mailbox in the socket directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxFile {
    /// The bridge that keeps it.
    pub pid: u32,
    /// Where it is.
    pub path: PathBuf,
}

/// The mailboxes in `dir` whose bridge is running, by pid. One whose bridge is
/// gone (no process has its pid) was left by a bridge that was killed, and is
/// removed.
///
/// That is the whole test of whether a mailbox is stale. Whether the bridge
/// answers is not: a bridge that is new, or busy, is slow to accept, and a
/// refused connection would send the one who tried to delete the name of a
/// bridge that is there.
pub fn mailboxes(dir: &Path) -> io::Result<Vec<MailboxFile>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(mailbox_pid) else {
            continue;
        };
        if sys::process_exists(pid) {
            found.push(MailboxFile {
                pid,
                path: entry.path(),
            });
        } else {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    found.sort_by_key(|mailbox| mailbox.pid);
    Ok(found)
}

/// The pid in the name of a mailbox, if `name` is one: `mail-` and the number
/// written as [`mailbox_path`] writes it, and nothing else.
fn mailbox_pid(name: &str) -> Option<u32> {
    let number = name.strip_prefix(MAILBOX_PREFIX)?;
    let pid: u32 = number.parse().ok()?;
    (pid > 0 && number == pid.to_string()).then_some(pid)
}

/// Binds the socket of a new session. A socket file left behind by a session
/// that no longer exists (nothing answers on it) is replaced; one that
/// answers is [`io::ErrorKind::AddrInUse`].
pub fn listen(path: &Path) -> io::Result<UnixListener> {
    use std::os::unix::ffi::OsStrExt;
    let len = path.as_os_str().as_bytes().len();
    if len >= SUN_PATH {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "the socket path {} is {len} bytes; a Unix socket path holds at most {}",
                path.display(),
                SUN_PATH - 1
            ),
        ));
    }
    match UnixListener::bind(path) {
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            match UnixStream::connect(path) {
                Ok(_) => return Err(e),
                Err(c) if c.kind() == io::ErrorKind::ConnectionRefused => {}
                Err(c) if c.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err(e),
            }
            std::fs::remove_file(path)?;
            UnixListener::bind(path)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(format!("/tmp/kt-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn left(bytes: &[u8]) -> LeftScreen {
        LeftScreen {
            offset: 42,
            columns: 80,
            rows: 24,
            forgetting: true,
            last_reply: 7,
            bytes: bytes.to_vec(),
            revived: false,
        }
    }

    #[test]
    fn a_screen_left_for_the_next_relay_is_taken_once_whole_and_read_by_this_user_alone() {
        let dir = scratch("screen");
        std::fs::create_dir_all(&dir).unwrap();
        let id = SessionId::new("shown").unwrap();
        assert_eq!(take_screen(&dir, &id), None, "none left");
        // A line break and the magic in the screen itself are the screen's.
        let screen = left(b"\x1b[?1049hrows\nkablo-screen 1 0 0 0 0 0 0\nmore");
        write_screen(&dir, &id, &screen).unwrap();
        let mode = std::fs::metadata(screen_path(&dir, &id))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(take_screen(&dir, &id), Some(screen));
        assert_eq!(take_screen(&dir, &id), None, "taken");
        // The screen of a terminal that is started again says so.
        let again = LeftScreen {
            offset: 1 << 40,
            revived: true,
            ..left(b"rows")
        };
        write_screen(&dir, &id, &again).unwrap();
        assert_eq!(take_screen(&dir, &id), Some(again));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_is_not_a_whole_screen_says_nothing_and_goes_all_the_same() {
        let dir = scratch("screen-odd");
        std::fs::create_dir_all(&dir).unwrap();
        let id = SessionId::new("shown").unwrap();
        for odd in [
            // Cut short, longer than it says, of another version, of no size, not a screen.
            &b"kablo-screen 1 42 80 24 0 7 9\nshort"[..],
            b"kablo-screen 1 42 80 24 0 7 2\nlonger",
            b"kablo-screen 2 42 80 24 0 7 5\nrows!",
            b"kablo-screen 1 42 0 24 0 7 5\nrows!",
            b"kablo-screen 1 42 80 24 2 7 5\nrows!",
            b"kablo-screen 1 42 80 24 0 7 5 7\nrows!",
            b"kablo-screen 1 42 80 24 0 5\nrows!",
            b"kablo-screen 1 42 80 24 0 7 5",
            b"42\n\x1b]133;C\x07",
        ] {
            std::fs::write(screen_path(&dir, &id), odd).unwrap();
            assert_eq!(
                take_screen(&dir, &id),
                None,
                "{:?}",
                String::from_utf8_lossy(odd)
            );
            assert!(!screen_path(&dir, &id).exists(), "it goes all the same");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_relay_stopped_while_it_wrote_a_screen_left_goes_with_the_screen() {
        let dir = scratch("screen-half");
        std::fs::create_dir_all(&dir).unwrap();
        let (id, other) = (
            SessionId::new("p1").unwrap(),
            SessionId::new("p13").unwrap(),
        );
        let half = dir.join(".p1.screen.4242");
        let of_another = dir.join(".p13.screen.4242");
        let its_marks = dir.join(".p1.marks.4242");
        for path in [&half, &of_another, &its_marks] {
            std::fs::write(path, "kablo-screen 1 42 80 24 0 7 99\nhalf").unwrap();
        }
        write_screen(&dir, &other, &left(b"rows")).unwrap();
        assert_eq!(take_screen(&dir, &id), None);
        assert!(!half.exists());
        assert!(
            of_another.exists() && its_marks.exists(),
            "not this screen's"
        );
        assert_eq!(take_screen(&dir, &other), Some(left(b"rows")));
        assert!(!of_another.exists());
        std::fs::write(&half, "half").unwrap();
        remove_screen(&dir, &id);
        assert!(!half.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_screen_over_the_limit_is_not_left() {
        let dir = scratch("screen-big");
        std::fs::create_dir_all(&dir).unwrap();
        let id = SessionId::new("shown").unwrap();
        let big = left(&vec![b'x'; SCREEN_LIMIT + 1]);
        assert!(write_screen(&dir, &id, &big).is_err());
        assert!(!screen_path(&dir, &id).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn marks_left_for_the_next_relay_are_taken_once_and_a_file_that_is_not_theirs_says_nothing() {
        let dir = scratch("marks");
        std::fs::create_dir_all(&dir).unwrap();
        let id = SessionId::new("marked").unwrap();
        assert_eq!(take_marks(&dir, &id), None, "none left");
        write_marks(&dir, &id, 42, b"\x1b]133;C\x07\nmore").unwrap();
        let mode = std::fs::metadata(marks_path(&dir, &id))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            take_marks(&dir, &id),
            Some((42, b"\x1b]133;C\x07\nmore".to_vec()))
        );
        assert_eq!(take_marks(&dir, &id), None, "taken");
        std::fs::write(marks_path(&dir, &id), "not a number\nmarks").unwrap();
        assert_eq!(take_marks(&dir, &id), None);
        assert!(!marks_path(&dir, &id).exists(), "it goes all the same");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_directory_is_private_and_a_private_one_passes() {
        let dir = scratch("sd-ok");
        ensure_dir(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
        ensure_dir(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_directory_that_is_not_private_is_refused_and_left_alone() {
        let dir = scratch("sd-open");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = ensure_dir(&dir).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            std::fs::metadata(&dir).unwrap().mode() & 0o777,
            0o755,
            "not repaired"
        );
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o770)).unwrap();
        assert!(check_dir(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_link_to_a_private_directory_is_refused() {
        let real = scratch("sd-real");
        let link = scratch("sd-link");
        ensure_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(check_dir(&link).is_err());
        std::fs::remove_file(&link).unwrap();
        std::fs::remove_dir_all(&real).unwrap();
    }

    #[test]
    fn a_directory_that_is_not_ours_is_refused() {
        // `/` is owned by root and not 0700 on every system the tests run on.
        assert!(check_dir(Path::new("/")).is_err());
    }

    /// The file a session that was killed leaves behind: a stream socket that
    /// was bound and nothing listens on. (Made by hand, because dropping a
    /// listener in a test that runs beside others can race with a child that
    /// another test forked and that still holds the descriptor.)
    fn leave_a_stale_socket(path: &Path) {
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: plain socket calls on values owned by this frame.
        unsafe {
            let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
            assert!(fd >= 0);
            let mut addr: libc::sockaddr_un = std::mem::zeroed();
            addr.sun_family = libc::AF_UNIX as _;
            for (slot, byte) in addr.sun_path.iter_mut().zip(path.as_os_str().as_bytes()) {
                *slot = *byte as _;
            }
            let status = libc::bind(
                fd,
                (&raw const addr).cast(),
                size_of::<libc::sockaddr_un>() as libc::socklen_t,
            );
            assert_eq!(status, 0);
            libc::close(fd);
        }
    }

    #[test]
    fn a_stale_socket_is_replaced_and_a_live_one_is_not() {
        let dir = scratch("sd-sock");
        ensure_dir(&dir).unwrap();
        let stale = socket_path(&dir, &SessionId::new("stale").unwrap());
        leave_a_stale_socket(&stale);
        assert!(stale.exists());
        let replaced = listen(&stale).unwrap();
        let err = listen(&stale).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse, "now it answers");
        drop(replaced);
        assert_eq!(session_ids(&dir).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The pid of a process that has ended and been waited for.
    fn a_pid_that_is_gone() -> u32 {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    #[test]
    fn a_mailbox_is_stale_when_its_bridge_is_gone_and_not_when_it_is_only_silent() {
        let dir = scratch("sd-mail");
        ensure_dir(&dir).unwrap();
        let gone = a_pid_that_is_gone();
        let stale = mailbox_path(&dir, gone);
        let silent = mailbox_path(&dir, std::process::id());
        // Both are sockets nobody accepts on; only the pid tells them apart.
        leave_a_stale_socket(&stale);
        leave_a_stale_socket(&silent);
        // Names that are not mailboxes are left where they are.
        let others = ["mail-0", "mail-007", "mail-1x", "mail-", "mailbox"];
        for name in others {
            std::fs::write(dir.join(name), "").unwrap();
        }

        let found = mailboxes(&dir).unwrap();
        assert_eq!(
            found,
            vec![MailboxFile {
                pid: std::process::id(),
                path: silent.clone()
            }]
        );
        assert!(!stale.exists(), "the stale one is removed");
        assert!(silent.exists(), "one that does not answer is not stale");
        for name in others {
            assert!(dir.join(name).exists(), "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mailbox_is_not_a_session() {
        let dir = scratch("sd-mail-ids");
        ensure_dir(&dir).unwrap();
        leave_a_stale_socket(&mailbox_path(&dir, std::process::id()));
        assert!(session_ids(&dir).unwrap().is_empty());
        let session = socket_path(&dir, &SessionId::new("mail-5").unwrap());
        leave_a_stale_socket(&session);
        assert_eq!(session_ids(&dir).unwrap().len(), 1);
        assert_eq!(
            mailboxes(&dir).unwrap().len(),
            1,
            "a session is not a mailbox"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_path_too_long_for_a_socket_is_named_as_such() {
        let long = PathBuf::from(format!("/tmp/{}/x.sock", "d".repeat(200)));
        let err = listen(&long).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("at most"));
    }

    #[test]
    fn a_label_is_written_whole_read_back_and_taken_away() {
        let dir = scratch("sd-label");
        ensure_dir(&dir).unwrap();
        let id = SessionId::new("build").unwrap();
        assert_eq!(read_label(&dir, &id), None, "no file is no label");
        write_label(&dir, &id, "the build").unwrap();
        assert_eq!(read_label(&dir, &id).as_deref(), Some("the build"));
        write_label(&dir, &id, "the tests").unwrap();
        assert_eq!(read_label(&dir, &id).as_deref(), Some("the tests"));
        assert_eq!(
            std::fs::metadata(label_path(&dir, &id)).unwrap().mode() & 0o777,
            0o600
        );
        // Only the file is left: the scratch name it was written under is gone.
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["build.label"]);
        assert!(session_ids(&dir).unwrap().is_empty(), "not a session");
        write_label(&dir, &id, "").unwrap();
        assert_eq!(read_label(&dir, &id), None);
        assert!(!label_path(&dir, &id).exists());
        remove_label(&dir, &id).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_label_file_that_is_too_long_or_not_text_is_cut_to_what_a_label_can_be() {
        let dir = scratch("sd-label-cut");
        ensure_dir(&dir).unwrap();
        let id = SessionId::new("odd").unwrap();
        // Two bytes a character: the 64th byte is the middle of one.
        std::fs::write(label_path(&dir, &id), "é".repeat(40)).unwrap();
        assert_eq!(read_label(&dir, &id), Some("é".repeat(32)));
        std::fs::write(label_path(&dir, &id), vec![b'x'; 10_000]).unwrap();
        assert_eq!(read_label(&dir, &id), Some("x".repeat(MAX_LABEL)));
        std::fs::write(label_path(&dir, &id), b"a\xffb").unwrap();
        assert_eq!(read_label(&dir, &id).as_deref(), Some("a\u{fffd}b"));
        std::fs::write(label_path(&dir, &id), b"").unwrap();
        assert_eq!(read_label(&dir, &id), None, "an empty file is no label");
        let too_long = "x".repeat(MAX_LABEL + 1);
        assert!(write_label(&dir, &id, &too_long).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
