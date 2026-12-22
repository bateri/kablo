//! The relay's screen, and the thread that parses it while someone is attached.
//!
//! The screen follows the journal: it has had every byte below `at`. Who gives it the
//! rest depends on whether anyone is attached. With nobody, the relay's own thread does
//! it right after each read (and answers what the program asks, the terminal's questions
//! being the relay's to hear). With a client attached, the client's terminal answers and
//! the screen is only a record, so a worker thread parses behind the relay's reads and
//! the relay's read-and-forward path never waits for the parser.
//!
//! **One lock holds all of it** ([`Core`]): the screen, how far it has been given, the
//! floor it has forgotten at and the end of the last stretch that held a question. Whoever
//! holds it feeds the screen in stream order, so any thread that wants the screen as it is
//! (a picture, a capture, a resize) takes the lock and first gives the screen what it has
//! not had.
//!
//! **The worker never goes past `answered`**, the journal's offset up to which the
//! terminal's questions were answered. The relay moves it to the end of what it read right
//! after each read that an attached client was shown, so the worker's work is exactly the
//! bytes whose questions are not its to answer; what it would parse beyond that, because a
//! read with nobody attached came after, is read by the relay's own thread with its
//! answers. That is also what keeps a question in a backlog from being answered by the
//! relay after the client that was shown it has gone.
//!
//! **No timer and no polling:** the worker waits on a condition variable when it has
//! caught up, and the relay notifies it only when it is parked (an atomic says so), so a
//! read costs no system call while the worker is running. An idle relay never wakes it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering, fence};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use kablo_screen::{Left, MarksRead, Screen};

use crate::journal::Journal;

/// Whose questions the bytes given to the screen may hold.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Feed {
    /// Bytes this relay has just read: what the program asks in them is this
    /// relay's to answer, unless they are below the offset the journal says was
    /// answered (a client was shown them).
    Live,
    /// Bytes the journal held already: those after the offset it says it
    /// answered up to were read while no relay was (by the warden, in the gap
    /// before this relay or between two), and their questions are answered now;
    /// the others were answered by whoever read them.
    Held,
    /// Bytes this relay is not to answer, now or later: the last output of a program that
    /// has ended, and what was kept for the client that is being attached, which answers it.
    Spent,
    /// Bytes an attached client was shown: those below the offset answered, and
    /// no further. The worker's.
    Behind,
}

/// Bytes of the journal given to the screen in one piece.
pub(crate) const SCREEN_CHUNK: usize = 64 * 1024;

/// How much of the journal a relay that was left no screen reads to build its
/// own (one that starts after a crash, or after a relay from before screens
/// were left), and how much one that was left a screen reads for the shell's
/// marks: the last this many bytes. Replaying a journal of a gigabyte before
/// the first client is served would be a pause the swap is meant not to have,
/// and what the screen shows rarely depends on output that old.
pub(crate) const REPLAY_LIMIT: u64 = 64 << 20;

/// How many times the screen is begun again while a relay that is still
/// writing laps it. Past it the screen goes on as it is: it may be wrong, and
/// the next picture is the best there is.
pub(crate) const SCREEN_RESTARTS: u32 = 8;

/// How many times the worker steps aside for a thread that is waiting for the lock before it
/// takes the lock again regardless.
const MAKE_WAY: u32 = 64;

/// How many program resume reports wait for the relay; a later one says what an earlier one
/// said better, so the oldest goes.
const REPORTS_KEPT: usize = 64;

/// What one piece of feeding came to.
pub(crate) enum Piece {
    /// The screen has all it may have.
    Caught,
    /// The screen was given a piece. `replies` is what the terminal answered to the
    /// questions in it; `answers` says they are this relay's to send.
    Fed { replies: Vec<u8>, answers: bool },
    /// The ring was lapped under the screen (a relay that is still writing, while this one
    /// catches up); [`ScreenState::restart`] begins again from what is left.
    Lapped,
}

/// What a screen leaves the relay that takes over ([`ScreenState::leave`]).
pub(crate) struct Leaving {
    /// The offset after the last journal byte the screen had been given.
    pub(crate) at: u64,
    /// The screen's [`ScreenState::last_reply`].
    pub(crate) last_reply: u64,
    /// The shell's marks and the program's status (`Screen::marks_left`).
    pub(crate) marks: Vec<u8>,
    /// The screen itself.
    pub(crate) screen: Left,
}

/// The screen and where it stands in the journal.
pub(crate) struct ScreenState {
    pub(crate) screen: Screen,
    /// The offset after the last journal byte the screen has had.
    pub(crate) at: u64,
    /// The journal's floor (where the past was last forgotten) that the screen has been
    /// brought to: it forgot its scrollback on reaching it, or began after it and had
    /// none from before to forget. A relay that builds its screen from what the ring still
    /// holds forgets at the floor on the way, as the one before it did when it was asked; one
    /// that begins from the screen it was left has a screen that had forgotten already.
    pub(crate) forgotten: u64,
    /// The end of the last stretch of output that held a question the terminal
    /// had an answer for, whoever sent it to the program (this relay with
    /// nobody attached, or a client's own terminal). A relay that takes over
    /// is told it with the screen it is left; one that is left none finds it
    /// again by feeding the screen the journal it holds, and counts what it
    /// cannot replay as answered: a picture costs less than a program answered
    /// twice.
    pub(crate) last_reply: u64,
    history: usize,
    /// Reused to carry journal bytes to the screen.
    scratch: Vec<u8>,
    /// What the screen's status and title were when [`ScreenState::observe`] last looked.
    seen: (u64, u64),
    /// Moves, under the lock, whenever the screen's status or title may have changed: the
    /// relay reads it without the lock to know that it is worth taking ([`Core::version`]).
    version: Arc<AtomicU64>,
    /// The program resume reports the screen has read and the relay has not taken
    /// ([`Core::take_reports`]): kept here, so that a screen that is built again loses none.
    reports: VecDeque<Vec<u8>>,
    /// Set under the lock when `reports` gains one, so that the relay looks without it.
    reported: Arc<AtomicBool>,
}

impl ScreenState {
    pub(crate) fn new(screen: Screen, at: u64, last_reply: u64, history: usize) -> Self {
        let seen = (screen.status().changes(), screen.title_serial());
        Self {
            screen,
            at,
            forgotten: 0,
            last_reply,
            history,
            scratch: vec![0; SCREEN_CHUNK],
            seen,
            version: Arc::new(AtomicU64::new(0)),
            reports: VecDeque::new(),
            reported: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Moves what the screen has read of the program resume reports here.
    fn collect(&mut self) {
        let mut new = self.screen.take_reports();
        if new.is_empty() {
            return;
        }
        self.reports.append(&mut new);
        while self.reports.len() > REPORTS_KEPT {
            self.reports.pop_front();
        }
        self.reported.store(true, Ordering::Release);
    }

    /// Moves the version if what the screen says of the program's status or title is not what
    /// it was when this last looked. The screen's own counters can start again with a screen
    /// that is built anew; the version never goes back.
    pub(crate) fn observe(&mut self) {
        let now = (self.screen.status().changes(), self.screen.title_serial());
        if now != self.seen {
            self.seen = now;
            self.version.fetch_add(1, Ordering::Release);
        }
    }

    /// The screen goes on from `at` without what is between: what the program reported in it
    /// is not known.
    pub(crate) fn skip_to(&mut self, at: u64) {
        self.at = at;
        self.screen.status_unknown();
        self.observe();
    }

    /// Gives the screen one piece of the journal it has not had.
    pub(crate) fn feed_piece(&mut self, journal: &Journal, mode: Feed) -> Piece {
        let total = journal.total();
        self.reach_floor(journal);
        if self.at >= total {
            return Piece::Caught;
        }
        let mut wanted = usize::try_from(total - self.at)
            .unwrap_or(usize::MAX)
            .min(self.scratch.len());
        // Not past the floor in one piece: the screen forgets its scrollback at it.
        let floor = journal.floor();
        if self.forgotten < floor {
            wanted = wanted.min(usize::try_from(floor - self.at).unwrap_or(wanted));
        }
        let answered = journal.answered();
        let answers = match (mode, answered) {
            (Feed::Spent, _) => false,
            (Feed::Live, None) => true,
            (Feed::Held, None) => false,
            (Feed::Behind, None) => return Piece::Caught,
            (Feed::Behind, Some(upto)) if self.at >= upto => return Piece::Caught,
            (_, Some(upto)) if self.at >= upto => true,
            // Up to where it was answered, and no further in one piece.
            (_, Some(upto)) => {
                wanted = wanted.min(usize::try_from(upto - self.at).unwrap_or(wanted));
                false
            }
        };
        let got = self
            .scratch
            .get_mut(..wanted)
            .and_then(|room| journal.copy_out(self.at, room));
        match got {
            Some(0) => Piece::Caught,
            Some(n) => {
                self.screen.feed(self.scratch.get(..n).unwrap_or_default());
                self.at += n as u64;
                self.observe();
                self.collect();
                let replies = self.screen.take_replies();
                if !replies.is_empty() && mode != Feed::Spent {
                    self.last_reply = self.last_reply.max(self.at);
                }
                if answers || mode == Feed::Spent {
                    // Never back: a piece of a longer stretch must not lower what an
                    // earlier piece of it raised.
                    journal.set_answered(self.at.max(answered.unwrap_or(0)));
                }
                Piece::Fed { replies, answers }
            }
            None => Piece::Lapped,
        }
    }

    /// Begins the screen again from what the ring still holds.
    pub(crate) fn restart(&mut self, journal: &Journal) {
        let (cols, rows) = self.screen.size();
        let status = self.screen.status().clone();
        self.screen = Screen::new(cols, rows, self.history);
        // What was counted stays counted, and what was reported is not known to be what the
        // stream says from where this one begins.
        self.screen.adopt_status(status);
        self.at = replay_start(journal, REPLAY_LIMIT);
        self.forgotten = 0;
        self.observe();
    }

    /// What this screen leaves the relay that takes over ([`Leaving`]). The screen is spent by
    /// being written ([`Screen::leave`]); a blank one stands in its place, for a relay that is
    /// on its way out.
    pub(crate) fn leave(&mut self) -> Leaving {
        let marks = self.screen.marks_left();
        let (columns, rows) = self.screen.size();
        let screen = std::mem::replace(&mut self.screen, Screen::new(columns, rows, 0));
        Leaving {
            at: self.at,
            last_reply: self.last_reply,
            marks,
            screen: screen.leave(),
        }
    }

    /// Begins the screen from what the relay before this one left, which stood at `at`: the
    /// screen that relay kept, not the one the bytes the ring still holds would build. Those
    /// may no longer say what it knew (the alternate screen a program moved to, the modes it
    /// set and the title it gave before it printed more than the ring holds). Fed the journal
    /// from `at` on, the screen is the one that relay would have had. `last_reply` is that
    /// relay's ([`ScreenState::last_reply`]): the part it found it in is not read again.
    ///
    /// `false`, and the screen stays as it was begun, when the ring no longer holds the
    /// stream from `at` or `at` is past its end: what was left cannot be brought up to now.
    pub(crate) fn come_after(
        &mut self,
        left: &Left,
        at: u64,
        last_reply: u64,
        journal: &Journal,
    ) -> bool {
        if at > journal.total() || at < journal.ring_from() {
            return false;
        }
        let size = self.screen.size();
        let mut screen = Screen::after(left, self.history);
        // The terminal may have another size than the one that relay last gave its screen.
        if screen.size() != size {
            screen.resize(size.0, size.1);
        }
        // What was left carries none of the shell's marks. The ones before `at` are read from
        // what the ring holds of that part, as a relay that built its screen from the ring
        // read them: the line the person is typing is told nowhere else. A ring that is
        // lapped meanwhile tells none of them.
        let mut read = MarksRead::default();
        let mut from = replay_start(journal, REPLAY_LIMIT);
        while from < at {
            let wanted = usize::try_from(at - from)
                .unwrap_or(usize::MAX)
                .min(self.scratch.len());
            let got = self
                .scratch
                .get_mut(..wanted)
                .and_then(|room| journal.copy_out(from, room));
            match got {
                Some(n) if n > 0 => {
                    read.feed(self.scratch.get(..n).unwrap_or_default());
                    from += n as u64;
                }
                _ => break,
            }
        }
        if from == at {
            screen.marks_before(read);
        }
        self.screen = screen;
        self.at = at;
        // That relay's screen had forgotten at the floor it stood past; one it had not
        // reached is forgotten at on the way, as ever.
        let floor = journal.floor();
        self.forgotten = if at >= floor { floor } else { 0 };
        self.last_reply = last_reply.min(at);
        self.observe();
        true
    }

    /// Has the screen forget its scrollback if it stands at the journal's floor, where
    /// the past was forgotten: the rows before are gone from what a client is given, and
    /// the picture of the screen must not bring them back. A screen that began after the
    /// floor has none from before it.
    pub(crate) fn reach_floor(&mut self, journal: &Journal) {
        let floor = journal.floor();
        if self.forgotten < floor && self.at >= floor {
            if self.at == floor {
                self.screen.forget_history();
            }
            self.forgotten = floor;
        }
    }

    /// Whether [`Feed::Behind`] has something to give the screen.
    fn behind(&self, journal: &Journal) -> bool {
        journal
            .answered()
            .is_some_and(|upto| self.at < upto && self.at < journal.total())
    }
}

/// What the relay's thread and the worker share.
pub(crate) struct Core {
    state: Mutex<ScreenState>,
    pub(crate) journal: Arc<Journal>,
    /// A copy of the state's `at`, for the relay to ask how far behind the screen is
    /// without the lock. It may be a little old; it is only a guide to when to catch up.
    parsed: AtomicU64,
    /// A copy of the state's `version`: it moves when the screen's status or title may have
    /// changed, so the relay takes the lock for them only then.
    version: Arc<AtomicU64>,
    /// A copy of the state's `reported`.
    reported: Arc<AtomicBool>,
    /// The worker waits on `wake` and says so, so that the relay notifies it only then.
    parked: AtomicBool,
    wake: Condvar,
    stop: AtomicBool,
    /// How many threads are waiting for the lock on the relay's behalf: the worker lets
    /// them in before it takes the lock again.
    waiting: AtomicUsize,
}

impl Core {
    pub(crate) fn new(state: ScreenState, journal: Arc<Journal>) -> Arc<Core> {
        Arc::new(Core {
            parsed: AtomicU64::new(state.at),
            version: Arc::clone(&state.version),
            reported: Arc::clone(&state.reported),
            state: Mutex::new(state),
            journal,
            parked: AtomicBool::new(false),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
            waiting: AtomicUsize::new(0),
        })
    }

    /// The lock, for the relay's thread. A poisoned lock (the worker panicked in the
    /// parser) is taken all the same: the relay must not panic on it, and the screen is
    /// whatever the parser left.
    pub(crate) fn lock(&self) -> MutexGuard<'_, ScreenState> {
        self.waiting.fetch_add(1, Ordering::AcqRel);
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        self.waiting.fetch_sub(1, Ordering::AcqRel);
        guard
    }

    /// Records how far the screen has got.
    pub(crate) fn parsed_to(&self, at: u64) {
        self.parsed.store(at, Ordering::Release);
    }

    /// How far the screen was last known to have got.
    pub(crate) fn parsed(&self) -> u64 {
        self.parsed.load(Ordering::Acquire)
    }

    /// The program resume reports the screen has read since they were last taken. Takes
    /// the lock only when there is one.
    pub(crate) fn take_reports(&self) -> Option<VecDeque<Vec<u8>>> {
        self.reported
            .swap(false, Ordering::AcqRel)
            .then(|| std::mem::take(&mut self.lock().reports))
    }

    /// A number that moves whenever the screen's status or title may have changed; equal
    /// numbers say nothing changed in between. Read without the lock.
    pub(crate) fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    /// Wakes the worker if it is parked: the relay has moved `answered` on. The fence
    /// pairs with the worker's, so that either the worker sees the new offset before it
    /// waits or the relay sees that it is about to.
    pub(crate) fn wake_worker(&self) {
        fence(Ordering::SeqCst);
        if self.parked.load(Ordering::SeqCst) {
            // Under the lock: the worker holds it from the check until it waits.
            let _guard = self.lock();
            self.wake.notify_one();
        }
    }

    fn work(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut lapped = 0;
        loop {
            if self.stop.load(Ordering::Acquire) {
                return;
            }
            match state.feed_piece(&self.journal, Feed::Behind) {
                Piece::Fed { .. } => {
                    // What the terminal said is the attached client's terminal's to hear.
                    lapped = 0;
                    self.parsed_to(state.at);
                    drop(state);
                    self.make_way();
                    state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                }
                Piece::Lapped => {
                    lapped += 1;
                    if lapped > SCREEN_RESTARTS {
                        // The screen goes on as it is, and is brought up by the relay's
                        // own catching up.
                        let at = self
                            .journal
                            .answered()
                            .unwrap_or(0)
                            .min(self.journal.total());
                        state.skip_to(at);
                        lapped = 0;
                    } else {
                        state.restart(&self.journal);
                    }
                    self.parsed_to(state.at);
                }
                Piece::Caught => {
                    self.parked.store(true, Ordering::SeqCst);
                    fence(Ordering::SeqCst);
                    if self.stop.load(Ordering::Acquire) {
                        return;
                    }
                    if !state.behind(&self.journal) {
                        state = self
                            .wake
                            .wait(state)
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                    self.parked.store(false, Ordering::SeqCst);
                }
            }
        }
    }

    /// Lets a thread that is waiting for the lock have it: a mutex does not hand over,
    /// and a worker that took it back at once would keep the relay out for as long as
    /// it had work.
    fn make_way(&self) {
        let mut turns = 0;
        while self.waiting.load(Ordering::Acquire) > 0 && turns < MAKE_WAY {
            thread::yield_now();
            turns += 1;
        }
    }
}

/// The thread that parses behind the relay's reads, until it is dropped.
pub(crate) struct Worker {
    core: Arc<Core>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    pub(crate) fn start(core: &Arc<Core>) -> std::io::Result<Worker> {
        let shared = Arc::clone(core);
        let handle = thread::Builder::new()
            .name("kablo-screen".to_owned())
            .spawn(move || {
                // A panic in the parser ends the relay, as it would on the relay's own
                // thread, and the warden starts another from the journal: a screen half
                // way through a piece is not one to go on with.
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| shared.work())).is_err()
                {
                    std::process::exit(101);
                }
            })?;
        Ok(Worker {
            core: Arc::clone(core),
            handle: Some(handle),
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.core.stop.store(true, Ordering::Release);
        {
            let _guard = self.core.lock();
            self.core.wake.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// The screen of a relay that begins, and the offset it reads the journal from. It does not
/// know what the program reported before that offset: the note the relay before left says it
/// (read when the warden says go), or nobody does.
pub(crate) fn begin(cols: u16, rows: u16, history: usize, journal: &Journal) -> (Screen, u64) {
    let mut screen = Screen::new(cols, rows, history);
    let at = replay_start(journal, REPLAY_LIMIT);
    if at != 0 {
        screen.status_unknown();
    }
    (screen, at)
}

/// Where `last_reply` starts for a relay that feeds its screen from
/// `replay_start` on: what it will not replay counts as answered, so does all
/// of a journal that keeps no track of answers (an older warden's), and the
/// replay moves the mark to the end of what held a question.
pub(crate) fn replayed_mark(journal: &Journal, replay_start: u64) -> u64 {
    match journal.answered() {
        Some(_) => replay_start,
        None => journal.total(),
    }
}

/// Where the screen of a journal begins: the start of the stream when nothing
/// was dropped and no more than `limit` bytes are there, else the first line
/// break in the last `limit` bytes that are still in the ring, so that the
/// screen does not start inside an escape sequence.
pub(crate) fn replay_start(journal: &Journal, limit: u64) -> u64 {
    let from = journal.total().saturating_sub(limit);
    if from == 0 && journal.ring_from() == 0 {
        0
    } else {
        journal.line_start_from(from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::MIN_CAPACITY;

    fn state_over(journal: &Journal) -> ScreenState {
        ScreenState::new(
            Screen::new(80, 24, 10),
            replay_start(journal, REPLAY_LIMIT),
            0,
            10,
        )
    }

    fn core_with(journal: &Arc<Journal>) -> Arc<Core> {
        Core::new(state_over(journal), Arc::clone(journal))
    }

    #[test]
    fn the_version_moves_when_the_status_or_the_title_does_and_not_for_text() {
        let journal = Arc::new(Journal::create(MIN_CAPACITY).unwrap());
        let core = core_with(&journal);
        let first = core.version();
        let feed = |bytes: &[u8]| {
            journal.append(bytes);
            let mut state = core.lock();
            while let Piece::Fed { .. } = state.feed_piece(&journal, Feed::Spent) {}
        };
        feed(b"plain text\r\n");
        assert_eq!(core.version(), first, "text says nothing of the program");
        feed(b"\x1b]7501;state=working\x07");
        let reported = core.version();
        assert_ne!(reported, first);
        feed(b"\x1b]2;a title\x07");
        let titled = core.version();
        assert_ne!(titled, reported);
        feed(b"\x07");
        assert_ne!(core.version(), titled, "a bell counts");
        let rung = core.version();
        feed(b"more text\r\n");
        assert_eq!(core.version(), rung);
    }

    #[test]
    fn a_screen_that_begins_in_the_middle_of_the_stream_does_not_know_what_was_reported() {
        let journal = Journal::create(MIN_CAPACITY).unwrap();
        journal.append(b"\x1b]7501;state=working\x07\n");
        let (screen, at) = begin(80, 24, 10, &journal);
        assert_eq!(at, 0);
        assert!(
            screen.status().known(),
            "all of the stream is there to read"
        );
        // A journal that has dropped its beginning.
        let line = vec![b'x'; 99];
        for _ in 0..(MIN_CAPACITY as usize / 100 + 8) {
            journal.append(&line);
            journal.append(b"\n");
        }
        let (screen, at) = begin(80, 24, 10, &journal);
        assert!(at > 0);
        assert!(!screen.status().known());
    }

    #[test]
    fn a_screen_that_begins_again_keeps_what_was_counted_and_does_not_know_what_was_reported() {
        let journal = Arc::new(Journal::create(MIN_CAPACITY).unwrap());
        let core = core_with(&journal);
        journal.append(b"\x1b]7501;state=working\x07\x07\x07");
        let mut state = core.lock();
        while let Piece::Fed { .. } = state.feed_piece(&journal, Feed::Spent) {}
        let before = state.screen.status().clone();
        assert!(before.known() && before.bells() == 2 && !before.records().is_empty());
        let version = core.version();

        state.restart(&journal);
        let status = state.screen.status();
        assert_eq!(status.bells(), 2, "what was counted stays counted");
        assert!(
            !status.known(),
            "what was reported is not known to be there"
        );
        assert!(
            status.changes() > before.changes(),
            "the counter never goes back"
        );
        assert_ne!(core.version(), version);

        // A skip ahead does the same: what is between is not read.
        let mut state2 = state_over(&journal);
        journal.append(b"\x1b]7501;state=working\x07");
        state2.skip_to(journal.total());
        assert!(!state2.screen.status().known());
        assert_eq!(state2.at, journal.total());
    }
}
