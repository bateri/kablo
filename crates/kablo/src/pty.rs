//! The terminal and the shell that runs in it.
//!
//! The warden opens a pseudo-terminal pair, starts the program on the slave
//! side as the leader of a new session with the slave as its controlling
//! terminal, and closes its own copy of the slave so that the master sees the
//! end of the program's output. The master stays non-blocking and
//! close-on-exec in every process that holds it.

use std::ffi::{CStr, OsStr};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};

use kablo_proto::v1::{Exit, NewSession, Size};

use crate::{resume, sys};

/// The size of a terminal nobody asked a size for.
pub const DEFAULT_SIZE: Size = Size {
    cols: 80,
    rows: 24,
    xpixel: 0,
    ypixel: 0,
};

/// Both sides of a new terminal.
#[derive(Debug)]
pub struct Pty {
    /// The side the keeper reads and writes.
    pub master: OwnedFd,
    /// The side the program gets.
    pub slave: OwnedFd,
}

/// What macOS answers when it gave two processes that opened a terminal at once the same free one:
/// its own word for "open it again" (`EREDRIVEOPEN` in xnu), which it mostly minds itself and lets
/// out now and then. Not in the SDK's `errno.h`, and no error number of any other system.
const OPEN_AGAIN: i32 = -6;

/// How often a terminal is asked for again, a millisecond apart. The second time was enough in 65
/// of 66 and the third in the other (2026-12-22, 32 processes at it at once).
const OPENS: u32 = 50;

/// Opens a terminal with `open`, again while the system says [`OPEN_AGAIN`]. Any other error is
/// told at once: a Mac that has no terminal left (`ENXIO`) has none a millisecond later either.
fn opened<T>(mut open: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 1..OPENS {
        match open() {
            Err(error) if error.raw_os_error() == Some(OPEN_AGAIN) => {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            done => return done,
        }
    }
    open()
}

/// Opens a terminal of `size`.
pub fn open(size: Size) -> io::Result<Pty> {
    let raw = opened(|| {
        // SAFETY: no pointers; the result is checked.
        sys::cvt(unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY) })
    })?;
    // SAFETY: a descriptor just returned to us, owned from here.
    let master = unsafe { OwnedFd::from_raw_fd(raw) };
    // Explicitly: `posix_openpt` honours `O_CLOEXEC` on Linux only.
    sys::set_cloexec(master.as_raw_fd())?;
    sys::set_nonblocking(master.as_raw_fd())?;
    // SAFETY: `master` is an open pseudo-terminal master.
    sys::cvt(unsafe { libc::grantpt(master.as_raw_fd()) })?;
    // SAFETY: as above.
    sys::cvt(unsafe { libc::unlockpt(master.as_raw_fd()) })?;
    let name = slave_name(&master)?;
    // SAFETY: `name` is a C string for the call.
    let raw = sys::cvt(unsafe {
        libc::open(
            name.as_ptr(),
            libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
        )
    })?;
    // SAFETY: a descriptor just returned to us, owned from here.
    let slave = unsafe { OwnedFd::from_raw_fd(raw) };
    sys::set_window_size(master.as_fd(), size)?;
    utf8_input(&slave);
    Ok(Pty { master, slave })
}

/// The device number of the terminal of `master`, as [`sys::lineage`] spells a
/// controlling terminal; `None` when it cannot be read.
pub(crate) fn terminal_device(master: BorrowedFd<'_>) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let name = slave_name(master).ok()?;
    let device = std::fs::metadata(OsStr::from_bytes(name.to_bytes()))
        .ok()?
        .rdev();
    // Linux says the number in `/proc/<pid>/stat` in another layout than `stat`.
    #[cfg(target_os = "linux")]
    let number = {
        let (major, minor) = (libc::major(device), libc::minor(device));
        u64::from((minor & 0xff) | (major << 8) | ((minor & !0xff) << 12))
    };
    #[cfg(not(target_os = "linux"))]
    let number = u64::from(device as u32);
    Some(number)
}

/// The path of the slave side of `master`.
#[cfg(target_os = "linux")]
fn slave_name(master: impl AsFd) -> io::Result<std::ffi::CString> {
    let mut buf = [0 as libc::c_char; 128];
    // SAFETY: `buf` is a writable buffer of the length passed.
    let status =
        unsafe { libc::ptsname_r(master.as_fd().as_raw_fd(), buf.as_mut_ptr(), buf.len()) };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status));
    }
    // SAFETY: `ptsname_r` wrote a NUL-terminated string into `buf`.
    Ok(unsafe { CStr::from_ptr(buf.as_ptr()) }.to_owned())
}

/// The path of the slave side of `master`.
#[cfg(not(target_os = "linux"))]
fn slave_name(master: impl AsFd) -> io::Result<std::ffi::CString> {
    // SAFETY: `ptsname` returns a pointer into static storage (or null); it
    // is copied at once, and the keeper is a single thread.
    let name = unsafe { libc::ptsname(master.as_fd().as_raw_fd()) };
    if name.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a non-null result is a NUL-terminated string.
    Ok(unsafe { CStr::from_ptr(name) }.to_owned())
}

/// Throws away the input the program has not read: what was typed to the terminal and is
/// still waiting in it. The flush is made on the program's side of the terminal, opened
/// here for the moment (it becomes nobody's controlling terminal and the open waits for
/// nobody) and closed again, because the master side cannot do it on both systems:
/// `tcflush(TCIFLUSH)` on a master drops the program's input on macOS and the program's
/// *output* on Linux, where no flush on the master reaches the program's input at all.
/// The program's side is not kept open: a terminal whose program's side somebody holds
/// never shows its master that the program has ended.
///
/// An error means the program's side could not be opened or flushed because it is gone,
/// and then nobody is left to read anything.
pub fn drop_unread_input(master: BorrowedFd<'_>) -> io::Result<()> {
    let slave = own_slave(master)?;
    // SAFETY: `slave` is an open terminal.
    sys::cvt(unsafe { libc::tcflush(slave.as_raw_fd(), libc::TCIFLUSH) }).map(drop)
}

/// The program's side of the terminal of `master`, opened again for this process alone: it
/// becomes nobody's controlling terminal, and neither its opening nor its closing waits.
fn own_slave(master: BorrowedFd<'_>) -> io::Result<OwnedFd> {
    let name = slave_name(master)?;
    // SAFETY: `name` is a C string for the call.
    let raw = sys::cvt(unsafe {
        libc::open(
            name.as_ptr(),
            libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    })?;
    // SAFETY: a descriptor just returned to us, owned from here.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

/// What the keeper of `master` holds for as long as the program lives, so that what the program
/// says last is read: the program's side of the terminal, on macOS.
///
/// macOS throws away what a terminal still has for its master when the last descriptor of the
/// program's side closes. A program that writes and exits at once closes it itself, and its last
/// words were lost in one of a hundred on a quiet Mac and in one of fifteen on a busy one
/// (2026-12-22); a shell opens its terminal once more for itself and loses none. With this one
/// open the program's own is not the last, and the system keeps the program from ending until
/// what it wrote has been read: its end is seen after its output.
///
/// So it is let go of before the program is made to end: a program whose output nobody reads
/// does not end while this is held, killed or not. When the program has ended there is nothing
/// left of it, as the system closes a terminal to everyone when its session is over.
///
/// `None` on Linux, which gives the master all that was written and only then the end, and where
/// that end would not come while this is open. `None` too if it cannot be opened: the terminal
/// is then as it is without.
pub fn hold(master: BorrowedFd<'_>) -> Option<OwnedFd> {
    if cfg!(target_os = "macos") {
        own_slave(master).ok()
    } else {
        None
    }
}

/// Tells the line discipline the input is UTF-8, so that erasing a character
/// erases a whole one. A failure leaves the default, which is only less
/// polite.
fn utf8_input(slave: &OwnedFd) {
    // SAFETY: an all-zero `termios` is valid; `tcgetattr` fills it.
    let mut attrs: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: `slave` is open and `attrs` a valid out-pointer.
    if unsafe { libc::tcgetattr(slave.as_raw_fd(), &raw mut attrs) } != 0 {
        return;
    }
    attrs.c_iflag |= libc::IUTF8;
    // SAFETY: `slave` is open and `attrs` a valid input.
    unsafe { libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &raw const attrs) };
}

/// Starts the program of `request` on the terminal whose slave side is
/// `slave`: the user's login shell when the request names no program.
///
/// The environment is the keeper's own, with `TERM` and `COLORTERM` set to
/// what a modern terminal has (the request may override them), then the
/// request's variables. A program resume token is never passed on: the
/// terminal the keeper runs under, or the request, may hold one of another
/// terminal. The program never sees a descriptor the keeper holds: all of them
/// are close-on-exec.
pub fn spawn(slave: &OwnedFd, request: &NewSession) -> io::Result<Child> {
    spawn_with_token(slave, request, None)
}

/// [`spawn`], with the token of this terminal's resume reports in the
/// program's environment.
pub(crate) fn spawn_with_token(
    slave: &OwnedFd,
    request: &NewSession,
    token: Option<&str>,
) -> io::Result<Child> {
    let mut command = match request.argv.split_first() {
        Some((program, args)) => {
            let mut command = Command::new(OsStr::from_bytes(program));
            command.args(args.iter().map(|a| OsStr::from_bytes(a)));
            command
        }
        None => {
            let shell = login_shell(&request.env);
            let mut command = Command::new(OsStr::from_bytes(&shell));
            // A login shell is told so by a leading dash in its name.
            let name = shell.rsplit(|&b| b == b'/').next().unwrap_or(&shell);
            let mut dashed = vec![b'-'];
            dashed.extend_from_slice(name);
            command.arg0(OsStr::from_bytes(&dashed));
            command
        }
    };
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    // Only a request that starts a terminal again names a command to bring back: what this
    // process inherited is of another terminal.
    command.env_remove(resume::RUN_FILE_VAR);
    for (name, value) in &request.env {
        command.env(OsStr::from_bytes(name), OsStr::from_bytes(value));
    }
    match token {
        Some(token) => command.env(resume::TOKEN_VAR, token),
        None => command.env_remove(resume::TOKEN_VAR),
    };
    if let Some(cwd) = &request.cwd {
        command.current_dir(OsStr::from_bytes(cwd));
        // A shell takes `PWD` only if it names the directory it is in.
        if cwd.first() == Some(&b'/') {
            command.env("PWD", OsStr::from_bytes(cwd));
        }
    }
    command
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave.try_clone()?));
    // SAFETY: the closure runs between `fork` and `exec` and only calls
    // async-signal-safe functions (`signal`, `setsid`, `ioctl`).
    unsafe {
        command.pre_exec(|| {
            // Signals the starter of the keeper left ignored (`nohup kablo
            // new`, a background job of a script) stay ignored through every
            // `exec`: a shell that shrugs off a hang-up cannot be terminated.
            for signal in INHERITED_SIGNALS {
                libc::signal(signal, libc::SIG_DFL);
            }
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            // Standard input is the slave by now: make it the controlling
            // terminal of the new session.
            if libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn()
}

/// The signals a shell or a command starts with the default action for,
/// whatever the keeper inherited.
pub const INHERITED_SIGNALS: [libc::c_int; 10] = [
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTERM,
    libc::SIGTSTP,
    libc::SIGTTIN,
    libc::SIGTTOU,
    libc::SIGALRM,
    libc::SIGCHLD,
    libc::SIGPIPE,
];

/// The shell to run when the request names no program: its own `SHELL`, the
/// keeper's, the user's passwd entry, `/bin/sh`.
pub(crate) fn login_shell(request_env: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let named =
        |value: &[u8]| (!value.is_empty() && value.first() == Some(&b'/')).then(|| value.to_vec());
    if let Some((_, value)) = request_env.iter().rev().find(|(name, _)| name == b"SHELL")
        && let Some(shell) = named(value)
    {
        return shell;
    }
    if let Some(value) = std::env::var_os("SHELL")
        && let Some(shell) = named(value.as_bytes())
    {
        return shell;
    }
    passwd_shell()
        .and_then(|shell| named(&shell))
        .unwrap_or_else(|| b"/bin/sh".to_vec())
}

/// The shell in the user's passwd entry.
fn passwd_shell() -> Option<Vec<u8>> {
    sys::passwd().map(|entry| entry.shell)
}

/// How a program ended, as the protocol says it.
pub fn exit_of(status: ExitStatus) -> Exit {
    match (status.code(), status.signal()) {
        (Some(code), _) => Exit::Code(code),
        (None, Some(signal)) => Exit::Signal(signal),
        (None, None) => Exit::Code(-1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;

    fn read_until_end(master: &OwnedFd) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0u8; 256];
        loop {
            let mut set = [sys::want(master.as_raw_fd(), libc::POLLIN)];
            sys::poll(&mut set, Some(std::time::Duration::from_secs(10))).unwrap();
            // SAFETY: the buffer is valid for its length.
            let n = unsafe { libc::read(master.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                out.extend_from_slice(buf.get(..n as usize).unwrap());
            } else if n == 0 || io::Error::last_os_error().kind() != io::ErrorKind::WouldBlock {
                return out;
            }
        }
    }

    #[test]
    fn a_terminal_two_were_given_at_once_is_asked_for_again_and_a_mac_with_none_left_is_not() {
        let mut asked = 0;
        let third = opened(|| {
            asked += 1;
            match asked {
                3 => Ok(asked),
                _ => Err(io::Error::from_raw_os_error(OPEN_AGAIN)),
            }
        });
        assert_eq!(third.unwrap(), 3);

        let mut asked = 0;
        let none_left = opened(|| -> io::Result<()> {
            asked += 1;
            Err(io::Error::from_raw_os_error(libc::ENXIO))
        });
        assert_eq!(none_left.unwrap_err().raw_os_error(), Some(libc::ENXIO));
        assert_eq!(asked, 1);

        let mut asked = 0;
        let never = opened(|| -> io::Result<()> {
            asked += 1;
            Err(io::Error::from_raw_os_error(OPEN_AGAIN))
        });
        assert_eq!(never.unwrap_err().raw_os_error(), Some(OPEN_AGAIN));
        assert_eq!(asked, OPENS);
    }

    /// A program that says a word and ends, on a terminal that is held.
    fn a_word_and_the_end() -> (OwnedFd, Option<OwnedFd>, Child) {
        let pty = open(DEFAULT_SIZE).unwrap();
        let held = hold(pty.master.as_fd());
        let mut request = NewSession::default();
        request.argv = ["/bin/echo", "word"].map(|a| a.as_bytes().to_vec()).into();
        let child = spawn(&pty.slave, &request).unwrap();
        (pty.master, held, child)
    }

    #[test]
    fn what_a_program_says_last_is_there_however_late_it_is_read() {
        let (master, held, mut child) = a_word_and_the_end();
        // Without the hold macOS throws it away about 0.6 s after the program ended.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let mut buf = [0u8; 64];
        let n = sys::read_fd(master.as_fd(), &mut buf).unwrap();
        assert_eq!(buf.get(..n), Some(&b"word\r\n"[..]));
        assert!(child.wait().unwrap().success());
        drop(held);
        assert_eq!(read_until_end(&master), b"");
    }

    #[test]
    fn a_program_whose_last_words_nobody_reads_ends_once_the_terminal_is_let_go_of() {
        let (_master, held, mut child) = a_word_and_the_end();
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let ended = child.try_wait().unwrap().is_some();
        assert_eq!(
            ended,
            held.is_none(),
            "it ends by itself only where nothing is held"
        );
        drop(held);
        let since = std::time::Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(since.elapsed().as_secs() < 10, "it never ended");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_program_runs_with_the_terminal_as_its_own() {
        let pty = open(Size {
            cols: 100,
            rows: 30,
            xpixel: 0,
            ypixel: 0,
        })
        .unwrap();
        let mut request = NewSession::default();
        request.argv = vec![
            b"/bin/sh".to_vec(),
            b"-c".to_vec(),
            b"tty >/dev/null && stty size; echo $TERM $COLORTERM $X; exit 7".to_vec(),
        ];
        request.env = vec![(b"X".to_vec(), b"y".to_vec())];
        let mut child = spawn(&pty.slave, &request).unwrap();
        let Pty { master, slave } = pty;
        drop(slave);
        let output = String::from_utf8(read_until_end(&master)).unwrap();
        assert!(output.contains("30 100"), "{output:?}");
        assert!(output.contains("xterm-256color truecolor y"), "{output:?}");
        assert_eq!(exit_of(child.wait().unwrap()), Exit::Code(7));
        assert_eq!(sys::window_size(master.as_fd()).unwrap().cols, 100);
    }

    #[test]
    fn a_signal_is_not_an_exit_code() {
        let pty = open(DEFAULT_SIZE).unwrap();
        let mut request = NewSession::default();
        request.argv = vec![b"/bin/sh".to_vec(), b"-c".to_vec(), b"kill -9 $$".to_vec()];
        let mut child = spawn(&pty.slave, &request).unwrap();
        assert_eq!(exit_of(child.wait().unwrap()), Exit::Signal(libc::SIGKILL));
    }

    #[test]
    fn the_request_may_override_the_defaults_and_pick_the_directory() {
        let pty = open(DEFAULT_SIZE).unwrap();
        let mut request = NewSession::default();
        request.argv = vec![
            b"/bin/sh".to_vec(),
            b"-c".to_vec(),
            b"echo $TERM; pwd".to_vec(),
        ];
        request.env = vec![(b"TERM".to_vec(), b"dumb".to_vec())];
        request.cwd = Some(b"/".to_vec());
        let mut child = spawn(&pty.slave, &request).unwrap();
        let Pty { master, slave } = pty;
        drop(slave);
        let output = String::from_utf8(read_until_end(&master)).unwrap();
        assert_eq!(output, "dumb\r\n/\r\n");
        child.wait().unwrap();
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error_not_a_session() {
        let pty = open(DEFAULT_SIZE).unwrap();
        let mut request = NewSession::default();
        request.argv = vec![b"/nonexistent/program".to_vec()];
        let err = spawn(&pty.slave, &request).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_login_shell_is_found() {
        let shell = login_shell(&[]);
        assert!(shell.starts_with(b"/"));
        let chosen = login_shell(&[(b"SHELL".to_vec(), b"/bin/sh".to_vec())]);
        assert_eq!(chosen, b"/bin/sh");
        // Not a path: ignored.
        let ignored = login_shell(&[(b"SHELL".to_vec(), b"zsh".to_vec())]);
        assert!(ignored.starts_with(b"/"));
    }
}
