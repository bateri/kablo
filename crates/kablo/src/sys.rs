//! The libc calls the processes of kablo share (the warden, the relay, the
//! bridge and the commands), each behind a small safe function.
//!
//! Most of the `unsafe` in the process code is here or in `journal`, `pty` and
//! `procinfo`, so the loops that use them read as plain Rust. The rest sits
//! beside the code that needs it: taking over the descriptors a process was
//! started with, and the setting up of the warden's own process. The functions
//! keep to what a loop needs: descriptor flags, `poll`, passing descriptors
//! over a Unix socket and who is at the other end of one, the terminal's size,
//! signals, a process's lineage and start time.

use std::ffi::{CString, OsString};
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, ExitStatus};
use std::time::Duration;

use kablo_proto::v1::Size;

/// Turns a `-1` result into the error `errno` holds.
pub fn cvt(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// Marks `fd` close-on-exec: a copy that a child (the shell, the relay) kept
/// would hold a terminal or a journal open past everyone who meant to.
pub fn set_cloexec(fd: RawFd) -> io::Result<()> {
    // SAFETY: `F_SETFD` changes only the descriptor's flags.
    cvt(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) }).map(drop)
}

/// Takes close-on-exec off `fd`, so that a process this one replaces itself
/// with (`execve`) keeps it open under the same number.
pub fn clear_cloexec(fd: RawFd) -> io::Result<()> {
    // SAFETY: `F_SETFD` changes only the descriptor's flags.
    cvt(unsafe { libc::fcntl(fd, libc::F_SETFD, 0) }).map(drop)
}

/// Takes an advisory lock on an open file, waiting for it: exclusive, or shared with the others
/// that hold it shared. It goes when the file is closed or with [`unlock`].
pub fn flock(fd: RawFd, exclusive: bool) -> io::Result<()> {
    let operation = if exclusive {
        libc::LOCK_EX
    } else {
        libc::LOCK_SH
    };
    loop {
        // SAFETY: `flock` takes a descriptor and an operation and touches no memory.
        match cvt(unsafe { libc::flock(fd, operation) }) {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// Lets go of what [`flock`] took.
pub fn unlock(fd: RawFd) -> io::Result<()> {
    // SAFETY: as `flock`.
    cvt(unsafe { libc::flock(fd, libc::LOCK_UN) }).map(drop)
}

/// Whether `fd` is an open descriptor of this process.
pub fn is_open(fd: RawFd) -> bool {
    // SAFETY: `F_GETFD` only reads the descriptor's flags.
    unsafe { libc::fcntl(fd, libc::F_GETFD) >= 0 }
}

/// A pipe, as (read end, write end), both close-on-exec.
pub fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut ends = [0 as libc::c_int; 2];
    // SAFETY: `ends` holds the two descriptors `pipe` writes.
    cvt(unsafe { libc::pipe(ends.as_mut_ptr()) })?;
    // SAFETY: both are fresh descriptors nobody else owns.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    set_cloexec(read.as_raw_fd())?;
    set_cloexec(write.as_raw_fd())?;
    Ok((read, write))
}

/// Replaces this process with the program at `path`, run with `args` (the
/// first is the name it is told) and the environment this process has. Returns
/// only to say why it could not, with nothing of this process changed.
///
/// `std`'s own `exec` is not used because it sets `SIGPIPE` back to its
/// default before it tries and leaves it so when it fails: the next write to a
/// peer that has gone would then end the process that was meant to carry on.
pub fn exec(path: &Path, args: &[OsString]) -> io::Error {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "a NUL in a name to run");
    let Ok(program) = CString::new(path.as_os_str().as_bytes()) else {
        return invalid();
    };
    let mut owned = Vec::with_capacity(args.len());
    for arg in args {
        match CString::new(arg.as_bytes()) {
            Ok(arg) => owned.push(arg),
            Err(_) => return invalid(),
        }
    }
    let mut argv: Vec<*const libc::c_char> = owned.iter().map(|arg| arg.as_ptr()).collect();
    argv.push(std::ptr::null());
    // SAFETY: `program` and the strings `argv` points into are NUL-terminated
    // and outlive the call, and `argv` ends with a null pointer. `execv`
    // returns only when it failed.
    unsafe { libc::execv(program.as_ptr(), argv.as_ptr()) };
    io::Error::last_os_error()
}

/// `access(2)` of `path` for `mode`, with the error it gives.
fn access(path: &Path, mode: libc::c_int) -> io::Result<()> {
    let name = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: `name` is NUL-terminated and outlives the call; `access` only reads it.
    cvt(unsafe { libc::access(name.as_ptr(), mode) }).map(drop)
}

/// Whether `exec` would run the file at `path`, and the error it would give if not: `ENOENT` for
/// what is not there, `ENOTDIR` for a path that goes through a file, `EACCES` for a file that
/// cannot be run by whoever this is and for anything that is not a file (`execve` says that of a
/// directory). Only the file's permission is looked at: whether it then runs (an interpreter that
/// is not there, a binary for another processor) is for `exec` to say.
pub fn executable(path: &Path) -> io::Result<()> {
    access(path, libc::X_OK)?;
    if std::fs::metadata(path)?.is_file() {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(libc::EACCES))
    }
}

/// Whether `path` is a file that whoever this is can read.
pub fn readable(path: &Path) -> bool {
    access(path, libc::R_OK).is_ok() && std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// Puts `fd` in non-blocking mode.
pub fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: `F_GETFL`/`F_SETFL` change only the open file's flags.
    let flags = cvt(unsafe { libc::fcntl(fd, libc::F_GETFL) })?;
    // SAFETY: as above.
    cvt(unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) }).map(drop)
}

/// What the passwd database says of the user this process acts as.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Passwd {
    /// The login name.
    pub name: Vec<u8>,
    /// The login shell, empty when the entry has none.
    pub shell: Vec<u8>,
    /// The home directory, empty when the entry has none.
    pub home: Vec<u8>,
}

/// The passwd entry of the effective user, if there is one.
pub fn passwd() -> Option<Passwd> {
    // SAFETY: an all-zero `passwd` is valid; `getpwuid_r` fills it.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: `entry`, `buf` and `found` belong to this frame; the buffer
    // length passed is its length.
    let status = unsafe {
        libc::getpwuid_r(
            effective_uid(),
            &raw mut entry,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut found,
        )
    };
    if status != 0 || found.is_null() {
        return None;
    }
    let text = |field: *const libc::c_char| {
        if field.is_null() {
            return Vec::new();
        }
        // SAFETY: a non-null string field of the entry points into `buf`,
        // NUL-terminated.
        unsafe { std::ffi::CStr::from_ptr(field) }
            .to_bytes()
            .to_vec()
    };
    Some(Passwd {
        name: text(entry.pw_name),
        shell: text(entry.pw_shell),
        home: text(entry.pw_dir),
    })
}

/// The uid this process acts as.
pub fn effective_uid() -> u32 {
    // SAFETY: no arguments, cannot fail.
    unsafe { libc::geteuid() }
}

/// What the kernel recorded of the process at the other end of a Unix
/// socket when the connection was made.
#[cfg(target_os = "linux")]
fn peer_credentials(fd: BorrowedFd<'_>) -> io::Result<libc::ucred> {
    // SAFETY: an all-zero `ucred` is valid; the kernel fills it.
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` belong to this frame and `len` is its size.
    cvt(unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &raw mut len,
        )
    })?;
    Ok(cred)
}

/// The uid of the process at the other end of a Unix socket.
#[cfg(target_os = "linux")]
pub fn peer_uid(fd: BorrowedFd<'_>) -> io::Result<u32> {
    Ok(peer_credentials(fd)?.uid)
}

/// The process id of the process that made the connection at the other end of
/// a Unix socket. Linux gives 0 for a peer outside this process's pid
/// namespace; no process has that id, so a lookup of it finds nothing.
#[cfg(target_os = "linux")]
pub fn peer_pid(fd: BorrowedFd<'_>) -> io::Result<u32> {
    u32::try_from(peer_credentials(fd)?.pid).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// The uid of the process at the other end of a Unix socket.
#[cfg(not(target_os = "linux"))]
pub fn peer_uid(fd: BorrowedFd<'_>) -> io::Result<u32> {
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: both out-pointers belong to this frame.
    cvt(unsafe { libc::getpeereid(fd.as_raw_fd(), &raw mut uid, &raw mut gid) })?;
    Ok(uid)
}

/// The process id of the process that made the connection at the other end of
/// a Unix socket.
#[cfg(not(target_os = "linux"))]
pub fn peer_pid(fd: BorrowedFd<'_>) -> io::Result<u32> {
    let mut pid: libc::pid_t = 0;
    let mut len = size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: `pid` and `len` belong to this frame and `len` is its size.
    cvt(unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &raw mut len,
        )
    })?;
    u32::try_from(pid).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// Where a process stands in the process tree and on which terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lineage {
    /// The process id of its parent; 0 when the kernel names none (or the
    /// parent lives outside this process's pid namespace).
    pub parent: u32,
    /// The device number of its controlling terminal, as the platform spells
    /// it (only comparable with another one read the same way); `None` for a
    /// process with no controlling terminal. Linux says 0 for that and macOS
    /// says `NODEV`; both come out as `None`.
    pub terminal: Option<u64>,
}

/// The parent and the controlling terminal of the process `pid`, read from
/// `/proc/<pid>/stat`. `None` when the process is gone or cannot be read.
#[cfg(target_os = "linux")]
pub fn lineage(pid: u32) -> Option<Lineage> {
    parse_stat(&std::fs::read(format!("/proc/{pid}/stat")).ok()?)
}

/// Reads the line `pid (comm) state ppid pgrp session tty_nr ...`. The name
/// may hold spaces and parentheses, so the fields are counted from the last
/// `)`.
#[cfg(any(target_os = "linux", test))]
fn parse_stat(stat: &[u8]) -> Option<Lineage> {
    fn number(field: &[u8]) -> Option<i64> {
        std::str::from_utf8(field).ok()?.parse().ok()
    }
    let close = stat.iter().rposition(|&b| b == b')')?;
    let mut fields = stat
        .get(close + 1..)?
        .split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty());
    let _state = fields.next()?;
    let parent = u32::try_from(number(fields.next()?)?).ok()?;
    let _group = fields.next()?;
    let _session = fields.next()?;
    let terminal = u64::try_from(number(fields.next()?)?).ok();
    Some(Lineage {
        parent,
        terminal: terminal.filter(|&device| device != 0),
    })
}

/// The parent and the controlling terminal of the process `pid`, from the
/// kernel's BSD process record. `None` when the process is gone or is not the
/// caller's to read.
#[cfg(target_os = "macos")]
pub fn lineage(pid: u32) -> Option<Lineage> {
    // The device number a process with no controlling terminal has.
    const NODEV: u32 = u32::MAX;
    let info = bsd_info(pid)?;
    Some(Lineage {
        parent: info.pbi_ppid,
        terminal: (info.e_tdev != NODEV).then_some(u64::from(info.e_tdev)),
    })
}

/// The kernel's BSD process record of `pid`; `None` when the process is gone
/// or is not the caller's to read.
#[cfg(target_os = "macos")]
fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    // SAFETY: an all-zero `proc_bsdinfo` is valid; the call fills it.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` is a writable buffer of the size passed.
    let got = unsafe {
        libc::proc_pidinfo(
            libc::c_int::try_from(pid).ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    (got == size).then_some(info)
}

/// When the process `pid` started, in seconds since the Unix epoch of this
/// machine's clock; `None` when the process is gone or cannot be read.
#[cfg(target_os = "macos")]
pub fn started_at(pid: u32) -> Option<u64> {
    bsd_info(pid).map(|info| info.pbi_start_tvsec)
}

/// When the process `pid` started, in seconds since the Unix epoch of this
/// machine's clock: the boot time (`btime` in `/proc/stat`) plus the start
/// time `/proc/<pid>/stat` counts in clock ticks after boot. `None` when the
/// process is gone or any of the three cannot be read.
#[cfg(target_os = "linux")]
pub fn started_at(pid: u32) -> Option<u64> {
    // SAFETY: `sysconf` takes a number and reads no memory of ours.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let hz = u64::try_from(ticks).ok()?;
    let boot = boot_time(&std::fs::read("/proc/stat").ok()?)?;
    start_time(&std::fs::read(format!("/proc/{pid}/stat")).ok()?, boot, hz)
}

/// The real and the effective uid of the process `pid`; `None` when it is gone
/// or cannot be read.
#[cfg(target_os = "macos")]
pub fn uids(pid: u32) -> Option<(u32, u32)> {
    bsd_info(pid).map(|info| (info.pbi_ruid, info.pbi_uid))
}

/// The real and the effective uid of the process `pid`, from the `Uid:` line of
/// `/proc/<pid>/status`; `None` when it is gone or cannot be read.
#[cfg(target_os = "linux")]
pub fn uids(pid: u32) -> Option<(u32, u32)> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let mut ids = status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_ascii_whitespace();
    Some((ids.next()?.parse().ok()?, ids.next()?.parse().ok()?))
}

/// The `btime` line of `/proc/stat`: the machine's boot, in seconds since the
/// Unix epoch.
#[cfg(any(target_os = "linux", test))]
fn boot_time(stat: &[u8]) -> Option<u64> {
    let line = stat
        .split(|&b| b == b'\n')
        .find_map(|line| line.strip_prefix(b"btime "))?;
    std::str::from_utf8(line).ok()?.trim().parse().ok()
}

/// The start time in a `/proc/<pid>/stat` line, in seconds since the Unix
/// epoch, given the boot time and the clock ticks in a second. It is the 22nd
/// field and the name before it may hold spaces and parentheses, so the fields
/// are counted from the last `)` (the 3rd, the state, comes first after it).
#[cfg(any(target_os = "linux", test))]
fn start_time(stat: &[u8], boot: u64, hz: u64) -> Option<u64> {
    let close = stat.iter().rposition(|&b| b == b')')?;
    let field = stat
        .get(close + 1..)?
        .split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty())
        .nth(19)?;
    let ticks: u64 = std::str::from_utf8(field).ok()?.parse().ok()?;
    boot.checked_add(ticks.checked_div(hz)?)
}

/// Now, in whole seconds since the Unix epoch; `None` when the clock is set
/// before it.
pub fn unix_now() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|since| since.as_secs())
}

/// Whether a peer with this uid may talk to a process that acts as `own`.
/// One rule, one place: only the same user is let in.
pub fn uid_allowed(peer: u32, own: u32) -> bool {
    peer == own
}

/// `poll(2)`. A signal that interrupts the wait is not an error: the call
/// returns `Ok(0)` and every `revents` is whatever it was, so a caller builds
/// its set afresh each turn and treats "nothing ready" as a turn to loop.
pub fn poll(fds: &mut [libc::pollfd], timeout: Option<Duration>) -> io::Result<usize> {
    let timeout = match timeout {
        None => -1,
        Some(wait) => {
            // Round up: waking a hair early would spin on a deadline that
            // has not quite come.
            let millis = wait.as_millis() + u128::from(wait.subsec_nanos() % 1_000_000 != 0);
            libc::c_int::try_from(millis).unwrap_or(libc::c_int::MAX)
        }
    };
    // SAFETY: `fds` is a valid slice of `pollfd`s for the whole call.
    let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
    if ready < 0 {
        let error = io::Error::last_os_error();
        return if error.kind() == io::ErrorKind::Interrupted {
            for fd in fds.iter_mut() {
                fd.revents = 0;
            }
            Ok(0)
        } else {
            Err(error)
        };
    }
    Ok(ready as usize)
}

/// The size asked for a unix socket's send buffer, in bytes.
const SOCKET_BUFFER: libc::c_int = 1 << 20;

/// Asks for [`SOCKET_BUFFER`] bytes of send buffer on `sock`, and takes what it is given: a
/// refusal (or a smaller grant, as Linux limits it with `net.core.wmem_max`) leaves the
/// socket as it was.
///
/// What a unix stream socket holds in flight is bounded by its sender's send buffer; the
/// receiver's receive buffer does not enter into it (on macOS a socket pair whose
/// receiving end alone is widened still takes 8 KiB before a write blocks). So this is for
/// the end that writes. A macOS unix socket buffers 8 KiB by default
/// (`net.local.stream.sendspace`), so a stream that fills it moves 8 KiB at a time and each
/// side waits for the other to take it: neither looks busy and the stream crawls. A buffer
/// of a megabyte lets the writer put a frame down and go back to its work while the reader
/// is still on the one before.
///
/// It is for a client that asked for every byte, not for every socket. On a slow link a
/// megabyte in the socket is a megabyte of output the link still has to carry before what
/// the program wrote next (the prompt after a `^C`); without it the client falls behind
/// the ring sooner and is sent a picture of the screen, which is what a slow link wants.
pub fn widen_send_buffer(sock: BorrowedFd<'_>) {
    let size = SOCKET_BUFFER;
    // SAFETY: a valid socket for the call and a pointer to a `c_int` of the size given;
    // the kernel only reads it.
    unsafe {
        libc::setsockopt(
            sock.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&raw const size).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

/// A `pollfd` that asks about `events` on `fd`.
pub fn want(fd: RawFd, events: libc::c_short) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}

/// Whether `revents` says something worth acting on: the events asked for,
/// or a hang-up or error (a read finds out which).
pub fn is_ready(revents: libc::c_short, events: libc::c_short) -> bool {
    revents & (events | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
}

/// How many descriptors one message may carry.
pub const MAX_FDS: usize = 8;

/// Sends `data` with `fds` attached (SCM_RIGHTS). The descriptors travel with
/// the first byte of `data`. Returns how many bytes were sent.
pub fn send_with_fds(sock: BorrowedFd<'_>, data: &[u8], fds: &[RawFd]) -> io::Result<usize> {
    if fds.len() > MAX_FDS || data.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut iov = libc::iovec {
        iov_base: data.as_ptr().cast_mut().cast(),
        iov_len: data.len(),
    };
    let payload = size_of_val(fds) as libc::c_uint;
    // `u64`s: the control buffer must be aligned for `cmsghdr`.
    let mut control = [0u64; 16];
    // SAFETY: a pure size computation.
    let space = unsafe { libc::CMSG_SPACE(payload) } as usize;
    debug_assert!(space <= size_of_val(&control));
    // SAFETY: an all-zero `msghdr` is a valid empty message.
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &raw mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = space as _;
    // SAFETY: the control buffer is `space` bytes long and aligned, so the
    // first header and its data fit; the descriptors are copied in, not owned.
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&raw const msg);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(payload) as _;
        let target = libc::CMSG_DATA(header).cast::<libc::c_int>();
        for (i, fd) in fds.iter().enumerate() {
            std::ptr::write_unaligned(target.add(i), *fd);
        }
    }
    loop {
        // SAFETY: `msg` points at this frame's buffers for the call.
        let sent = unsafe { libc::sendmsg(sock.as_raw_fd(), &raw const msg, 0) };
        if sent >= 0 {
            return Ok(sent as usize);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Reads from a Unix socket into `buf` and collects every descriptor that
/// arrived with the bytes into `fds`, owned and close-on-exec. Returns how
/// many bytes were read (0 at the end of the stream). A message whose
/// ancillary data did not fit is an error, but the descriptors that did arrive
/// are in `fds` and close with it.
pub fn recv_with_fds(
    sock: BorrowedFd<'_>,
    buf: &mut [u8],
    fds: &mut Vec<OwnedFd>,
) -> io::Result<usize> {
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    let mut control = [0u64; 16];
    // SAFETY: a pure size computation.
    let space =
        unsafe { libc::CMSG_SPACE((MAX_FDS * size_of::<libc::c_int>()) as libc::c_uint) } as usize;
    debug_assert!(space <= size_of_val(&control));
    // SAFETY: an all-zero `msghdr` is a valid empty message.
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &raw mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = space as _;
    // macOS has no `MSG_CMSG_CLOEXEC`: the flag is set after the fact there.
    #[cfg(target_os = "linux")]
    let flags = libc::MSG_CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = 0;
    let received = loop {
        // SAFETY: `msg` points at this frame's buffers for the call.
        let received = unsafe { libc::recvmsg(sock.as_raw_fd(), &raw mut msg, flags) };
        if received >= 0 {
            break received as usize;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    };
    // SAFETY: the kernel filled `control` up to `msg_controllen`; the `CMSG_*`
    // walk stays inside it, and each descriptor read is a fresh one this
    // process now owns.
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(&raw const msg);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(header).cast::<libc::c_int>();
                let bytes =
                    ((*header).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize);
                for i in 0..bytes / size_of::<libc::c_int>() {
                    let fd = OwnedFd::from_raw_fd(std::ptr::read_unaligned(data.add(i)));
                    // Best effort: a descriptor that cannot be marked is
                    // still ours to close.
                    let _ = set_cloexec(fd.as_raw_fd());
                    fds.push(fd);
                }
            }
            header = libc::CMSG_NXTHDR(&raw const msg, header);
        }
    }
    if msg.msg_flags & libc::MSG_CTRUNC != 0 {
        return Err(io::Error::other("ancillary data was truncated"));
    }
    Ok(received)
}

/// Writes to a descriptor that may be non-blocking; `Interrupted` is retried.
pub fn write_fd(fd: BorrowedFd<'_>, buf: &[u8]) -> io::Result<usize> {
    loop {
        // SAFETY: the buffer is valid for its length for the call.
        let wrote = unsafe { libc::write(fd.as_raw_fd(), buf.as_ptr().cast(), buf.len()) };
        if wrote >= 0 {
            return Ok(wrote as usize);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// The terminal's size.
pub fn window_size(fd: BorrowedFd<'_>) -> io::Result<Size> {
    // SAFETY: an all-zero `winsize` is valid; the kernel fills it.
    let mut window: libc::winsize = unsafe { std::mem::zeroed() };
    // SAFETY: `fd` is open for the call and `window` is a valid out-pointer.
    cvt(unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCGWINSZ as _, &raw mut window) })?;
    Ok(Size {
        cols: window.ws_col,
        rows: window.ws_row,
        xpixel: window.ws_xpixel,
        ypixel: window.ws_ypixel,
    })
}

/// Sets the terminal's size; the foreground process group gets `SIGWINCH`
/// when it changed.
pub fn set_window_size(fd: BorrowedFd<'_>, size: Size) -> io::Result<()> {
    let window = libc::winsize {
        ws_row: size.rows,
        ws_col: size.cols,
        ws_xpixel: size.xpixel,
        ws_ypixel: size.ypixel,
    };
    // SAFETY: `fd` is open for the call and `window` is a valid input.
    cvt(unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCSWINSZ as _, &raw const window) }).map(drop)
}

/// The foreground process group of the terminal `master` belongs to.
pub fn foreground_group(master: BorrowedFd<'_>) -> Option<libc::pid_t> {
    // SAFETY: `master` is open for the call.
    let group = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
    (group > 0).then_some(group)
}

/// Whether the terminal `master` belongs to is set the way a program sets it
/// to ask for a password: what is typed is not shown (`ECHO` off) and is taken
/// a line at a time (`ICANON` on). A program that wants single keys, an
/// editor, turns the display off too but not the line mode, and does not
/// count. `tcgetattr` on the master answers with the program's side's flags
/// (measured on macOS; Linux reads the linked terminal), and a failure counts
/// as not asking.
pub fn hides_typing(master: BorrowedFd<'_>) -> bool {
    // SAFETY: an all-zero `termios` is a valid value of a plain C struct; the
    // call only writes it.
    let mut modes: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: `master` is open for the call and `modes` is a valid out-pointer.
    if unsafe { libc::tcgetattr(master.as_raw_fd(), &raw mut modes) } != 0 {
        return false;
    }
    modes.c_lflag & libc::ICANON != 0 && modes.c_lflag & libc::ECHO == 0
}

/// Sends `signal` to the process `pid`. A process that is already gone is
/// not an error.
pub fn kill(pid: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: a signal to a pid; a bad one is an error, not a fault.
    match cvt(unsafe { libc::kill(pid, signal) }) {
        Err(e) if e.raw_os_error() == Some(libc::ESRCH) => Ok(()),
        other => other.map(drop),
    }
}

/// Whether a process with this id exists. A process of another user is one
/// that exists (the call is refused, not unanswered); a zombie is one too.
/// Id 0 and the ids `kill` reads as groups are no process.
pub fn process_exists(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 only checks that the process can be signalled.
    match cvt(unsafe { libc::kill(pid, 0) }) {
        Ok(_) => true,
        Err(e) => e.raw_os_error() != Some(libc::ESRCH),
    }
}

/// Sends `signal` to every process of the group `group`. A group that is
/// already gone is not an error.
pub fn kill_group(group: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: as in `kill`.
    match cvt(unsafe { libc::killpg(group, signal) }) {
        Err(e) if e.raw_os_error() == Some(libc::ESRCH) => Ok(()),
        other => other.map(drop),
    }
}

/// Whether any process is still in the group `group`: a signal of 0 is
/// delivered to nobody and says whether somebody could have been.
pub fn group_exists(group: libc::pid_t) -> bool {
    // SAFETY: signal 0 only checks; a bad group is an error, not a fault.
    match cvt(unsafe { libc::killpg(group, 0) }) {
        Ok(_) => true,
        // Somebody is there that we may not signal; that is somebody.
        Err(e) => e.raw_os_error() == Some(libc::EPERM),
    }
}

/// A child process, held by its number.
///
/// The warden keeps its shell and its relays like this instead of as
/// [`std::process::Child`]: a number outlives the warden replacing its own
/// program, a `Child` does not, and the new image takes the processes up again
/// by number ([`Proc::from_pid`]). It keeps what `Child` keeps, that the exit
/// status is collected once and that nothing is signalled after: a number
/// whose process was collected may belong to somebody else by then.
#[derive(Debug)]
pub struct Proc {
    pid: libc::pid_t,
    status: Option<ExitStatus>,
}

impl Proc {
    /// Takes over a child `std` started. Dropping the `Child` neither signals
    /// nor collects it, so from here the process is this one's to collect.
    pub fn new(child: Child) -> io::Result<Proc> {
        Proc::from_pid(child.id())
    }

    /// A child of this process that is known by its number only. The number
    /// must be that of a child: this process collects it.
    pub fn from_pid(pid: u32) -> io::Result<Proc> {
        match libc::pid_t::try_from(pid) {
            // 0 and negative numbers address groups, not a process.
            Ok(pid) if pid > 0 => Ok(Proc { pid, status: None }),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a process number",
            )),
        }
    }

    /// The process's number.
    pub fn id(&self) -> u32 {
        // Positive by construction.
        u32::try_from(self.pid).unwrap_or_default()
    }

    /// Kills the process; one that is already gone, or was collected, is not
    /// an error.
    pub fn kill(&mut self) -> io::Result<()> {
        if self.status.is_some() {
            return Ok(());
        }
        kill(self.pid, libc::SIGKILL)
    }

    /// Waits for the process to end and collects it. Once collected, the
    /// same status comes back.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.collect(0)?
            .ok_or_else(|| io::Error::other("a blocking wait returned without a status"))
    }

    /// Collects the process if it has ended; `None` if it still runs.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.collect(libc::WNOHANG)
    }

    fn collect(&mut self, flags: libc::c_int) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.status {
            return Ok(Some(status));
        }
        loop {
            let mut raw: libc::c_int = 0;
            // SAFETY: `raw` is a local that lives through the call.
            let got = unsafe { libc::waitpid(self.pid, &raw mut raw, flags) };
            if got == self.pid {
                let status = ExitStatus::from_raw(raw);
                self.status = Some(status);
                return Ok(Some(status));
            }
            if got == 0 {
                return Ok(None);
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }
}

/// A descriptor that becomes readable when the process `pid` (a child of this
/// one) exits. Nothing reads it: it stays readable, so a `poll` set holds it
/// until the exit has been collected. No signal handler is involved.
///
/// macOS: a kqueue holding an `EVFILT_PROC`/`NOTE_EXIT` filter (a kqueue
/// descriptor is itself pollable). Linux: a pidfd (kernel 5.3 or later).
pub fn exit_watch(pid: u32) -> io::Result<OwnedFd> {
    watch_exit(pid)
}

/// [`exit_watch`] for a child this process has not collected, which there is always something to
/// watch of. macOS has no process of that number to watch from the moment the child starts to end,
/// a little before it can be collected, so a program that ends at once would be one that cannot be
/// watched: a thread waits for that one, and the descriptor is readable once it can be collected.
pub fn child_exit_watch(pid: u32) -> io::Result<OwnedFd> {
    match watch_exit(pid) {
        Err(e) if e.raw_os_error() == Some(libc::ESRCH) => watch_ending(pid),
        watch => watch,
    }
}

/// The reading end of a pipe that is closed once the child `pid` can be collected, which is left to
/// the caller.
fn watch_ending(pid: u32) -> io::Result<OwnedFd> {
    let (ended, held) = pipe()?;
    std::thread::Builder::new()
        .name("child-exit".to_owned())
        .spawn(move || {
            let _held = held;
            loop {
                // SAFETY: an all-zero `siginfo_t` is a valid value of a plain C struct.
                let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
                let options = libc::WEXITED | libc::WNOWAIT;
                // SAFETY: `info` outlives the call; the result is checked.
                let waited = cvt(unsafe { libc::waitid(libc::P_PID, pid, &raw mut info, options) });
                // An error that is no interruption is a child that was collected meanwhile.
                if !matches!(waited, Err(e) if e.kind() == io::ErrorKind::Interrupted) {
                    return;
                }
            }
        })?;
    Ok(ended)
}

#[cfg(target_os = "macos")]
fn watch_exit(pid: u32) -> io::Result<OwnedFd> {
    // SAFETY: no arguments; the result is checked.
    let raw = cvt(unsafe { libc::kqueue() })?;
    // SAFETY: `raw` is a fresh descriptor nobody else owns. A kqueue is not
    // inherited across `fork` (kqueue(2)), so no close-on-exec is needed.
    let queue = unsafe { OwnedFd::from_raw_fd(raw) };
    // SAFETY: an all-zero `kevent` is a valid value of a plain C struct.
    let mut change: libc::kevent = unsafe { std::mem::zeroed() };
    change.ident = pid as usize;
    change.filter = libc::EVFILT_PROC;
    change.flags = libc::EV_ADD;
    change.fflags = libc::NOTE_EXIT;
    // SAFETY: one change from this frame, no event buffer; `queue` is open.
    cvt(unsafe {
        libc::kevent(
            raw,
            &raw const change,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    })?;
    Ok(queue)
}

#[cfg(target_os = "linux")]
fn watch_exit(pid: u32) -> io::Result<OwnedFd> {
    let pid = libc::pid_t::try_from(pid).map_err(io::Error::other)?;
    // SAFETY: `pidfd_open(pid, 0)`; the result is checked. The descriptor is
    // close-on-exec by definition (pidfd_open(2)).
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    let raw = libc::c_int::try_from(raw).map_err(io::Error::other)?;
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh descriptor nobody else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

/// Connects to the Unix socket at `path` without ever blocking: a listener
/// whose queue is full is `WouldBlock` rather than a wait. (A connection
/// that is made sits in the listener's queue until it is accepted, so
/// "connected" says nothing about whether anybody is serving.)
pub fn connect_nonblocking(path: &std::path::Path) -> io::Result<OwnedFd> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: an all-zero `sockaddr_un` is a valid value of a plain C struct.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a socket path",
        ));
    }
    addr.sun_family = libc::AF_UNIX as _;
    for (slot, byte) in addr.sun_path.iter_mut().zip(bytes) {
        *slot = *byte as _;
    }
    // SAFETY: no pointers; the result is checked.
    let raw = cvt(unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) })?;
    // SAFETY: a fresh descriptor nobody else owns.
    let sock = unsafe { OwnedFd::from_raw_fd(raw) };
    set_cloexec(sock.as_raw_fd())?;
    set_nonblocking(sock.as_raw_fd())?;
    // SAFETY: `addr` is a valid address of the length given, for the call.
    cvt(unsafe {
        libc::connect(
            sock.as_raw_fd(),
            (&raw const addr).cast(),
            size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    })?;
    Ok(sock)
}

/// Reads from a descriptor that may be non-blocking; `Interrupted` is retried.
pub fn read_fd(fd: BorrowedFd<'_>, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        // SAFETY: the buffer is valid for its length for the call.
        let got = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        if got >= 0 {
            return Ok(got as usize);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Whether `fd` is a regular file (and not a pipe, a socket or a terminal).
pub fn is_regular_file(fd: BorrowedFd<'_>) -> bool {
    // SAFETY: an all-zero `stat` is a valid value; the kernel fills it.
    let mut found: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fd` is open for the call and `found` is a valid out-pointer.
    let ok = unsafe { libc::fstat(fd.as_raw_fd(), &raw mut found) } == 0;
    ok && found.st_mode & libc::S_IFMT == libc::S_IFREG
}

/// The home directory: `HOME` when it names one, else the passwd entry's.
pub fn home_directory() -> Option<Vec<u8>> {
    std::env::var_os("HOME")
        .map(std::os::unix::ffi::OsStringExt::into_vec)
        .filter(|home| is_enterable(home))
        .or_else(|| {
            passwd()
                .map(|entry| entry.home)
                .filter(|home| is_enterable(home))
        })
}

/// Whether a program can be started in `dir`: it is there, a directory, and may be entered.
pub fn is_enterable(dir: &[u8]) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(dir));
    let Ok(name) = std::ffi::CString::new(dir) else {
        return false;
    };
    // SAFETY: `name` is a NUL-terminated string that lives for the call.
    path.is_absolute() && path.is_dir() && unsafe { libc::access(name.as_ptr(), libc::X_OK) } == 0
}

/// Whether `fd` is a terminal.
pub fn is_tty(fd: BorrowedFd<'_>) -> bool {
    // SAFETY: `fd` is open for the call.
    unsafe { libc::isatty(fd.as_raw_fd()) == 1 }
}

/// The write end of the pipe the signal handler uses.
static SIGNAL_PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

extern "C" fn on_signal(signal: libc::c_int) {
    let fd = SIGNAL_PIPE.load(std::sync::atomic::Ordering::Relaxed);
    if fd >= 0 {
        let byte = signal as u8;
        // SAFETY: `write` is async-signal-safe; one byte from this frame. A
        // full pipe drops the byte, which only means "already pending".
        unsafe { libc::write(fd, (&raw const byte).cast(), 1) };
    }
}

/// Makes each of `signals` readable as a byte (its number) from the returned
/// descriptor, so a `poll` loop can wait on them with everything else. At
/// most one such pipe exists per process: a second call replaces the first.
pub fn signal_pipe(signals: &[libc::c_int]) -> io::Result<OwnedFd> {
    let (read, write) = pipe()?;
    for end in [&read, &write] {
        set_nonblocking(end.as_raw_fd())?;
    }
    // The handler lives as long as the process, and so does its pipe.
    SIGNAL_PIPE.store(
        std::os::fd::IntoRawFd::into_raw_fd(write),
        std::sync::atomic::Ordering::Relaxed,
    );
    for &signal in signals {
        // A signal the caller ignores (`nohup` ignores `SIGHUP`) stays ignored: it is not ours to
        // take, and it is not given back as the default afterwards.
        // SAFETY: an all-zero `sigaction` is valid; it is the out-pointer of the query.
        let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: a null new action only asks what the current one is.
        let asked = unsafe { libc::sigaction(signal, std::ptr::null(), &raw mut old) };
        if asked == 0 && old.sa_sigaction == libc::SIG_IGN {
            continue;
        }
        // SAFETY: an all-zero `sigaction` is valid.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
        action.sa_flags = libc::SA_RESTART;
        // SAFETY: `action.sa_mask` is a valid out-pointer for the call.
        unsafe { libc::sigemptyset(&raw mut action.sa_mask) };
        // SAFETY: `action` is fully initialised; the handler is an
        // `extern "C"` function that only calls `write`.
        cvt(unsafe { libc::sigaction(signal, &raw const action, std::ptr::null_mut()) })?;
        TAKEN.fetch_or(1u64 << signal, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(read)
}

/// Sends `signal` to this process.
pub fn raise(signal: libc::c_int) {
    // SAFETY: `raise` takes a signal number and nothing else.
    unsafe { libc::raise(signal) };
}

/// This machine's name, empty when it cannot be told.
pub fn host_name() -> Vec<u8> {
    let mut name = [0u8; 256];
    // SAFETY: `name` is a writable buffer of the length passed.
    if unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } != 0 {
        return Vec::new();
    }
    name.iter().copied().take_while(|&byte| byte != 0).collect()
}

/// A signal waiting in the signal pipe, if one is.
pub fn signal_in(signals: BorrowedFd<'_>) -> Option<i32> {
    let mut byte = [0u8; 1];
    match read_fd(signals, &mut byte) {
        Ok(1) => byte.first().map(|&signal| i32::from(signal)),
        _ => None,
    }
}

/// The signals [`signal_pipe`] took (bit `n` is signal `n`), which [`release_signals`] gives back.
static TAKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Gives `signals` that [`signal_pipe`] took back their default action, and closes the pipe's
/// write end: each conversation makes its own, and none is kept.
pub fn release_signals(signals: &[libc::c_int]) {
    for &signal in signals {
        let bit = 1u64 << signal;
        if TAKEN.fetch_and(!bit, std::sync::atomic::Ordering::Relaxed) & bit != 0 {
            // SAFETY: the default action is always a valid disposition to set.
            unsafe { libc::signal(signal, libc::SIG_DFL) };
        }
    }
    let fd = SIGNAL_PIPE.swap(-1, std::sync::atomic::Ordering::Relaxed);
    if fd >= 0 {
        // SAFETY: the write end `signal_pipe` stored and nothing else owns; no handler writes to it
        // any more (the dispositions are back, and the store above says there is none).
        unsafe { libc::close(fd) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;

    fn send_buffer(sock: BorrowedFd<'_>) -> libc::c_int {
        let mut size: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: a valid socket, and an `int` with its length for the kernel to fill.
        let done = unsafe {
            libc::getsockopt(
                sock.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                (&raw mut size).cast(),
                &raw mut len,
            )
        };
        assert_eq!(done, 0);
        size
    }

    #[test]
    fn widening_a_socket_never_makes_its_buffer_smaller() {
        let (ours, _theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let before = send_buffer(ours.as_fd());
        widen_send_buffer(ours.as_fd());
        let after = send_buffer(ours.as_fd());
        assert!(after >= before, "{before} then {after}");
        // On macOS the whole of it is given, where the default is 8 KiB.
        #[cfg(target_os = "macos")]
        assert!(after >= SOCKET_BUFFER, "{after}");
        // What it writes now is more than the old buffer took at once.
        ours.set_nonblocking(true).unwrap();
        let mut sent = 0;
        let chunk = [0u8; 4096];
        while let Ok(n) = io::Write::write(&mut &ours, &chunk) {
            sent += n;
            if sent > 4 << 20 {
                break;
            }
        }
        assert!(sent > 16 * 1024, "{sent}");
    }

    /// How many bytes a write end takes before the socket is full and nobody reads.
    fn fill(sock: &std::os::unix::net::UnixStream) -> usize {
        sock.set_nonblocking(true).unwrap();
        let mut sent = 0;
        let chunk = [0u8; 4096];
        while let Ok(n) = io::Write::write(&mut &*sock, &chunk) {
            sent += n;
            if sent > 8 << 20 {
                break;
            }
        }
        sent
    }

    #[test]
    fn what_a_socket_holds_is_the_writers_buffer_and_not_the_readers() {
        let (ours, _theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let plain = fill(&ours);
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let size = SOCKET_BUFFER;
        // SAFETY: a valid socket and a pointer to a `c_int` of the size given.
        unsafe {
            libc::setsockopt(
                theirs.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVBUF,
                (&raw const size).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
        assert_eq!(fill(&ours), plain);
        let (ours, _theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        widen_send_buffer(ours.as_fd());
        // Linux grants no more than `net.core.wmem_max`, which may be what it already was.
        assert!(fill(&ours) >= plain);
    }
    use std::os::unix::net::UnixStream;

    fn shell(script: &str) -> Proc {
        let child = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .spawn()
            .unwrap();
        Proc::new(child).unwrap()
    }

    #[test]
    fn a_process_held_by_its_number_is_collected_once() {
        let mut proc = shell("exit 7");
        let pid = proc.id();
        let status = proc.wait().unwrap();
        assert_eq!(status.code(), Some(7));
        // The status stays; nothing is signalled to a number that may be
        // somebody else's by now, and the number is still the same.
        assert_eq!(proc.wait().unwrap(), status);
        assert_eq!(proc.try_wait().unwrap(), Some(status));
        assert!(proc.kill().is_ok());
        assert_eq!(proc.id(), pid);
    }

    #[test]
    fn a_process_that_runs_is_killed_and_collected_by_its_number() {
        let mut proc = shell("exec sleep 30");
        assert_eq!(proc.try_wait().unwrap(), None);
        proc.kill().unwrap();
        let status = proc.wait().unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        assert_eq!(proc.try_wait().unwrap(), Some(status));

        // A child known by its number only (the way a renewed warden has
        // its shell) is collected the same way.
        let child = std::process::Command::new("/bin/sh")
            .args(["-c", "exit 3"])
            .spawn()
            .unwrap();
        let mut again = Proc::from_pid(child.id()).unwrap();
        drop(child);
        assert_eq!(again.wait().unwrap().code(), Some(3));
    }

    #[test]
    fn a_number_that_addresses_a_group_is_not_a_process() {
        assert!(Proc::from_pid(0).is_err());
        assert!(Proc::from_pid(u32::MAX).is_err());
    }

    #[test]
    fn a_process_exists_until_it_has_ended_and_been_collected() {
        assert!(process_exists(std::process::id()));
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!process_exists(pid));
        // What `kill` reads as a group, or cannot read at all, is none.
        assert!(!process_exists(0));
        assert!(!process_exists(u32::MAX));
    }

    #[test]
    fn descriptors_cross_a_socket_with_their_first_byte() {
        let (a, b) = UnixStream::pair().unwrap();
        let (x, y) = UnixStream::pair().unwrap();
        let sent = send_with_fds(a.as_fd(), b"hello", &[x.as_raw_fd(), y.as_raw_fd()]).unwrap();
        assert_eq!(sent, 5);
        let mut buf = [0u8; 16];
        let mut fds = Vec::new();
        let got = recv_with_fds(b.as_fd(), &mut buf, &mut fds).unwrap();
        assert_eq!(&buf[..got], b"hello");
        assert_eq!(fds.len(), 2);
        // Close-on-exec on every descriptor that arrived.
        for fd in &fds {
            let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
            assert!(flags & libc::FD_CLOEXEC != 0);
        }
        // The copies are the same sockets: what one writes the other reads.
        drop((x, y));
        let second = UnixStream::from(fds.remove(1));
        let first = UnixStream::from(fds.remove(0));
        use std::io::{Read, Write};
        (&second).write_all(b"x").unwrap();
        let mut one = [0u8];
        (&first).read_exact(&mut one).unwrap();
        assert_eq!(&one, b"x");
    }

    #[test]
    fn only_the_same_user_is_let_in() {
        assert!(uid_allowed(501, 501));
        assert!(!uid_allowed(0, 501));
        let (a, _b) = UnixStream::pair().unwrap();
        assert_eq!(peer_uid(a.as_fd()).unwrap(), effective_uid());
    }

    #[test]
    fn the_pid_of_the_connecting_process_is_read_off_the_socket() {
        let dir = std::env::temp_dir().join(format!("kablo-peer-pid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let client = UnixStream::connect(&path).unwrap();
        let (served, _) = listener.accept().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        // Both ends are this process: the server end names the client, the
        // client end names the server.
        assert_eq!(peer_pid(served.as_fd()).unwrap(), std::process::id());
        assert_eq!(peer_pid(client.as_fd()).unwrap(), std::process::id());
    }

    #[test]
    fn a_process_is_asked_for_its_parent_and_its_terminal() {
        let own = lineage(std::process::id()).unwrap();
        // SAFETY: no arguments, cannot fail.
        assert_eq!(own.parent, unsafe { libc::getppid() } as u32);
        assert_eq!(lineage(u32::MAX - 1), None);

        // A program started the way a session starts its shell has the pty
        // as its controlling terminal, and so has everything it starts; one
        // that made a session of its own has none.
        let pty = crate::pty::open(crate::pty::DEFAULT_SIZE).unwrap();
        let mut request = kablo_proto::v1::NewSession::default();
        request.argv = vec![b"/bin/sleep".to_vec(), b"60".to_vec()];
        let mut on_terminal = crate::pty::spawn(&pty.slave, &request).unwrap();
        let mut detached = {
            use std::os::unix::process::CommandExt;
            let mut command = std::process::Command::new("sleep");
            command.arg("60");
            // SAFETY: `setsid` is async-signal-safe.
            unsafe {
                command.pre_exec(|| cvt(libc::setsid()).map(drop));
            }
            command.spawn().unwrap()
        };
        let shell = lineage(on_terminal.id()).unwrap();
        let loner = lineage(detached.id()).unwrap();
        on_terminal.kill().unwrap();
        detached.kill().unwrap();
        on_terminal.wait().unwrap();
        detached.wait().unwrap();
        assert_eq!(shell.parent, std::process::id());
        assert!(shell.terminal.is_some());
        assert_eq!(loner.parent, std::process::id());
        assert_eq!(loner.terminal, None);
    }

    #[test]
    fn the_stat_line_is_read_from_the_last_parenthesis() {
        let line = |name: &str, tty: &str| {
            format!("4242 ({name}) S 77 4242 4242 {tty} 4242 4194560 1 0 0 0 0 0 0 0 20 0 1 0")
                .into_bytes()
        };
        let at = |lineage: Option<Lineage>| lineage.map(|l| (l.parent, l.terminal));
        assert_eq!(
            at(parse_stat(&line("sh", "34816"))),
            Some((77, Some(34816)))
        );
        // A name with spaces and parentheses in it does not shift the fields.
        assert_eq!(
            at(parse_stat(&line("a b) S 1 2 3 (c", "34817"))),
            Some((77, Some(34817)))
        );
        // No controlling terminal.
        assert_eq!(at(parse_stat(&line("cron", "0"))), Some((77, None)));
        // Not a stat line.
        assert_eq!(parse_stat(b""), None);
        assert_eq!(parse_stat(b"4242 (sh) S 77"), None);
        assert_eq!(parse_stat(b"4242 sh S 77 4242 4242 0"), None);
    }

    #[test]
    fn the_start_of_a_process_is_the_boot_plus_its_ticks() {
        // Field 22 of the line, counted from the last `)`: the name may hold
        // spaces and parentheses.
        let line = |name: &str, ticks: &str| {
            format!(
                "4242 ({name}) S 77 4242 4242 34816 4242 4194304 100 0 0 0 1 2 0 0 20 0 1 0 \
                 {ticks} 1000 10 18446744073709551615 0 0 0 0 0"
            )
            .into_bytes()
        };
        assert_eq!(start_time(&line("sh", "250"), 1_000, 100), Some(1_002));
        assert_eq!(start_time(&line("sh", "99"), 1_000, 100), Some(1_000));
        assert_eq!(
            start_time(&line("a b) S 1 2 3 (c", "12345"), 1_000, 100),
            Some(1_123)
        );
        // Nothing to divide by, no such field, not a stat line, a start time
        // that is not a number.
        assert_eq!(start_time(&line("sh", "250"), 1_000, 0), None);
        assert_eq!(start_time(b"4242 (sh) S 77 4242", 1_000, 100), None);
        assert_eq!(start_time(b"4242 sh S 77", 1_000, 100), None);
        assert_eq!(start_time(&line("sh", "soon"), 1_000, 100), None);
        // The boot is the `btime` line, wherever it is.
        let stat = b"cpu  1 2 3\nintr 5 6\nbtime 1760000000\nprocesses 99\n";
        assert_eq!(boot_time(stat), Some(1_760_000_000));
        assert_eq!(boot_time(b"cpu  1 2 3\n"), None);
        assert_eq!(boot_time(b"btime soon\n"), None);
    }

    #[test]
    fn a_process_says_when_it_started() {
        let pty = crate::pty::open(crate::pty::DEFAULT_SIZE).unwrap();
        let mut request = kablo_proto::v1::NewSession::default();
        request.argv = vec![b"/bin/sleep".to_vec(), b"60".to_vec()];
        let before = unix_now().unwrap();
        let mut child = crate::pty::spawn(&pty.slave, &request).unwrap();
        let started = started_at(child.id());
        let own = started_at(std::process::id());
        child.kill().unwrap();
        child.wait().unwrap();
        // To the second: the clocks the start and `unix_now` are read on may
        // differ by one, whichever way the second is cut.
        let after = unix_now().unwrap();
        let started = started.expect("a running child has a start time");
        assert!(
            started + 2 >= before && started <= after + 1,
            "{before} <= {started} <= {after}"
        );
        // This process started before its child did.
        assert!(own.expect("this process has one") <= started);
        assert_eq!(started_at(u32::MAX - 1), None);
    }

    #[test]
    fn a_child_exit_makes_its_watch_readable() {
        let child = std::process::Command::new("sleep")
            .arg("0.2")
            .spawn()
            .unwrap();
        let mut child = child;
        let watch = exit_watch(child.id()).unwrap();
        let mut set = [want(watch.as_raw_fd(), libc::POLLIN)];
        let ready = poll(&mut set, Some(Duration::from_secs(10))).unwrap();
        assert_eq!(ready, 1);
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn a_child_that_ended_before_it_was_watched_is_seen_to_end_and_left_to_collect() {
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "exit 7"])
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let watch = child_exit_watch(child.id()).unwrap();
        for _ in 0..2 {
            let mut set = [want(watch.as_raw_fd(), libc::POLLIN)];
            let ready = poll(&mut set, Some(Duration::from_secs(10))).unwrap();
            assert_eq!(ready, 1, "and stays readable");
        }
        assert_eq!(child.wait().unwrap().code(), Some(7));
    }

    #[test]
    fn a_descriptor_can_be_made_to_survive_an_exec_and_made_not_to() {
        let (read, write) = pipe().unwrap();
        let flags = |fd: &OwnedFd| unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
        assert!(flags(&read) & libc::FD_CLOEXEC != 0);
        assert!(flags(&write) & libc::FD_CLOEXEC != 0);
        clear_cloexec(read.as_raw_fd()).unwrap();
        assert_eq!(flags(&read) & libc::FD_CLOEXEC, 0);
        set_cloexec(read.as_raw_fd()).unwrap();
        assert!(flags(&read) & libc::FD_CLOEXEC != 0);
        assert!(is_open(read.as_raw_fd()));
        let number = write.as_raw_fd();
        drop(write);
        assert!(!is_open(number));
    }

    #[test]
    fn a_program_that_cannot_be_run_leaves_the_process_as_it_was() {
        let disposition = || {
            // SAFETY: an all-zero `sigaction` is valid; the call only reads
            // the current one into it.
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            // SAFETY: a null new action asks only for the old one.
            unsafe { libc::sigaction(libc::SIGPIPE, std::ptr::null(), &raw mut action) };
            action.sa_sigaction
        };
        let before = disposition();
        let why = exec(
            Path::new("/nonexistent/kablo"),
            &[OsString::from("kablo"), OsString::from("warden")],
        );
        assert_eq!(why.kind(), io::ErrorKind::NotFound);
        assert_eq!(disposition(), before, "SIGPIPE is as it was");
        let nul = exec(Path::new("/bin/sh"), &[OsString::from("a\0b")]);
        assert_eq!(nul.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_poll_deadline_rounds_up() {
        let (a, _b) = UnixStream::pair().unwrap();
        let mut set = [want(a.as_raw_fd(), libc::POLLIN)];
        let start = std::time::Instant::now();
        assert_eq!(
            poll(&mut set, Some(Duration::from_micros(1500))).unwrap(),
            0
        );
        assert!(start.elapsed() >= Duration::from_millis(2));
    }

    #[test]
    fn a_terminal_asks_for_a_secret_only_when_it_hides_typing_and_reads_lines() {
        let pty = crate::pty::open(crate::pty::DEFAULT_SIZE).unwrap();
        let set = |icanon: bool, echo: bool| {
            // SAFETY: an all-zero `termios` is valid; the call only writes it.
            let mut modes: libc::termios = unsafe { std::mem::zeroed() };
            // SAFETY: the slave is open and `modes` is a valid out-pointer.
            assert_eq!(
                unsafe { libc::tcgetattr(pty.slave.as_raw_fd(), &raw mut modes) },
                0
            );
            for (flag, on) in [(libc::ICANON, icanon), (libc::ECHO, echo)] {
                if on {
                    modes.c_lflag |= flag;
                } else {
                    modes.c_lflag &= !flag;
                }
            }
            // SAFETY: the slave is open and `modes` is a valid in-pointer.
            assert_eq!(
                unsafe { libc::tcsetattr(pty.slave.as_raw_fd(), libc::TCSANOW, &raw const modes) },
                0
            );
        };
        // A fresh terminal shows what is typed and reads lines.
        assert!(!hides_typing(pty.master.as_fd()));
        // `sudo`, `read -s`, ssh's password prompt: no echo, lines.
        set(true, false);
        assert!(hides_typing(pty.master.as_fd()));
        // An editor at a prompt: single keys, nothing shown.
        set(false, false);
        assert!(!hides_typing(pty.master.as_fd()));
        // Single keys shown (`stty cbreak`-like).
        set(false, true);
        assert!(!hides_typing(pty.master.as_fd()));
        set(true, true);
        assert!(!hides_typing(pty.master.as_fd()));
    }
}
