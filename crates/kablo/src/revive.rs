//! Starting a sleeping terminal again: one that is kept on disk and whose relay does not
//! answer, for a client that attaches to it and asks for this.
//!
//! The terminal comes back under its own name. What it showed is left for the new relay the
//! way a relay that is replaced leaves its screen ([`sockdir::LeftScreen`]), so there is one
//! way a screen is built. The stream goes on far past where it stood: offsets a client still
//! holds from before are behind what the new relay has, and it is given the screen.
//!
//! A terminal whose program left a resume record brings that program back, once: the record
//! is removed before anything is started. A shell that said it takes the command is given it
//! as a file; otherwise the user's shell runs its startup files and hands over to `sh`, which
//! runs the program from a list of arguments that nothing reads as shell text.

use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::Path;

use kablo_proto::SessionId;
use kablo_proto::v1::{MAX_HISTORY, NewSession, ProgramEnd, Size};

use crate::kept::{Record, Store, Unreadable};
use crate::launch::{self, Failure};
use crate::{journal, pty, resume, sockdir, sys};

/// How far the offsets of a terminal move each time it is started again: more than any relay
/// writes while it runs.
pub(crate) const STEP: u64 = 1 << 40;

/// What became of a request to start a sleeping terminal.
#[derive(Debug)]
pub(crate) enum Revival {
    /// It was started now.
    Started,
    /// It runs already: another client started it.
    Running,
    /// Nothing is kept of it here: there is no such terminal.
    NotKept,
    /// It could not be started, for this reason. What is kept of it stays, except a resume
    /// record that was taken for this start: that program is not tried again.
    Failed(String),
}

/// Starts the sleeping terminal `id` of `dir` again, in a terminal of `size` when the client
/// said one.
pub(crate) fn revive(dir: &Path, id: &SessionId, size: Option<Size>) -> Revival {
    let Some(store) = Store::open() else {
        return Revival::NotKept;
    };
    // A record that is not there is told before anything is made for it.
    match store.of(dir, id) {
        Ok(Some(_)) => {}
        Ok(None) => return Revival::NotKept,
        Err(why) => return Revival::Failed(unreadable(why)),
    }
    // Two clients that come at once take turns: the second finds it running.
    let _turn = match store.lock(id) {
        Ok(turn) => turn,
        // Ended in between: there is no such terminal any more.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Revival::NotKept,
        Err(e) => return Revival::Failed(e.to_string()),
    };
    if UnixStream::connect(sockdir::socket_path(dir, id)).is_ok() {
        return Revival::Running;
    }
    let record = match store.of(dir, id) {
        Ok(Some(record)) => record,
        Ok(None) => return Revival::NotKept,
        Err(why) => return Revival::Failed(unreadable(why)),
    };
    let program = store.comes_back(id);
    // A terminal that was kept for its program only, and has none: nothing to start. Its
    // record stays: a directory that is away can come back.
    if record.request.only_resume && program.is_none() {
        return Revival::NotKept;
    }
    // A screen that cannot be read is lost: the terminal opens without its history.
    let screen = store.screen(id).ok().flatten();
    let size = size
        .filter(|size| size.cols > 0 && size.rows > 0 && size.fits())
        .or_else(|| {
            screen.as_ref().map(|screen| Size {
                cols: screen.columns,
                rows: screen.rows,
                xpixel: 0,
                ypixel: 0,
            })
        })
        .filter(|size| size.cols > 0 && size.rows > 0 && size.fits())
        .unwrap_or(pty::DEFAULT_SIZE);
    let mut request = request_for(&record, size);
    let base = record.base.saturating_add(STEP);
    let left = sockdir::LeftScreen {
        offset: base,
        columns: size.cols,
        rows: size.rows,
        forgetting: false,
        last_reply: base,
        revived: true,
        bytes: screen
            .map(|screen| screen.lines.concat())
            .unwrap_or_default(),
    };
    if let Err(e) = sockdir::ensure_dir(dir) {
        return Revival::Failed(e.to_string());
    }
    // What the relay before this one left is of a stream that is over.
    let _ = sockdir::take_marks(dir, id);
    if let Err(e) = sockdir::write_screen(dir, id, &left) {
        return Revival::Failed(e.to_string());
    }
    // What an earlier start left unread is not this one's.
    sockdir::remove_run(dir, id);
    // The record goes before the program is started: a start that fails is not tried again.
    if let Some(program) = program.filter(|_| store.take_resume(id)) {
        bring_back(dir, id, &mut request, &program);
    }
    match launch::launch(dir, id, &request) {
        Ok(()) => Revival::Started,
        // Nobody takes what was left: a later relay of that terminal must not.
        Err(Failure::Exists(_)) => {
            sockdir::remove_screen(dir, id);
            Revival::Running
        }
        Err(Failure::Other(why)) => {
            sockdir::remove_screen(dir, id);
            sockdir::remove_run(dir, id);
            Revival::Failed(why)
        }
    }
}

fn unreadable(why: Unreadable) -> String {
    match why {
        Unreadable::Newer => "it was kept by a later kablo".to_owned(),
        Unreadable::Broken => "its record cannot be read".to_owned(),
    }
}

/// The request that starts the terminal of `record` again: what was said, in the directory the
/// shell was in, or the home directory when that is gone.
fn request_for(record: &Record, size: Size) -> NewSession {
    let mut request = record.request.clone();
    request.cwd = request
        .cwd
        .filter(|dir| sys::is_enterable(dir))
        .or_else(sys::home_directory);
    request.size = Some(size);
    request.journal_size = request
        .journal_size
        .filter(|size| (journal::MIN_CAPACITY..=journal::MAX_CAPACITY).contains(size));
    request.history = request.history.map(|rows| rows.min(MAX_HISTORY));
    request.wait_for_client = None;
    request
}

/// What the user's shell runs once its startup files have: it hands over to `sh`, so that the
/// program finds the environment they made and no word of it is read as shell text.
const HAND_OVER: &str = "exec /bin/sh -c \"$@\"";
/// [`HAND_OVER`], as fish says it.
const HAND_OVER_FISH: &str = "exec /bin/sh -c $argv";
/// What `sh` runs for a terminal that carries on: the program in the directory `$1`, whatever
/// the startup files did since, then the login shell, which is `$0`. `exec` in a subshell runs
/// a program, never a function or a builtin. Ctrl-C reaches `sh` too, and a caught signal is
/// one the program does not inherit.
const THEN_THE_SHELL: &str =
    "trap : INT QUIT; cd -- \"$1\" && (shift; exec \"$@\"); trap - INT QUIT; exec \"$0\" -l";
/// What `sh` runs for a terminal that ends with its program.
const THE_PROGRAM: &str = "cd -- \"$1\" && shift && exec \"$@\"";

/// Makes `request` bring `program` back.
fn bring_back(dir: &Path, id: &SessionId, request: &mut NewSession, program: &resume::Record) {
    if let Some(cwd) = program.cwd.as_ref().filter(|cwd| sys::is_enterable(cwd)) {
        request.cwd = Some(cwd.clone());
    }
    if request.takes_resume && request.program.is_none() {
        // Without the file the terminal opens with its shell alone.
        if let Ok(path) = sockdir::write_run(dir, id, &program.argv) {
            request.env.push((
                resume::RUN_FILE_VAR.into(),
                path.into_os_string().into_vec(),
            ));
        }
        return;
    }
    let stays = request.program != Some(ProgramEnd::Closes);
    let shell = pty::login_shell(&request.env);
    let directory = request.cwd.as_deref().unwrap_or(b".");
    request.argv = start_of(&shell, directory, &program.argv, stays);
    request.program = None;
}

/// The command that starts `program` in `directory` with the environment `shell` makes,
/// followed by the login shell when the terminal `stays`. A shell this does not know starts nothing itself:
/// `sh` runs the program with what this process has.
fn start_of(shell: &[u8], directory: &[u8], program: &[Vec<u8>], stays: bool) -> Vec<Vec<u8>> {
    let name = shell.rsplit(|&b| b == b'/').next().unwrap_or(shell);
    let word = |word: &str| word.as_bytes().to_vec();
    let mut start = match name {
        b"sh" | b"bash" | b"zsh" | b"dash" | b"ash" | b"ksh" | b"mksh" => vec![
            shell.to_vec(),
            word("-l"),
            word("-i"),
            word("-c"),
            word(HAND_OVER),
            shell.to_vec(),
        ],
        b"fish" => vec![
            shell.to_vec(),
            word("-l"),
            word("-i"),
            word("-c"),
            word(HAND_OVER_FISH),
        ],
        _ => vec![word("/bin/sh"), word("-c")],
    };
    start.push(word(if stays { THEN_THE_SHELL } else { THE_PROGRAM }));
    start.push(shell.to_vec());
    start.push(directory.to_vec());
    start.extend(program.iter().cloned());
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(words: &[&str]) -> Vec<Vec<u8>> {
        words.iter().map(|word| word.as_bytes().to_vec()).collect()
    }

    /// No word of the program is in anything a shell reads: it comes after every script.
    #[test]
    fn a_program_is_handed_over_as_arguments() {
        let program = words(&["claude", "--resume", "$(reboot)"]);
        for (shell, before) in [
            (
                "/bin/zsh",
                words(&["/bin/zsh", "-l", "-i", "-c", HAND_OVER, "/bin/zsh"]),
            ),
            (
                "/usr/bin/fish",
                words(&["/usr/bin/fish", "-l", "-i", "-c", HAND_OVER_FISH]),
            ),
            ("/usr/bin/nu", words(&["/bin/sh", "-c"])),
        ] {
            for (stays, script) in [(true, THEN_THE_SHELL), (false, THE_PROGRAM)] {
                let mut expected = before.clone();
                expected.extend(words(&[script, shell, "/work"]));
                expected.extend(program.clone());
                assert_eq!(
                    start_of(shell.as_bytes(), b"/work", &program, stays),
                    expected
                );
            }
        }
    }
}
