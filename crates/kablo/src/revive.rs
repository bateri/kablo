//! Starting a sleeping terminal again: one that is kept on disk and whose relay does not
//! answer, for a client that attaches to it and asks for this.
//!
//! The terminal comes back under its own name. What it showed is left for the new relay the
//! way a relay that is replaced leaves its screen ([`sockdir::LeftScreen`]), so there is one
//! way a screen is built. The stream goes on far past where it stood: offsets a client still
//! holds from before are behind what the new relay has, and it is given the screen.

use std::io;
use std::os::unix::net::UnixStream;
use std::path::Path;

use kablo_proto::SessionId;
use kablo_proto::v1::{MAX_HISTORY, NewSession, Size};

use crate::kept::{Record, Store, Unreadable};
use crate::launch::{self, Failure};
use crate::{journal, pty, sockdir, sys};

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
    /// It could not be started, for this reason; its record is as it was.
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
    let request = request_for(&record, size);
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
    match launch::launch(dir, id, &request) {
        Ok(()) => Revival::Started,
        // Nobody takes what was left: a later relay of that terminal must not.
        Err(Failure::Exists(_)) => {
            sockdir::remove_screen(dir, id);
            Revival::Running
        }
        Err(Failure::Other(why)) => {
            sockdir::remove_screen(dir, id);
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
