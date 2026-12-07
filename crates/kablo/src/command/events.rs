//! `bateri events [--json]`: what the bateri app tells of its terminals and windows, a line at a
//! time as it tells it.
//!
//! The app answers `ok text` and then goes on writing for as long as it has anything to say. This
//! writes each line when it is whole, and does not wait for the end of the conversation, which
//! there is none of until the app ends it or a signal does. A reply that is not that (an app from
//! before the verb says `error usage`; one whose level is `off` refuses) is read whole when it is
//! over, as every other reply is. The lines are cleaned as a listing's are: what the app tells is
//! text from programs, and none of it moves the cursor or sets a title.

use std::io::Write;

use kablo_bateri::message::{Format, GREETING, Kind, Reply, Request, VERSION};

use super::words::clean;
use super::{Ctx, Done, Exit, Io, encode, failure, unread};
use crate::app::{self, Patience};

/// How much of a reply that is no stream is kept: it is a line of words.
const REPLY_LIMIT: usize = 64 * 1024;

/// How long the head may be without its two lines being there: the head is a few bytes, and
/// what is longer than this and has not ended its second line is no head.
const HEAD_LIMIT: usize = 256;

/// The longest piece written as a line: what has no line break by then is written as it is, so
/// that a program that does not end its lines is not kept in memory.
const LINE_LIMIT: usize = 64 * 1024;

/// `events [--json]`.
pub fn events(_ctx: &Ctx, io: &mut Io<'_>, words: &[String]) -> Done {
    let mut format = Format::Text;
    for word in words {
        if word == "--json" {
            format = Format::Json;
        } else {
            return Err(Exit::mistake(format!("events takes no '{}'", clean(word))));
        }
    }
    let text = encode(&Request::Events(format))?;
    let mut hearing = Hearing::new(&mut *io.out);
    let status = app::converse_streaming(text.as_bytes(), Patience::STANDARD, &mut |bytes| {
        hearing.hear(bytes)
    });
    hearing.end(status)
}

/// What the app has said so far.
enum Reading {
    /// Not the two lines that say what it is yet.
    Head(Vec<u8>),
    /// A stream of lines, which are written.
    Stream,
    /// Something else, which is read when it is over.
    Other(Vec<u8>),
}

/// The reply of the app to `events`, as it comes.
struct Hearing<'a> {
    out: &'a mut dyn Write,
    reading: Reading,
    /// The beginning of the line that is not whole yet.
    line: Vec<u8>,
}

impl<'a> Hearing<'a> {
    fn new(out: &'a mut dyn Write) -> Self {
        Hearing {
            out,
            reading: Reading::Head(Vec::new()),
            line: Vec::new(),
        }
    }

    /// Takes what the app said; `false` when there is no more use for it (what was written has no
    /// reader any more).
    fn hear(&mut self, bytes: &[u8]) -> bool {
        match std::mem::replace(&mut self.reading, Reading::Stream) {
            Reading::Stream => self.lines(bytes),
            Reading::Other(mut kept) => {
                keep(&mut kept, bytes);
                self.reading = Reading::Other(kept);
                true
            }
            Reading::Head(mut kept) => {
                // Not cut at [`REPLY_LIMIT`]: what comes after the head is the stream, all of it.
                kept.extend_from_slice(bytes);
                match head_end(&kept) {
                    Some(end) if kept.get(..end) == Some(head().as_bytes()) => {
                        let rest = kept.split_off(end);
                        self.lines(&rest)
                    }
                    // Two lines that are not the head, or a head that does not end where one
                    // does: what is said is no stream.
                    Some(_) => {
                        kept.truncate(REPLY_LIMIT);
                        self.reading = Reading::Other(kept);
                        true
                    }
                    None if kept.len() > HEAD_LIMIT => {
                        kept.truncate(REPLY_LIMIT);
                        self.reading = Reading::Other(kept);
                        true
                    }
                    None => {
                        self.reading = Reading::Head(kept);
                        true
                    }
                }
            }
        }
    }

    /// Writes the lines that `bytes` completes.
    fn lines(&mut self, bytes: &[u8]) -> bool {
        self.line.extend_from_slice(bytes);
        while let Some(at) = self.line.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.line.drain(..=at).collect();
            if !self.write(&line) {
                return false;
            }
        }
        if self.line.len() > LINE_LIMIT {
            // Cut where a character ends, so that none is broken in two: what is left of one
            // that is cut short goes on with the next piece.
            let cut = match std::str::from_utf8(&self.line) {
                Ok(_) => self.line.len(),
                Err(e) if e.error_len().is_none() => e.valid_up_to(),
                Err(_) => self.line.len(),
            };
            let rest = self.line.split_off(cut);
            let part = std::mem::replace(&mut self.line, rest);
            return self.write(&part);
        }
        true
    }

    /// Writes `bytes`, cleaned, and does not hold them back; `false` when they could not be.
    fn write(&mut self, bytes: &[u8]) -> bool {
        let text = clean(&String::from_utf8_lossy(bytes));
        self.out
            .write_all(text.as_bytes())
            .and_then(|()| self.out.flush())
            .is_ok()
    }

    /// The end of the command, when the conversation ended with `status`.
    fn end(mut self, status: u8) -> Done {
        let streaming = matches!(self.reading, Reading::Stream);
        if streaming && !self.line.is_empty() {
            let rest = std::mem::take(&mut self.line);
            self.write(&rest);
        }
        match status {
            app::EXIT_NO_APP => Err(Exit::new(
                69,
                "the bateri app is not connected to tell its events",
            )),
            // A signal, or a reader that went away: the status a pipeline gives.
            signal if signal > 128 => Err(Exit::status(signal)),
            0 => match self.reading {
                Reading::Stream => Ok(()),
                Reading::Head(kept) | Reading::Other(kept) => said_whole(&kept),
            },
            _ if streaming => Err(Exit::new(69, "the bateri app went away")),
            _ => Err(Exit::new(69, "the bateri app did not answer")),
        }
    }
}

/// What the app says before the lines: the greeting and `ok text`.
fn head() -> String {
    format!("{GREETING} {VERSION}\nok text\n")
}

/// Where the second line of `kept` ends, if there is one.
fn head_end(kept: &[u8]) -> Option<usize> {
    let first = kept.iter().position(|byte| *byte == b'\n')?;
    let second = kept
        .get(first + 1..)?
        .iter()
        .position(|byte| *byte == b'\n')?;
    Some(first + 1 + second + 1)
}

/// Keeps what is said of a reply, up to [`REPLY_LIMIT`].
fn keep(kept: &mut Vec<u8>, bytes: &[u8]) {
    let room = REPLY_LIMIT.saturating_sub(kept.len());
    kept.extend_from_slice(bytes.get(..room.min(bytes.len())).unwrap_or_default());
}

/// A reply that is no stream, said and over: what it ends the command with.
fn said_whole(reply: &[u8]) -> Done {
    match Reply::parse(&String::from_utf8_lossy(reply)) {
        Ok(Reply::Done) => Ok(()),
        Ok(Reply::Failed(failed)) if failed.kind == Kind::Usage => Err(Exit::new(
            69,
            "the bateri app does not know events: update bateri",
        )),
        Ok(Reply::Failed(failed)) => Err(failure(&failed)),
        Ok(_) | Err(_) => Err(unread()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reader that notes each write, and flushes.
    #[derive(Default)]
    struct Notes {
        writes: Vec<String>,
        flushes: usize,
    }

    impl Write for Notes {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.writes
                .push(String::from_utf8_lossy(bytes).into_owned());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    /// A writer whose reader is gone.
    struct Gone;

    impl Write for Gone {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn hear_all(pieces: &[&[u8]]) -> (Vec<String>, usize, Reading) {
        let mut notes = Notes::default();
        let reading = {
            let mut hearing = Hearing::new(&mut notes);
            for piece in pieces {
                assert!(hearing.hear(piece));
            }
            hearing.reading
        };
        (notes.writes, notes.flushes, reading)
    }

    #[test]
    fn a_line_is_written_when_it_is_whole_wherever_the_pieces_were_cut() {
        let (writes, flushes, reading) = hear_all(&[
            b"bateri 2\nok",
            b" text\nsce",
            b"ne\nsecond",
            b" line\nthi",
            b"rd",
        ]);
        assert_eq!(writes, ["scene\n", "second line\n"]);
        assert_eq!(flushes, 2, "each line when it is whole");
        assert!(matches!(reading, Reading::Stream));
    }

    #[test]
    fn what_could_move_the_cursor_is_not_written() {
        let (writes, ..) = hear_all(&[b"bateri 2\nok text\ntitle \x1b]0;x\x07\x1b[31mred\x00\n"]);
        assert_eq!(writes, ["title ]0;x[31mred\n"]);
    }

    #[test]
    fn a_line_that_never_ends_is_written_in_pieces_and_not_kept() {
        let mut notes = Notes::default();
        let long = vec![b'a'; LINE_LIMIT + 1];
        {
            let mut hearing = Hearing::new(&mut notes);
            assert!(hearing.hear(b"bateri 2\nok text\n"));
            assert!(hearing.hear(&long));
            assert!(hearing.line.is_empty());
        }
        assert_eq!(notes.writes.len(), 1);
    }

    #[test]
    fn a_big_piece_after_the_head_is_all_of_it_the_stream() {
        let mut notes = Notes::default();
        let line = "a".repeat(REPLY_LIMIT + 10) + "\n";
        {
            let mut hearing = Hearing::new(&mut notes);
            // The head in two pieces, and then more than a reply keeps in one.
            assert!(hearing.hear(b"bateri 2\nok"));
            let mut rest = b" text\n".to_vec();
            rest.extend_from_slice(line.as_bytes());
            assert!(hearing.hear(&rest));
        }
        assert_eq!(notes.writes, [line]);
    }

    #[test]
    fn a_line_cut_for_its_length_is_not_cut_inside_a_character() {
        let mut notes = Notes::default();
        // Two bytes a character, so that the limit falls inside one.
        let text = "é".repeat(LINE_LIMIT / 2 + 1);
        let bytes = text.as_bytes();
        assert_eq!(bytes.len(), LINE_LIMIT + 2);
        {
            let mut hearing = Hearing::new(&mut notes);
            assert!(hearing.hear(b"bateri 2\nok text\n"));
            let (first, second) = bytes.split_at(LINE_LIMIT + 1);
            assert!(hearing.hear(first));
            assert!(hearing.hear(second));
            assert!(hearing.hear(b"\n"));
        }
        assert_eq!(notes.writes.concat(), format!("{text}\n"));
        assert!(!notes.writes.concat().contains('\u{fffd}'));
    }

    #[test]
    fn a_reply_that_is_no_stream_is_read_when_it_is_over() {
        let (writes, _, reading) = hear_all(&[b"bateri 2\nerror usa", b"ge no such verb\n"]);
        assert!(writes.is_empty());
        let Reading::Other(kept) = reading else {
            panic!("not a stream");
        };
        let exit = said_whole(&kept).expect_err("an error");
        assert_eq!(exit.code, 69);
        assert!(exit.text.unwrap_or_default().contains("update bateri"));

        let refused = said_whole(b"bateri 2\nerror refused the level is off\n").expect_err("no");
        assert_eq!(refused.code, 77);
        let failed = said_whole(b"bateri 2\nerror failed it broke\n").expect_err("no");
        assert_eq!(failed.code, 1);
        assert!(said_whole(b"bateri 2\nok\n").is_ok());
        assert_eq!(said_whole(b"").expect_err("nothing").code, 1);
        assert_eq!(
            said_whole(b"bateri 2\nok placed\n").expect_err("no").code,
            1
        );
    }

    #[test]
    fn a_reader_that_went_away_is_told_so_and_a_signal_is_its_own_status() {
        let mut gone = Gone;
        let mut hearing = Hearing::new(&mut gone);
        assert!(hearing.hear(b"bateri 2\nok text\n"));
        assert!(!hearing.hear(b"one line\n"));
        let exit = hearing.end(141).expect_err("a signal");
        assert_eq!((exit.code, exit.text), (141, None));

        let mut notes = Notes::default();
        let hearing = Hearing::new(&mut notes);
        assert_eq!(hearing.end(app::EXIT_NO_APP).expect_err("no app").code, 69);
        let mut notes = Notes::default();
        let mut hearing = Hearing::new(&mut notes);
        hearing.hear(b"bateri 2\nok text\nline\n");
        assert_eq!(hearing.end(1).expect_err("went away").code, 69);
        let mut notes = Notes::default();
        let mut hearing = Hearing::new(&mut notes);
        hearing.hear(b"bateri 2\nok text\nlast");
        assert!(hearing.end(0).is_ok());
        assert_eq!(
            notes.writes,
            ["last"],
            "the end of the stream is written as it is"
        );
    }
}
