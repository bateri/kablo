//! Version 1 of the messages.
//!
//! A message is a frame of a known kind on the session channel, plus the
//! session it concerns (empty for the connection-level ones). The kinds with
//! the high bit clear go client to server, the others server to client. The
//! frames of the other channel in use, the one that carries streams, are the
//! messages of [`stream`].
//! Payloads that are one fixed layout are read as a prefix (a later version
//! may append fields); payloads that may grow are [`tlv`] blocks.
//!
//! Version 1 grows only by addition: a new kind (a reader that does not know it
//! skips the frame by its length), a field appended to a fixed layout, a new entry
//! in a block. A message that exists is never changed, and its fixture never
//! with it; a change that cannot be made that way is a new version with its own
//! module and fixtures, and v1 stays readable.

use std::io::{Read, Write};
use std::time::Duration;

use crate::frame::{self, CHANNEL_SESSION, FrameDecoder, MAX_PAYLOAD, RawFrame};
use crate::tlv;
use crate::{Error, Result, SessionId};

pub mod stream;

/// The kind byte of each message.
pub mod kind {
    /// `attach`: stream a session from an offset.
    pub const ATTACH: u8 = 0x01;
    /// `detach`: stop streaming a session.
    pub const DETACH: u8 = 0x02;
    /// `resize`: the terminal's size changed.
    pub const RESIZE: u8 = 0x03;
    /// `terminate`: end the session.
    pub const TERMINATE: u8 = 0x04;
    /// `upgrade`: replace the relay with another binary.
    pub const UPGRADE: u8 = 0x05;
    /// `status`: ask for a session's state.
    pub const STATUS: u8 = 0x06;
    /// `input`: bytes for the program.
    pub const INPUT: u8 = 0x07;
    /// `list`: ask for every session.
    pub const LIST: u8 = 0x08;
    /// `new`: start a session.
    pub const NEW: u8 = 0x09;
    /// `ping`: ask the server to answer.
    pub const PING: u8 = 0x0a;
    /// `features`: ask what the server can do beyond sessions.
    pub const FEATURES: u8 = 0x0b;
    /// `ask`: ask the bridge where the asker stands for mail.
    pub const ASK: u8 = 0x0c;
    /// `decline`: refuse a ticket.
    pub const DECLINE: u8 = 0x0d;
    /// `write`: text and keys for the program, from a connection that is not
    /// attached.
    pub const WRITE: u8 = 0x0e;
    /// `read`: ask for the screen as text or as a picture, from a connection
    /// that is not attached.
    pub const READ: u8 = 0x0f;
    /// `wait`: ask to be told when the program ends, from a connection that is
    /// not attached.
    pub const WAIT: u8 = 0x10;
    /// `label`: set a session's label, or clear it.
    pub const LABEL: u8 = 0x11;
    /// `forget`: forget the past of a session: its scrollback and the record of
    /// its output before now.
    pub const FORGET: u8 = 0x12;
    /// `drop_input`: drop the input the program has not read.
    pub const DROP_INPUT: u8 = 0x13;
    /// `watch`: ask to be told of every change in what the terminal is doing, and
    /// of the program's end, from a connection that is not attached.
    pub const WATCH: u8 = 0x14;
    /// `keep`: keep the session on disk, to be started again as said here.
    pub const KEEP: u8 = 0x15;
    /// `attached`: the answer to `attach`.
    pub const ATTACHED: u8 = 0x81;
    /// `output`: bytes from the program.
    pub const OUTPUT: u8 = 0x82;
    /// `ended`: the program has exited.
    pub const ENDED: u8 = 0x83;
    /// `error`: a request failed.
    pub const ERROR: u8 = 0x84;
    /// `pong`: the answer to `ping`.
    pub const PONG: u8 = 0x85;
    /// `status_reply`: the answer to `status`.
    pub const STATUS_REPLY: u8 = 0x86;
    /// `list_reply`: the answer to `list`.
    pub const LIST_REPLY: u8 = 0x87;
    /// `created`: the answer to `new`.
    pub const CREATED: u8 = 0x88;
    /// `picture`: a piece of the screen as VT bytes.
    pub const PICTURE: u8 = 0x89;
    /// `features_reply`: the answer to `features`.
    pub const FEATURES_REPLY: u8 = 0x8a;
    /// `state`: what the session's terminal is doing, said unprompted.
    pub const STATE: u8 = 0x8b;
    /// `ask_reply`: the answer to `ask`.
    pub const ASK_REPLY: u8 = 0x8c;
    /// `ticket`: bytes are waiting for the client.
    pub const TICKET: u8 = 0x8d;
    /// `screen_text`: a piece of the screen as text, the answer to `read`.
    pub const SCREEN_TEXT: u8 = 0x8e;
}

/// The name of a message kind, for diagnostics (`"unknown"` for a kind this
/// version does not have).
pub fn kind_name(kind: u8) -> &'static str {
    match kind {
        kind::ATTACH => "attach",
        kind::DETACH => "detach",
        kind::RESIZE => "resize",
        kind::TERMINATE => "terminate",
        kind::UPGRADE => "upgrade",
        kind::STATUS => "status",
        kind::INPUT => "input",
        kind::LIST => "list",
        kind::NEW => "new",
        kind::KEEP => "keep",
        kind::PING => "ping",
        kind::FEATURES => "features",
        kind::ASK => "ask",
        kind::DECLINE => "decline",
        kind::WRITE => "write",
        kind::READ => "read",
        kind::WAIT => "wait",
        kind::WATCH => "watch",
        kind::LABEL => "label",
        kind::FORGET => "forget",
        kind::DROP_INPUT => "drop_input",
        kind::ATTACHED => "attached",
        kind::OUTPUT => "output",
        kind::ENDED => "ended",
        kind::ERROR => "error",
        kind::PONG => "pong",
        kind::STATUS_REPLY => "status_reply",
        kind::LIST_REPLY => "list_reply",
        kind::CREATED => "created",
        kind::PICTURE => "picture",
        kind::FEATURES_REPLY => "features_reply",
        kind::STATE => "state",
        kind::ASK_REPLY => "ask_reply",
        kind::TICKET => "ticket",
        kind::SCREEN_TEXT => "screen_text",
        _ => "unknown",
    }
}

/// The attach offset that means "the current end; replay nothing".
pub const OFFSET_END: u64 = u64::MAX;

/// The most program bytes one `output` message can carry.
pub const MAX_OUTPUT: usize = MAX_PAYLOAD - 8;

/// The most bytes of a screen's picture one `picture` message can carry.
pub const MAX_PICTURE: usize = MAX_PAYLOAD - 13;

/// The most bytes of a screen's text one `screen_text` message can carry.
pub const MAX_SCREEN_TEXT: usize = MAX_PAYLOAD - 13;

/// The longest label a session can be given, in bytes.
pub const MAX_LABEL: usize = 64;

/// The longest name a client can give itself when it attaches, in bytes.
pub const MAX_CLIENT_NAME: usize = 63;

/// The most connections a session serves at once, attached or not. A `status`
/// names no more attached clients than this.
pub const MAX_CLIENTS: usize = 64;

/// The most columns and rows a session's terminal can be given. The relay's
/// screen holds every cell of it twice (two screens), so a size is memory, and
/// no terminal a person has comes near these.
pub const MAX_COLS: u16 = 1000;

/// See [`MAX_COLS`].
pub const MAX_ROWS: u16 = 1000;

/// The most rows of scrollback a session's screen can be asked to keep.
pub const MAX_HISTORY: u32 = 100_000;

/// The scrollback rows a session keeps when it is not asked for any number.
pub const DEFAULT_HISTORY: u32 = 2_000;

/// The longest binary path an `upgrade` can name.
pub const MAX_PATH: usize = 4096;

/// The longest a session may keep the terminal's questions for its first client
/// ([`NewSession::wait_for_client`]), in milliseconds: a program nobody comes for is answered
/// by the session after no longer than this.
pub const MAX_WAIT_FOR_CLIENT: u32 = 10_000;

/// A terminal's size: cells and, for programs that ask, pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
    /// Width in pixels (0 when unknown).
    pub xpixel: u16,
    /// Height in pixels (0 when unknown).
    pub ypixel: u16,
}

impl Size {
    /// Bytes on the wire.
    pub const LEN: usize = 8;

    /// Whether the size is one a session's terminal can have, the unsaid
    /// (zero) included: no more than [`MAX_COLS`] by [`MAX_ROWS`].
    pub fn fits(&self) -> bool {
        self.cols <= MAX_COLS && self.rows <= MAX_ROWS
    }

    fn write(&self, out: &mut Vec<u8>) {
        for v in [self.cols, self.rows, self.xpixel, self.ypixel] {
            out.extend_from_slice(&v.to_be_bytes());
        }
    }

    fn read(fields: &mut Fields<'_>) -> Result<Size> {
        Ok(Size {
            cols: fields.u16()?,
            rows: fields.u16()?,
            xpixel: fields.u16()?,
            ypixel: fields.u16()?,
        })
    }
}

/// What a client calls itself when it attaches ("MacBook"): text for a person
/// to read in a list of who is attached, not an identity. Two clients may give
/// the same name, and the server does nothing with it but pass it on.
///
/// At most [`MAX_CLIENT_NAME`] bytes of UTF-8, never empty (a client with no
/// name has none: `None` where a name goes). A name can hold control
/// characters; whoever shows one to a person removes them first.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientName {
    len: u8,
    /// Zero past `len`, so that two equal names are equal in every byte.
    bytes: [u8; MAX_CLIENT_NAME],
}

impl ClientName {
    /// The name `name`, or `None` when it is empty or longer than
    /// [`MAX_CLIENT_NAME`] bytes.
    pub fn new(name: &str) -> Option<ClientName> {
        if name.is_empty() || name.len() > MAX_CLIENT_NAME {
            return None;
        }
        let mut bytes = [0; MAX_CLIENT_NAME];
        bytes
            .get_mut(..name.len())?
            .copy_from_slice(name.as_bytes());
        Some(ClientName {
            len: u8::try_from(name.len()).ok()?,
            bytes,
        })
    }

    /// The name `name` cut to [`MAX_CLIENT_NAME`] bytes where a character ends
    /// (a computer's name is whatever its owner typed), or `None` when it is
    /// empty.
    pub fn clipped(name: &str) -> Option<ClientName> {
        let mut end = name.len().min(MAX_CLIENT_NAME);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        ClientName::new(name.get(..end)?)
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        self.bytes
            .get(..usize::from(self.len))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or_default()
    }

    /// Reads the name of `bytes` as it is on the wire, the name alone: no bytes
    /// is no name, as is an empty one; more than [`MAX_CLIENT_NAME`] bytes or
    /// bytes that are not UTF-8 are malformed.
    fn from_bytes(bytes: &[u8], what: &'static str) -> Result<Option<ClientName>> {
        if bytes.len() > MAX_CLIENT_NAME {
            return Err(Error::Malformed(what));
        }
        let name = std::str::from_utf8(bytes).map_err(|_| Error::Malformed(what))?;
        Ok(ClientName::new(name))
    }
}

impl std::fmt::Debug for ClientName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ClientName({:?})", self.as_str())
    }
}

impl std::fmt::Display for ClientName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a client looks at the session it attaches to.
///
/// Not exhaustive, so that a field can be added without breaking whoever builds
/// one (the wire form keeps room for more flags): start from [`View::new`] and
/// set the fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct View {
    /// The client's terminal. The session's terminal takes this size before
    /// anything is sent, so a picture of the screen is made for it. A size
    /// with no columns or no rows says nothing.
    pub size: Size,
    /// Send a picture of the screen even if the offset asked for is still in
    /// the journal.
    pub picture: bool,
    /// The client's terminal answers the questions in the bytes it is given and
    /// cannot be told to keep quiet about some of them (it writes the bytes to
    /// a terminal that is not the client's own to hold back). When the bytes
    /// from the offset asked for hold a question the server has already
    /// answered, send a picture instead of them: the program must not be
    /// answered twice.
    pub picture_if_answered: bool,
    /// Keep the session for a while once this client has been told that the
    /// program ended. A session is otherwise removed as soon as a client that
    /// was attached has been told, which leaves a program that comes to read the
    /// screen afterwards with nothing; with this set the server holds it for ten
    /// minutes from the moment the first client that asked for it was told
    /// (`capture`, `read`, `wait` and `status` answer meanwhile, a `write` is
    /// refused and an `input` is dropped, as for any ended session). A server
    /// from before the bit ignores it and removes the session as it always did.
    pub keep_after_end: bool,
    /// Take the terminal: every other client attached to the session is let go,
    /// each told with `TAKEN` and this client's name, and this client is the one
    /// attached. The size is this view's. It is something the `attach` does, not
    /// something the client is: a bridge that attaches again after its connection
    /// broke does not send it again (a second take would let go whoever came after
    /// the first). A server from before the bit ignores it and attaches the client
    /// beside the others.
    pub take: bool,
    /// The client wants every byte of the stream and reads it as fast as it can
    /// (an app on the same machine, on a socket), so the terminal should wait for
    /// it: while it is behind by more than half the server's journal, the server
    /// stops reading the program's output until it has caught up, where it would
    /// otherwise go on, write over what the client has not read, and send the
    /// client a picture of the screen in place of the bytes it lost. A client that
    /// stops reading does not stall the program for good: after a second without
    /// progress the server reads on and the picture is what the client gets, as
    /// without the flag, and so it does when another client with the flag is further
    /// along: that one sets the pace, and clients without the flag have no say. Leave it off on a slow link, where a picture is what is
    /// wanted and a program that waits for the link is not. A server from before
    /// the bit ignores it, and so does a bridge from before it: a `kablo attach` that
    /// is already running decodes the view and encodes it again without the bit,
    /// whatever the relay behind it is, so `version` in `status` says only what the
    /// relay does, and the bridge on the way has to be as new as well.
    pub every_byte: bool,
    /// What the client calls itself, for the list of who is attached that
    /// `status` answers with. `None` says no name, as a client from before the
    /// name does. It is a property of the view, so a client that attaches again
    /// with the view it had (a bridge that reconnects) keeps its name.
    pub name: Option<ClientName>,
    /// Start the terminal again if it sleeps: if nothing answers for it and it is kept on
    /// disk ([`Message::Keep`]), the bridge of `kablo attach` starts it again under its own
    /// name before attaching, and the `attached` that follows says so. A client without the
    /// bit is told there is no such session, as is one whose bridge is from before it.
    pub revive: bool,
}

impl View {
    /// Bytes on the wire.
    const LEN: usize = Size::LEN + 1;

    /// A view of a terminal of this `size` that asks for none of the flags.
    pub fn new(size: Size) -> View {
        View {
            size,
            picture: false,
            picture_if_answered: false,
            keep_after_end: false,
            take: false,
            every_byte: false,
            name: None,
            revive: false,
        }
    }

    /// The wire form: a size and a flags byte (bit 0: picture, bit 1:
    /// picture if answered, bit 2: keep after the end, bit 3: take, bit 4: every
    /// byte, bit 5: start it again if it sleeps), then, if the client has
    /// a name, its length as a byte and its bytes. A view with no name ends at
    /// the flags, as it did before names.
    fn write(&self, out: &mut Vec<u8>) {
        self.size.write(out);
        out.push(
            u8::from(self.picture)
                | (u8::from(self.picture_if_answered) << 1)
                | (u8::from(self.keep_after_end) << 2)
                | (u8::from(self.take) << 3)
                | (u8::from(self.every_byte) << 4)
                | (u8::from(self.revive) << 5),
        );
        if let Some(name) = &self.name {
            out.push(name.len);
            out.extend_from_slice(name.as_str().as_bytes());
        }
    }

    /// Reads a view whose fixed part is whole. What follows it is the name, if
    /// the client sent one: a name too long for its bytes to be there, longer
    /// than [`MAX_CLIENT_NAME`] or not UTF-8 is malformed (the attach is
    /// refused, not read as one without a name). Bytes after the name are
    /// ignored.
    fn read(fields: &mut Fields<'_>) -> Result<View> {
        let size = Size::read(fields)?;
        let flags = fields.u8()?;
        let name = if fields.len() == 0 {
            None
        } else {
            let len = usize::from(fields.u8()?);
            ClientName::from_bytes(fields.bytes(len)?, fields.what)?
        };
        Ok(View {
            size,
            picture: flags & 1 != 0,
            picture_if_answered: flags & 2 != 0,
            keep_after_end: flags & 4 != 0,
            take: flags & 8 != 0,
            every_byte: flags & 16 != 0,
            name,
            revive: flags & 32 != 0,
        })
    }
}

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// It called `exit` with this status.
    Code(i32),
    /// A signal killed it.
    Signal(i32),
}

impl Exit {
    /// Bytes on the wire: a kind (0 code, 1 signal) and an `i32`.
    pub const LEN: usize = 5;

    /// The wire form.
    pub fn to_bytes(self) -> [u8; Exit::LEN] {
        let (kind, value) = match self {
            Exit::Code(v) => (0, v),
            Exit::Signal(v) => (1, v),
        };
        let [a, b, c, d] = value.to_be_bytes();
        [kind, a, b, c, d]
    }

    /// Reads the wire form; bytes past it are ignored.
    pub fn from_bytes(bytes: &[u8]) -> Result<Exit> {
        Exit::read(&mut Fields::new(bytes, "exit status"))
    }

    fn read(fields: &mut Fields<'_>) -> Result<Exit> {
        let kind = fields.u8()?;
        let value = i32::from_be_bytes(fields.array()?);
        match kind {
            0 => Ok(Exit::Code(value)),
            1 => Ok(Exit::Signal(value)),
            _ => Err(Error::Malformed("exit status")),
        }
    }
}

/// Where a session is in its life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State(pub u8);

impl State {
    /// The program is running.
    pub const RUNNING: State = State(0);
    /// The program has ended; the session waits for someone to hear of it.
    pub const ENDED: State = State(1);
    /// The relay keeps failing; the program is alive but nobody can attach.
    pub const BROKEN: State = State(2);
    /// Kept on disk and not running: an `attach` whose view asks for it starts it again. Its
    /// process id is 0. In a `list_reply` it is an entry of its own key, which a reader from
    /// before it does not see.
    pub const SLEEPING: State = State(3);
}

/// Why a request failed. A code this version does not name still arrives
/// as itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ErrorCode(pub u16);

impl ErrorCode {
    /// No session has that id.
    pub const UNKNOWN_SESSION: ErrorCode = ErrorCode(1);
    /// A session with that id exists already.
    pub const SESSION_EXISTS: ErrorCode = ErrorCode(2);
    /// The request does not make sense (a missing session id, a bad value).
    pub const BAD_REQUEST: ErrorCode = ErrorCode(3);
    /// The connection is not attached to the session.
    pub const NOT_ATTACHED: ErrorCode = ErrorCode(4);
    /// The relay could not be replaced; the old one keeps serving.
    pub const UPGRADE_FAILED: ErrorCode = ErrorCode(5);
    /// The session cannot be served right now.
    pub const UNAVAILABLE: ErrorCode = ErrorCode(6);
    /// An `input` or a `write` was not written: the program is not reading what
    /// was typed before it, and these bytes would go past what the session holds
    /// for it. None of the message was taken; the connection and every other
    /// request are unaffected.
    pub const INPUT_FULL: ErrorCode = ErrorCode(7);
    /// A `write` was not written because the program has ended: there is nothing
    /// to type to.
    pub const ENDED: ErrorCode = ErrorCode(8);
    /// Another client took the terminal (an `attach` whose view has the `take`
    /// bit): this connection is no longer attached to the session, and the text
    /// is the name that client gave itself, empty if it gave none. The
    /// connection and its other sessions are unaffected.
    pub const TAKEN: ErrorCode = ErrorCode(9);
    /// A terminal that is kept on disk could not be started again, for the reason the text
    /// gives; its record is as it was and another `attach` tries anew.
    pub const REVIVE_FAILED: ErrorCode = ErrorCode(10);
}

/// The numbers of the keys a `write` can press and of the modifiers held with
/// them, in the numbering of the kitty keyboard protocol.
///
/// A key that types a character is that character's Unicode code point, as the
/// key makes it with no modifier held (`a` for the key that types `a` and, with
/// [`mods::SHIFT`], `A`). A key that types none has the number kitty gives it:
/// the four whose number kitty's protocol writes in its sequences ([`TAB`],
/// [`ENTER`], [`ESCAPE`], [`BACKSPACE`]) and, for the function keys and the
/// others kitty writes in older forms (the arrows, [`HOME`], [`INSERT`], ...), the
/// number kitty gives them in the private use area. Each key has the one number,
/// and the other control characters are no keys. Which of the numbers a server
/// can press is the server's: it answers `BAD_REQUEST` to one it cannot.
pub mod key {
    /// Tab.
    pub const TAB: u32 = 9;
    /// Enter (return).
    pub const ENTER: u32 = 13;
    /// Escape.
    pub const ESCAPE: u32 = 27;
    /// Backspace.
    pub const BACKSPACE: u32 = 127;
    /// Insert.
    pub const INSERT: u32 = 0xe004;
    /// Delete (forward).
    pub const DELETE: u32 = 0xe005;
    /// Left arrow.
    pub const LEFT: u32 = 0xe006;
    /// Right arrow.
    pub const RIGHT: u32 = 0xe007;
    /// Up arrow.
    pub const UP: u32 = 0xe008;
    /// Down arrow.
    pub const DOWN: u32 = 0xe009;
    /// Page up.
    pub const PAGE_UP: u32 = 0xe00a;
    /// Page down.
    pub const PAGE_DOWN: u32 = 0xe00b;
    /// Home.
    pub const HOME: u32 = 0xe00c;
    /// End.
    pub const END: u32 = 0xe00d;

    /// The number of function key `n`, from F1 to F35 (`None` for another `n`).
    pub const fn function(n: u8) -> Option<u32> {
        match n {
            1..=35 => Some(0xe013 + n as u32),
            _ => None,
        }
    }

    /// The modifiers held with a key, one bit each, as the kitty protocol numbers
    /// them. A server looks at these six; the bits kitty gives the lock keys
    /// (64 and 128) are carried and not looked at.
    pub mod mods {
        /// Shift.
        pub const SHIFT: u8 = 1;
        /// Alt (option).
        pub const ALT: u8 = 2;
        /// Control.
        pub const CTRL: u8 = 4;
        /// Super (command, the logo key).
        pub const SUPER: u8 = 8;
        /// Hyper.
        pub const HYPER: u8 = 16;
        /// Meta.
        pub const META: u8 = 32;
    }
}

/// A key pressed, with the modifiers held: what a server turns into the bytes a
/// terminal in its present modes would send for it (see [`key`] for the numbers).
///
/// Not exhaustive, so that a field can be added (the kitty protocol has more to
/// say of a key press than this) without breaking whoever builds one: start from
/// [`Key::new`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Key {
    /// The key's number ([`key`]).
    pub code: u32,
    /// The modifiers held, as the bits of [`key::mods`] or-ed together.
    pub mods: u8,
}

impl Key {
    /// Bytes on the wire: the number and the modifiers.
    const LEN: usize = 5;

    /// The key of this number with these modifiers held.
    pub fn new(code: u32, mods: u8) -> Key {
        Key { code, mods }
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.code.to_be_bytes());
        out.push(self.mods);
    }

    fn read(fields: &mut Fields<'_>) -> Result<Key> {
        Ok(Key {
            code: fields.u32()?,
            mods: fields.u8()?,
        })
    }
}

/// One thing a `write` does: type text, or press a key.
///
/// Not exhaustive, so that a way of typing can be added without breaking whoever
/// matches on this: end a `match` with an arm for the ones it does not handle.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stroke {
    /// Type these bytes as they are (text a terminal takes as UTF-8; nothing in
    /// it is a key's name or is looked at).
    Text(Vec<u8>),
    /// Press this key.
    Key(Key),
}

impl Stroke {
    /// A stroke that types text.
    pub fn text(text: impl Into<Vec<u8>>) -> Stroke {
        Stroke::Text(text.into())
    }

    /// A stroke that presses the key of this number with these modifiers held.
    pub fn key(code: u32, mods: u8) -> Stroke {
        Stroke::Key(Key::new(code, mods))
    }
}

mod write_key {
    pub const TEXT: u16 = 1;
    pub const KEY: u16 = 2;
}

/// The wire form of a `write`: a [`tlv`] block that is **one list**, an entry for
/// each stroke in the order they are made, text under one key and a key press
/// under the other.
fn strokes_to_block(strokes: &[Stroke]) -> Vec<u8> {
    let mut w = tlv::Writer::new();
    for stroke in strokes {
        match stroke {
            Stroke::Text(text) => {
                w.put(write_key::TEXT, text);
            }
            Stroke::Key(key) => {
                let mut bytes = Vec::with_capacity(Key::LEN);
                key.write(&mut bytes);
                w.put(write_key::KEY, &bytes);
            }
        }
    }
    w.finish()
}

/// Reads the wire form of a `write`; an entry of a key this version does not
/// know is skipped.
fn strokes_from_block(block: &[u8]) -> Result<Vec<Stroke>> {
    let mut strokes = Vec::new();
    for entry in tlv::entries(block) {
        let (key, value) = entry?;
        match key {
            write_key::TEXT => strokes.push(Stroke::Text(value.to_vec())),
            write_key::KEY => strokes.push(Stroke::Key(Key::read(&mut Fields::new(
                value,
                "write key",
            ))?)),
            _ => {}
        }
    }
    Ok(strokes)
}

/// What a `read` asks for. Every field is optional: an empty request asks for
/// the text of the rows on screen.
///
/// Not exhaustive, so that a field can be added without breaking whoever builds
/// one: start from `Capture::default()` and set the fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Capture {
    /// The screen as the bytes that build it (`picture` messages, as an `attach`
    /// that asks for a picture is answered) in place of its text. `history` and
    /// `unwrap` say nothing of it: a picture holds the scrollback the session
    /// keeps.
    pub picture: bool,
    /// How many rows of scrollback to put above the rows on screen: the most
    /// recent this many, or all there are if there are fewer. 0 is none.
    pub history: u32,
    /// Join the rows the terminal wrapped into the line the program wrote, so a
    /// line ends where the program ended it and not at the terminal's width.
    pub unwrap: bool,
}

mod capture_key {
    pub const PICTURE: u16 = 1;
    pub const HISTORY: u16 = 2;
    pub const UNWRAP: u16 = 3;
}

impl Capture {
    /// The wire form, a [`tlv`] block with the keys in ascending order; a field
    /// at its zero is not written, so a request for the rows on screen is empty.
    pub fn to_block(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        if self.picture {
            w.put_u8(capture_key::PICTURE, 1);
        }
        if self.history != 0 {
            w.put_u32(capture_key::HISTORY, self.history);
        }
        if self.unwrap {
            w.put_u8(capture_key::UNWRAP, 1);
        }
        w.finish()
    }

    /// Reads the wire form. Every key is optional and reads as zero when absent;
    /// one that is unknown is skipped.
    pub fn from_block(block: &[u8]) -> Result<Capture> {
        let mut capture = Capture::default();
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            match key {
                capture_key::PICTURE => {
                    capture.picture = tlv::read_u8(value, "read picture")? & 1 != 0
                }
                capture_key::HISTORY => capture.history = tlv::read_u32(value, "read history")?,
                capture_key::UNWRAP => {
                    capture.unwrap = tlv::read_u8(value, "read unwrap")? & 1 != 0
                }
                _ => {}
            }
        }
        Ok(capture)
    }
}

/// A label is at most [`MAX_LABEL`] bytes: refused by whoever sends one longer and
/// by whoever reads one, so a sender cannot produce what a receiver refuses.
fn check_label(label: &str) -> Result<()> {
    if label.len() > MAX_LABEL {
        return Err(Error::Malformed("label"));
    }
    Ok(())
}

/// What becomes of the pane of a terminal when the program it was started for ends: the program is
/// what somebody asked to run ([`NewSession::program`]).
///
/// Not exhaustive, so that an ending can be added without breaking whoever matches on this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProgramEnd {
    /// The terminal ends with its program.
    Closes,
    /// The terminal carries on with the user's login shell after its program.
    StaysOpen,
}

impl ProgramEnd {
    fn to_byte(self) -> u8 {
        match self {
            ProgramEnd::Closes => 1,
            ProgramEnd::StaysOpen => 2,
        }
    }

    /// A value this version does not know says nothing: a reader from before the key skips the
    /// whole key, so the command it is given is started as any other.
    fn from_byte(byte: u8) -> Option<ProgramEnd> {
        match byte {
            1 => Some(ProgramEnd::Closes),
            2 => Some(ProgramEnd::StaysOpen),
            _ => None,
        }
    }
}

/// What a `new` asks for. Every field is optional: an empty request starts
/// the user's login shell at the server's default size.
///
/// Not exhaustive, so that a field can be added without breaking whoever builds
/// one: start from `NewSession::default()` and set the fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewSession {
    /// The command as an argument vector (never a shell string); empty means
    /// the user's login shell.
    pub argv: Vec<Vec<u8>>,
    /// Extra environment, `(name, value)`, over the defaults.
    pub env: Vec<(Vec<u8>, Vec<u8>)>,
    /// The starting directory.
    pub cwd: Option<Vec<u8>>,
    /// The starting size.
    pub size: Option<Size>,
    /// The journal's capacity in bytes.
    pub journal_size: Option<u64>,
    /// How many rows of scrollback the session's screen keeps, up to
    /// [`MAX_HISTORY`] ([`DEFAULT_HISTORY`] when not said).
    pub history: Option<u32>,
    /// The session's label, at most [`MAX_LABEL`] bytes; an empty one is none.
    pub label: Option<String>,
    /// How long, in milliseconds, the session keeps the terminal's questions (device
    /// attributes, the cursor position) for the client that asks for it, at most
    /// [`MAX_WAIT_FOR_CLIENT`]. A session answers those itself while no client is attached,
    /// so that a program nobody watches is not left waiting; but a program that is started
    /// with its session asks before the one who started it can have attached, and is then
    /// answered by the session, not by the terminal it was started for. With this, what is
    /// asked before the first client attaches is that client's to answer, and the session
    /// answers it only when no client has come in this long. `None`: answered at once.
    pub wait_for_client: Option<u32>,
    /// That the argument vector is a program somebody asked for, and what becomes of the terminal
    /// when it ends. What the machine does about such a program (finding it before anything
    /// starts, the files bateri keeps for it) is done only for a `new` that says so: the
    /// `bateri` command says it of everything it starts (the bootstrap of a server's shell too),
    /// and the bateri app of a program it starts; the app's plain shell pane and its ssh keeper
    /// do not. `None`: not said, as before, and so is a value this version does not know.
    pub program: Option<ProgramEnd>,
    /// For `keep`: the shell this request starts brings a program back itself. When the
    /// terminal is started again and its program left a resume record, the shell is given
    /// `KABLO_RUN_FILE`, a file with the command, one argument a line, which it reads and
    /// removes. Without this the server starts the program.
    pub takes_resume: bool,
    /// For `keep`: the terminal is started again only while a program of it has a resume
    /// record. Without one it is not listed, and a client that attaches to it finds nothing.
    pub only_resume: bool,
}

mod new_key {
    pub const ARG: u16 = 1;
    pub const ENV: u16 = 2;
    pub const CWD: u16 = 3;
    pub const SIZE: u16 = 4;
    pub const JOURNAL_SIZE: u16 = 5;
    pub const HISTORY: u16 = 6;
    pub const LABEL: u16 = 7;
    pub const WAIT_FOR_CLIENT: u16 = 8;
    pub const PROGRAM: u16 = 9;
    pub const TAKES_RESUME: u16 = 10;
    pub const ONLY_RESUME: u16 = 11;
}

impl NewSession {
    /// Nothing that ends up in a `CString` may hold a NUL, a variable's name
    /// is non-empty and has no `=`, a directory is not empty and a label is
    /// not longer than [`MAX_LABEL`]. Checked on both ends, so a sender cannot
    /// even produce what a receiver refuses.
    fn check(&self) -> Result<()> {
        let clean = |b: &[u8]| !b.contains(&0);
        if !self.argv.iter().all(|a| clean(a)) {
            return Err(Error::Malformed("argv"));
        }
        if !self
            .env
            .iter()
            .all(|(k, v)| !k.is_empty() && !k.contains(&b'=') && clean(k) && clean(v))
        {
            return Err(Error::Malformed("env"));
        }
        if self.cwd.as_ref().is_some_and(|c| c.is_empty() || !clean(c)) {
            return Err(Error::Malformed("cwd"));
        }
        if let Some(label) = &self.label {
            check_label(label)?;
        }
        if self
            .wait_for_client
            .is_some_and(|wait| wait > MAX_WAIT_FOR_CLIENT)
        {
            return Err(Error::Malformed("wait for client"));
        }
        Ok(())
    }

    fn encode(&self) -> Result<Vec<u8>> {
        self.check()?;
        let mut w = tlv::Writer::new();
        for arg in &self.argv {
            w.put(new_key::ARG, arg);
        }
        for (name, value) in &self.env {
            let mut entry = name.clone();
            entry.push(b'=');
            entry.extend_from_slice(value);
            w.put(new_key::ENV, &entry);
        }
        if let Some(cwd) = &self.cwd {
            w.put(new_key::CWD, cwd);
        }
        if let Some(size) = &self.size {
            let mut bytes = Vec::with_capacity(Size::LEN);
            size.write(&mut bytes);
            w.put(new_key::SIZE, &bytes);
        }
        if let Some(bytes) = self.journal_size {
            w.put_u64(new_key::JOURNAL_SIZE, bytes);
        }
        if let Some(rows) = self.history {
            w.put_u32(new_key::HISTORY, rows);
        }
        if let Some(label) = self.label.as_ref().filter(|label| !label.is_empty()) {
            w.put(new_key::LABEL, label.as_bytes());
        }
        if let Some(wait) = self.wait_for_client.filter(|wait| *wait > 0) {
            w.put_u32(new_key::WAIT_FOR_CLIENT, wait);
        }
        if let Some(end) = self.program {
            w.put_u8(new_key::PROGRAM, end.to_byte());
        }
        if self.takes_resume {
            w.put_u8(new_key::TAKES_RESUME, 1);
        }
        if self.only_resume {
            w.put_u8(new_key::ONLY_RESUME, 1);
        }
        Ok(w.finish())
    }

    fn decode(block: &[u8]) -> Result<NewSession> {
        let mut new = NewSession::default();
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            match key {
                new_key::ARG => new.argv.push(value.to_vec()),
                new_key::ENV => {
                    let (name, value) = split_env(value).ok_or(Error::Malformed("env"))?;
                    new.env.push((name.to_vec(), value.to_vec()));
                }
                new_key::CWD => new.cwd = Some(value.to_vec()),
                new_key::SIZE => new.size = Some(Size::read(&mut Fields::new(value, "size"))?),
                new_key::JOURNAL_SIZE => {
                    new.journal_size = Some(tlv::read_u64(value, "journal size")?)
                }
                new_key::HISTORY => new.history = Some(tlv::read_u32(value, "history")?),
                new_key::LABEL => {
                    new.label = Some(tlv::read_text(value, "label")?).filter(|l| !l.is_empty())
                }
                new_key::WAIT_FOR_CLIENT => {
                    new.wait_for_client =
                        Some(tlv::read_u32(value, "wait for client")?).filter(|wait| *wait > 0)
                }
                new_key::PROGRAM => {
                    new.program = ProgramEnd::from_byte(tlv::read_u8(value, "program")?)
                }
                new_key::TAKES_RESUME => {
                    new.takes_resume = tlv::read_u8(value, "takes resume")? != 0
                }
                new_key::ONLY_RESUME => new.only_resume = tlv::read_u8(value, "only resume")? != 0,
                _ => {}
            }
        }
        new.check()?;
        Ok(new)
    }
}

fn split_env(entry: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = entry.iter().position(|&b| b == b'=')?;
    let (name, rest) = entry.split_at_checked(at)?;
    Some((name, rest.get(1..)?))
}

/// What the server knows of one session.
///
/// Not exhaustive, so that a field can be added without breaking whoever builds
/// one: start from [`Status::new`] and set the fields.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Status {
    /// The session.
    pub id: SessionId,
    /// The shell's process id.
    pub pid: u32,
    /// The name of the program in the foreground of the terminal: what the
    /// system calls it, unless that is only a version number (a release kept as
    /// the file `2.1.296` and started as `claude`), and then the name it was
    /// started by.
    pub program: Option<Vec<u8>>,
    /// The foreground program's working directory.
    pub cwd: Option<Vec<u8>>,
    /// The terminal's current size.
    pub size: Size,
    /// How many clients are attached.
    pub clients: u32,
    /// Who is attached, one entry per attached client in the order their
    /// connections were made: the name the client gave itself, or `None` for one that gave
    /// none. A server that says names says one per client counted in `clients`
    /// (both are taken in the same moment); one from before the names leaves
    /// this empty, so a list shorter than `clients` is names the server did not
    /// say, not clients without one. A client that shows a name to a person
    /// removes control characters first.
    pub clients_named: Vec<Option<ClientName>>,
    /// Where the session is in its life.
    pub state: State,
    /// Total bytes the program has written so far.
    pub offset: u64,
    /// The oldest offset the journal still holds.
    pub retained_from: u64,
    /// How the program ended, once it has.
    pub exit: Option<Exit>,
    /// The version of the relay serving the session (empty if unknown).
    pub version: String,
    /// The version of the warden that keeps the session (empty if it did not
    /// say: a warden from before it did).
    pub warden_version: String,
    /// What [`TerminalState::secret`] says.
    pub secret: bool,
    /// What [`TerminalState::remote`] says.
    pub remote: Option<Vec<u8>>,
    /// What [`TerminalState::remote_port`] says.
    pub remote_port: Option<u16>,
    /// The session's label: a name a person or a program gave it, that can be
    /// changed (`None` when it has none, and for a server from before labels).
    /// A server writes at most [`MAX_LABEL`] bytes of it; a client that shows it
    /// to a person removes control characters first.
    pub label: Option<String>,
    /// When the session's own program (the shell, or the program `new` was
    /// given) started, in seconds since the Unix epoch of the clock of the
    /// machine the session is on. `None` when the server could not tell: a
    /// relay from before the key, or a process it could not read. Kept for as
    /// long as the relay lives, so a session that has ended still says it.
    pub started: Option<u64>,
    /// When the program in the foreground of the terminal started, on the same
    /// clock. Only while the session runs; `None` when it could not be read.
    pub front_started: Option<u64>,
    /// Whether the program in the foreground is the session's own: for a
    /// session opened with a shell, the shell is in front, waiting for a
    /// command. `None` when it is not known (the session has ended, or the
    /// relay is from before the key).
    pub front_is_own: Option<bool>,
    /// When the relay last read output from the terminal, on the same clock, in
    /// whole seconds. `None` before it has read any: a relay that has not
    /// heard from the program since it started, or one from before the key.
    pub output_at: Option<u64>,
    /// What the terminal's stream says of the program that runs in it (see [`Activity`]);
    /// `None` from a relay from before the key.
    pub activity: Option<Activity>,
    /// What [`TerminalState::resume`] says.
    pub resume: Option<Vec<u8>>,
}

mod status_key {
    pub const ID: u16 = 1;
    pub const PID: u16 = 2;
    pub const PROGRAM: u16 = 3;
    pub const CWD: u16 = 4;
    pub const SIZE: u16 = 5;
    pub const CLIENTS: u16 = 6;
    pub const STATE: u16 = 7;
    pub const OFFSET: u16 = 8;
    pub const RETAINED_FROM: u16 = 9;
    pub const EXIT: u16 = 10;
    pub const VERSION: u16 = 11;
    pub const WARDEN_VERSION: u16 = 12;
    pub const SECRET: u16 = 13;
    pub const REMOTE: u16 = 14;
    pub const REMOTE_PORT: u16 = 15;
    pub const LABEL: u16 = 16;
    pub const STARTED: u16 = 17;
    pub const FRONT_STARTED: u16 = 18;
    pub const FRONT_IS_OWN: u16 = 19;
    pub const OUTPUT_AT: u16 = 20;
    /// Repeated: one entry per attached client, empty for one with no name.
    pub const CLIENT_NAME: u16 = 21;
    pub const ACTIVITY: u16 = 22;
    pub const RESUME: u16 = 23;
}

impl Status {
    /// A status with everything but the id at its zero.
    pub fn new(id: SessionId) -> Status {
        Status {
            id,
            pid: 0,
            program: None,
            cwd: None,
            size: Size::default(),
            clients: 0,
            clients_named: Vec::new(),
            state: State::RUNNING,
            offset: 0,
            retained_from: 0,
            exit: None,
            version: String::new(),
            warden_version: String::new(),
            secret: false,
            remote: None,
            remote_port: None,
            label: None,
            started: None,
            front_started: None,
            front_is_own: None,
            output_at: None,
            activity: None,
            resume: None,
        }
    }

    /// The wire form, a [`tlv`] block with the keys in ascending order. What
    /// the terminal's state adds (`secret`, `remote`, `remote_port`), the label,
    /// the times and the names of the clients are written only when there is
    /// something to say, so a session with none of it and a status from before
    /// the keys existed are the same bytes.
    pub fn to_block(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        w.put(status_key::ID, self.id.as_str().as_bytes());
        w.put_u32(status_key::PID, self.pid);
        if let Some(program) = &self.program {
            w.put(status_key::PROGRAM, program);
        }
        if let Some(cwd) = &self.cwd {
            w.put(status_key::CWD, cwd);
        }
        let mut size = Vec::with_capacity(Size::LEN);
        self.size.write(&mut size);
        w.put(status_key::SIZE, &size);
        w.put_u32(status_key::CLIENTS, self.clients);
        w.put_u8(status_key::STATE, self.state.0);
        w.put_u64(status_key::OFFSET, self.offset);
        w.put_u64(status_key::RETAINED_FROM, self.retained_from);
        if let Some(exit) = self.exit {
            w.put(status_key::EXIT, &exit.to_bytes());
        }
        if !self.version.is_empty() {
            w.put(status_key::VERSION, self.version.as_bytes());
        }
        if !self.warden_version.is_empty() {
            w.put(status_key::WARDEN_VERSION, self.warden_version.as_bytes());
        }
        if self.secret {
            w.put_u8(status_key::SECRET, 1);
        }
        if let Some(remote) = &self.remote {
            w.put(status_key::REMOTE, remote);
        }
        if let Some(port) = self.remote_port {
            w.put_u16(status_key::REMOTE_PORT, port);
        }
        if let Some(label) = self.label.as_ref().filter(|label| !label.is_empty()) {
            w.put(status_key::LABEL, label.as_bytes());
        }
        if let Some(at) = self.started {
            w.put_u64(status_key::STARTED, at);
        }
        if let Some(at) = self.front_started {
            w.put_u64(status_key::FRONT_STARTED, at);
        }
        if let Some(own) = self.front_is_own {
            w.put_u8(status_key::FRONT_IS_OWN, u8::from(own));
        }
        if let Some(at) = self.output_at {
            w.put_u64(status_key::OUTPUT_AT, at);
        }
        for name in &self.clients_named {
            let name = name.as_ref().map_or("", ClientName::as_str);
            w.put(status_key::CLIENT_NAME, name.as_bytes());
        }
        if let Some(activity) = &self.activity {
            w.put(status_key::ACTIVITY, &activity.to_block());
        }
        if let Some(resume) = &self.resume {
            w.put(status_key::RESUME, resume);
        }
        w.finish()
    }

    /// Reads the wire form. Only the id is required; a key that is absent
    /// reads as its zero, one that is unknown is skipped.
    pub fn from_block(block: &[u8]) -> Result<Status> {
        let mut id = None;
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            if key == status_key::ID {
                id = Some(SessionId::from_bytes(value)?);
            }
        }
        let mut status = Status::new(id.ok_or(Error::Malformed("status without an id"))?);
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            match key {
                status_key::PID => status.pid = tlv::read_u32(value, "status pid")?,
                status_key::PROGRAM => status.program = Some(value.to_vec()),
                status_key::CWD => status.cwd = Some(value.to_vec()),
                status_key::SIZE => {
                    status.size = Size::read(&mut Fields::new(value, "status size"))?
                }
                status_key::CLIENTS => status.clients = tlv::read_u32(value, "status clients")?,
                status_key::STATE => status.state = State(tlv::read_u8(value, "status state")?),
                status_key::OFFSET => status.offset = tlv::read_u64(value, "status offset")?,
                status_key::RETAINED_FROM => {
                    status.retained_from = tlv::read_u64(value, "status retained")?
                }
                status_key::EXIT => status.exit = Some(Exit::from_bytes(value)?),
                status_key::VERSION => status.version = tlv::read_text(value, "status version")?,
                status_key::WARDEN_VERSION => {
                    status.warden_version = tlv::read_text(value, "status warden version")?
                }
                status_key::SECRET => {
                    status.secret = tlv::read_u8(value, "status secret")? & 1 != 0
                }
                status_key::REMOTE => status.remote = Some(value.to_vec()),
                status_key::REMOTE_PORT => {
                    status.remote_port = Some(tlv::read_u16(value, "status remote port")?)
                }
                status_key::LABEL => {
                    status.label =
                        Some(tlv::read_text(value, "status label")?).filter(|l| !l.is_empty())
                }
                status_key::STARTED => {
                    status.started = Some(tlv::read_u64(value, "status started")?)
                }
                status_key::FRONT_STARTED => {
                    status.front_started = Some(tlv::read_u64(value, "status front started")?)
                }
                status_key::FRONT_IS_OWN => {
                    status.front_is_own = Some(tlv::read_u8(value, "status front is own")? & 1 != 0)
                }
                status_key::OUTPUT_AT => {
                    status.output_at = Some(tlv::read_u64(value, "status output at")?)
                }
                status_key::CLIENT_NAME => {
                    if status.clients_named.len() == MAX_CLIENTS {
                        return Err(Error::Malformed("status client names"));
                    }
                    status
                        .clients_named
                        .push(ClientName::from_bytes(value, "status client name")?)
                }
                status_key::ACTIVITY => status.activity = Some(Activity::from_block(value)?),
                status_key::RESUME => status.resume = Some(value.to_vec()),
                _ => {}
            }
        }
        Ok(status)
    }
}

/// What the session's terminal is doing that the bytes of its output do not
/// say, as only the server (which holds the terminal's handle) can tell: the
/// payload of `state`. It is always the whole of it, so a field that is absent
/// now is nothing now, not "as before".
///
/// Nothing in it comes from the program's arguments except the target of a
/// remote session and, for a program the system names with a version number,
/// the last part of its first argument as its name; the rest of a command line,
/// and the environment, never leave the server.
///
/// Not exhaustive, so that a field can be added without breaking whoever builds
/// one: start from `TerminalState::default()` and set the fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TerminalState {
    /// The name of the program in the terminal's foreground (as
    /// [`Status::program`]).
    pub program: Option<Vec<u8>>,
    /// The foreground program's working directory (as [`Status::cwd`]).
    pub cwd: Option<Vec<u8>>,
    /// The terminal does not show what is typed and takes it a line at a time:
    /// what a program sets to ask for a password. Written only when set.
    pub secret: bool,
    /// The target of the interactive ssh or mosh session in the foreground, as
    /// the user typed it (`user@host`, `host`, a name from ssh's configuration;
    /// an `ssh://` target without its scheme and port); a person is shown it
    /// with control characters removed. Nothing else of the command line is
    /// in it.
    pub remote: Option<Vec<u8>>,
    /// The port the user asked ssh for (`-p`, `-o Port=` or an `ssh://`
    /// target). Absent when they asked for none, which says nothing of the port
    /// ssh will use: its configuration decides. Absent for mosh.
    pub remote_port: Option<u16>,
    /// What the program says of itself through the terminal's stream (see
    /// [`Activity`]). `None` from a relay from before the key; the one the terminal of a
    /// program that has ended says has none either.
    pub activity: Option<Activity>,
    /// The terminal's size (as [`Status::size`]). Absent when it could not be read.
    pub size: Option<Size>,
    /// The session's label (as [`Status::label`]).
    pub label: Option<String>,
    /// When the session's own program started (as [`Status::started`]).
    pub started: Option<u64>,
    /// When the program in the foreground started (as [`Status::front_started`]).
    pub front_started: Option<u64>,
    /// Whether the program in the foreground is the session's own (as
    /// [`Status::front_is_own`]).
    pub front_is_own: Option<bool>,
    /// The name of the program that comes back with the terminal after a restart, as it
    /// reported it (`OSC 7577`) and kablo accepted it; only a terminal that is kept brings one
    /// back. Never its command line. A client that shows it to a person removes control
    /// characters first.
    pub resume: Option<Vec<u8>>,
}

mod state_key {
    pub const PROGRAM: u16 = 1;
    pub const CWD: u16 = 2;
    pub const SECRET: u16 = 3;
    pub const REMOTE: u16 = 4;
    pub const REMOTE_PORT: u16 = 5;
    pub const ACTIVITY: u16 = 6;
    pub const SIZE: u16 = 7;
    pub const LABEL: u16 = 8;
    pub const STARTED: u16 = 9;
    pub const FRONT_STARTED: u16 = 10;
    pub const FRONT_IS_OWN: u16 = 11;
    pub const RESUME: u16 = 12;
}

impl TerminalState {
    /// The wire form, a [`tlv`] block with the keys in ascending order; a field
    /// with nothing to say is not written.
    pub fn to_block(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        if let Some(program) = &self.program {
            w.put(state_key::PROGRAM, program);
        }
        if let Some(cwd) = &self.cwd {
            w.put(state_key::CWD, cwd);
        }
        if self.secret {
            w.put_u8(state_key::SECRET, 1);
        }
        if let Some(remote) = &self.remote {
            w.put(state_key::REMOTE, remote);
        }
        if let Some(port) = self.remote_port {
            w.put_u16(state_key::REMOTE_PORT, port);
        }
        if let Some(activity) = &self.activity {
            w.put(state_key::ACTIVITY, &activity.to_block());
        }
        if let Some(size) = self.size {
            let mut bytes = Vec::with_capacity(Size::LEN);
            size.write(&mut bytes);
            w.put(state_key::SIZE, &bytes);
        }
        if let Some(label) = self.label.as_ref().filter(|label| !label.is_empty()) {
            w.put(state_key::LABEL, label.as_bytes());
        }
        if let Some(at) = self.started {
            w.put_u64(state_key::STARTED, at);
        }
        if let Some(at) = self.front_started {
            w.put_u64(state_key::FRONT_STARTED, at);
        }
        if let Some(own) = self.front_is_own {
            w.put_u8(state_key::FRONT_IS_OWN, u8::from(own));
        }
        if let Some(resume) = &self.resume {
            w.put(state_key::RESUME, resume);
        }
        w.finish()
    }

    /// Reads the wire form. Every key is optional and reads as nothing when
    /// absent; one that is unknown is skipped.
    pub fn from_block(block: &[u8]) -> Result<TerminalState> {
        let mut state = TerminalState::default();
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            match key {
                state_key::PROGRAM => state.program = Some(value.to_vec()),
                state_key::CWD => state.cwd = Some(value.to_vec()),
                state_key::SECRET => state.secret = tlv::read_u8(value, "state secret")? & 1 != 0,
                state_key::REMOTE => state.remote = Some(value.to_vec()),
                state_key::REMOTE_PORT => {
                    state.remote_port = Some(tlv::read_u16(value, "state remote port")?)
                }
                state_key::ACTIVITY => state.activity = Some(Activity::from_block(value)?),
                state_key::SIZE => {
                    state.size = Some(Size::read(&mut Fields::new(value, "state size"))?)
                }
                state_key::LABEL => {
                    state.label =
                        Some(tlv::read_text(value, "state label")?).filter(|l| !l.is_empty())
                }
                state_key::STARTED => state.started = Some(tlv::read_u64(value, "state started")?),
                state_key::FRONT_STARTED => {
                    state.front_started = Some(tlv::read_u64(value, "state front started")?)
                }
                state_key::FRONT_IS_OWN => {
                    state.front_is_own = Some(tlv::read_u8(value, "state front is own")? & 1 != 0)
                }
                state_key::RESUME => state.resume = Some(value.to_vec()),
                _ => {}
            }
        }
        Ok(state)
    }
}

/// The most bytes of records an [`Activity`] says: what is left out is the records that
/// come after the ones that fit, in the order the relay keeps them. A program's records
/// are at most 256 of about 2.5 KiB, which would be most of a frame (and a `list` has a
/// frame for every session); no honest program comes near this.
pub const MAX_ACTIVITY_RECORDS: usize = 64 * 1024;

/// One record of the status a program keeps for its terminal (`OSC 7501`), as the relay
/// says it. The fields are the protocol's own, as text: a reader that does not know a state
/// or a kind shows or skips it, it does not fail on it.
///
/// Not exhaustive, so that a field can be added without breaking whoever builds one: start
/// from [`StatusRecord::new`] and set the fields.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StatusRecord {
    /// What the program called the record: empty for the one of the program itself.
    pub id: String,
    /// `working`, `blocked`, `done`, `error`, `idle`, or one a newer relay knows.
    pub state: String,
    /// What kind of work the record is for, when the program said.
    pub kind: Option<String>,
    /// How far along it is, in percent.
    pub progress: Option<u8>,
    /// The program that reported it, as it said.
    pub app: Option<String>,
    /// The program the record is for: `app`, or the one of the record it hangs under.
    pub effective_app: Option<String>,
    /// A line for a person.
    pub title: Option<String>,
    /// More words for a person.
    pub msg: Option<String>,
    /// When it was last reported, in seconds since the Unix epoch of the clock of the machine
    /// the session is on. Absent for a record that was there before the relay that says it
    /// started (a takeover): the relay does not know when.
    pub updated_at: Option<u64>,
    /// When the record came into the state it is in, on the same clock; absent as
    /// `updated_at` is.
    pub since: Option<u64>,
    /// The name of the program in the foreground of the terminal when the record was last
    /// reported: whose report it is.
    pub owner: Option<Vec<u8>>,
}

mod record_key {
    pub const ID: u16 = 1;
    pub const STATE: u16 = 2;
    pub const KIND: u16 = 3;
    pub const PROGRESS: u16 = 4;
    pub const APP: u16 = 5;
    pub const EFFECTIVE_APP: u16 = 6;
    pub const TITLE: u16 = 7;
    pub const MSG: u16 = 8;
    pub const UPDATED_AT: u16 = 9;
    pub const SINCE: u16 = 10;
    pub const OWNER: u16 = 11;
}

impl StatusRecord {
    /// A record with an id and a state, and nothing else.
    pub fn new(id: &str, state: &str) -> StatusRecord {
        StatusRecord {
            id: id.to_owned(),
            state: state.to_owned(),
            kind: None,
            progress: None,
            app: None,
            effective_app: None,
            title: None,
            msg: None,
            updated_at: None,
            since: None,
            owner: None,
        }
    }

    /// The wire form, a [`tlv`] block with the keys in ascending order.
    pub fn to_block(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        w.put(record_key::ID, self.id.as_bytes());
        w.put(record_key::STATE, self.state.as_bytes());
        if let Some(kind) = &self.kind {
            w.put(record_key::KIND, kind.as_bytes());
        }
        if let Some(progress) = self.progress {
            w.put_u8(record_key::PROGRESS, progress);
        }
        if let Some(app) = &self.app {
            w.put(record_key::APP, app.as_bytes());
        }
        if let Some(app) = &self.effective_app {
            w.put(record_key::EFFECTIVE_APP, app.as_bytes());
        }
        if let Some(title) = &self.title {
            w.put(record_key::TITLE, title.as_bytes());
        }
        if let Some(msg) = &self.msg {
            w.put(record_key::MSG, msg.as_bytes());
        }
        if let Some(at) = self.updated_at {
            w.put_u64(record_key::UPDATED_AT, at);
        }
        if let Some(at) = self.since {
            w.put_u64(record_key::SINCE, at);
        }
        if let Some(owner) = &self.owner {
            w.put(record_key::OWNER, owner);
        }
        w.finish()
    }

    /// Reads the wire form; a key that is unknown is skipped, and a record has no more than
    /// the keys it has.
    pub fn from_block(block: &[u8]) -> Result<StatusRecord> {
        let mut record = StatusRecord::new("", "");
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            match key {
                record_key::ID => record.id = tlv::read_text(value, "record id")?,
                record_key::STATE => record.state = tlv::read_text(value, "record state")?,
                record_key::KIND => record.kind = Some(tlv::read_text(value, "record kind")?),
                record_key::PROGRESS => {
                    record.progress = Some(tlv::read_u8(value, "record progress")?)
                }
                record_key::APP => record.app = Some(tlv::read_text(value, "record app")?),
                record_key::EFFECTIVE_APP => {
                    record.effective_app = Some(tlv::read_text(value, "record effective app")?)
                }
                record_key::TITLE => record.title = Some(tlv::read_text(value, "record title")?),
                record_key::MSG => record.msg = Some(tlv::read_text(value, "record msg")?),
                record_key::UPDATED_AT => {
                    record.updated_at = Some(tlv::read_u64(value, "record updated at")?)
                }
                record_key::SINCE => record.since = Some(tlv::read_u64(value, "record since")?),
                record_key::OWNER => record.owner = Some(value.to_vec()),
                _ => {}
            }
        }
        Ok(record)
    }
}

/// A notification a program asked for (`OSC 9`, `OSC 777`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Notice {
    /// The title (`OSC 777` has one, `OSC 9` has none).
    pub title: Option<String>,
    /// What it says.
    pub body: String,
}

impl Notice {
    /// A notification with the words it says.
    pub fn new(title: Option<&str>, body: &str) -> Notice {
        Notice {
            title: title.map(str::to_owned),
            body: body.to_owned(),
        }
    }

    fn to_block(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        if let Some(title) = &self.title {
            w.put(1, title.as_bytes());
        }
        w.put(2, self.body.as_bytes());
        w.finish()
    }

    fn from_block(block: &[u8]) -> Result<Notice> {
        let mut notice = Notice {
            title: None,
            body: String::new(),
        };
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            match key {
                1 => notice.title = Some(tlv::read_text(value, "notice title")?),
                2 => notice.body = tlv::read_text(value, "notice body")?,
                _ => {}
            }
        }
        Ok(notice)
    }
}

/// What the terminal's stream says of the program that runs in it, as the relay keeps it
/// (the payload of the `activity` key of [`TerminalState`] and of [`Status`]). It is always
/// the whole of it: a field that is absent now is nothing now, not "as before".
///
/// The counters only grow, and are the way to tell that something happened between two
/// looks; what a counter counted last is in the field after it. A reader that sees one for
/// the first time takes it as the base: what it counted before is not an event of the reader's.
///
/// Not exhaustive, so that a field can be added without breaking whoever builds one: start
/// from `Activity::default()` and set the fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Activity {
    /// The records the program keeps. `None`: the relay does not know them (it took the
    /// place of another that told it nothing, and no program has reported since); `Some` of
    /// nothing: it knows, and there are none. The relay says a record only once it knows its
    /// state, and a record of a program that reported before the relay began carries no
    /// times.
    pub records: Option<Vec<StatusRecord>>,
    /// The title the program set for the terminal, as it set it (clipped to a bound).
    pub title: Option<String>,
    /// A command is running: the shell said it started and has not said it ended. Written
    /// only when set.
    pub command_running: bool,
    /// How many times the terminal rang.
    pub bells: u64,
    /// How many notifications programs asked for.
    pub notices: u64,
    /// The last of them.
    pub notice: Option<Notice>,
    /// How many commands ended.
    pub ended: u64,
    /// The exit code the last command that ended reported, when it did.
    pub exit: Option<i32>,
}

mod activity_key {
    /// A block of [`super::StatusRecord`]s, each under key 1: present, even when empty,
    /// when the records are known.
    pub const RECORDS: u16 = 1;
    pub const TITLE: u16 = 2;
    pub const COMMAND_RUNNING: u16 = 3;
    pub const BELLS: u16 = 4;
    pub const NOTICES: u16 = 5;
    pub const NOTICE: u16 = 6;
    pub const ENDED: u16 = 7;
    pub const EXIT: u16 = 8;
    /// One record, inside the records.
    pub const RECORD: u16 = 1;
}

impl Activity {
    /// The wire form, a [`tlv`] block with the keys in ascending order; a field with nothing
    /// to say is not written, but for the records, which are written when they are known.
    /// Records are written while they fit [`MAX_ACTIVITY_RECORDS`].
    pub fn to_block(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        if let Some(records) = &self.records {
            let mut inner = tlv::Writer::new();
            let mut size = 0;
            for record in records {
                let block = record.to_block();
                size += block.len() + tlv::ENTRY_HEADER_LEN;
                if size > MAX_ACTIVITY_RECORDS {
                    break;
                }
                inner.put(activity_key::RECORD, &block);
            }
            w.put(activity_key::RECORDS, &inner.finish());
        }
        if let Some(title) = &self.title {
            w.put(activity_key::TITLE, title.as_bytes());
        }
        if self.command_running {
            w.put_u8(activity_key::COMMAND_RUNNING, 1);
        }
        if self.bells > 0 {
            w.put_u64(activity_key::BELLS, self.bells);
        }
        if self.notices > 0 {
            w.put_u64(activity_key::NOTICES, self.notices);
        }
        if let Some(notice) = &self.notice {
            w.put(activity_key::NOTICE, &notice.to_block());
        }
        if self.ended > 0 {
            w.put_u64(activity_key::ENDED, self.ended);
        }
        if let Some(code) = self.exit {
            w.put_u32(activity_key::EXIT, u32::from_be_bytes(code.to_be_bytes()));
        }
        w.finish()
    }

    /// Reads the wire form; a key that is unknown is skipped.
    pub fn from_block(block: &[u8]) -> Result<Activity> {
        let mut activity = Activity::default();
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            match key {
                activity_key::RECORDS => {
                    let mut records = Vec::new();
                    for entry in tlv::entries(value) {
                        let (key, value) = entry?;
                        if key == activity_key::RECORD {
                            // The ones past the most a reader takes are skipped, as a
                            // key it does not know is, and the rest is read.
                            if records.len() < MAX_ACTIVITY_COUNT {
                                records.push(StatusRecord::from_block(value)?);
                            }
                        }
                    }
                    activity.records = Some(records);
                }
                activity_key::TITLE => {
                    activity.title = Some(tlv::read_text(value, "activity title")?)
                }
                activity_key::COMMAND_RUNNING => {
                    activity.command_running =
                        tlv::read_u8(value, "activity command running")? & 1 != 0
                }
                activity_key::BELLS => activity.bells = tlv::read_u64(value, "activity bells")?,
                activity_key::NOTICES => {
                    activity.notices = tlv::read_u64(value, "activity notices")?
                }
                activity_key::NOTICE => activity.notice = Some(Notice::from_block(value)?),
                activity_key::ENDED => activity.ended = tlv::read_u64(value, "activity ended")?,
                activity_key::EXIT => {
                    let raw = tlv::read_u32(value, "activity exit")?;
                    activity.exit = Some(i32::from_be_bytes(raw.to_be_bytes()))
                }
                _ => {}
            }
        }
        Ok(activity)
    }
}

/// The most records a reader takes in one [`Activity`].
const MAX_ACTIVITY_COUNT: usize = 256;

/// What a server can do beyond terminal sessions: the answer to `features`.
/// A key that is absent reads as its zero, so a server that knows nothing of
/// streams answers (if at all) with the default, which has them off.
///
/// Not exhaustive, so that a field can be added without breaking whoever builds
/// one: start from [`Features::with_streams`], [`Features::streams_off`] or the
/// default and set the fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Features {
    /// Whether the server takes [`stream`]s.
    pub streams: bool,
    /// Why not, when it knows streams and has them off: text for a person, for
    /// a log (the client removes control characters before showing it).
    pub reason: Option<String>,
    /// The most streams the server keeps open at once on a connection (0: not
    /// said, so [`stream::MAX_STREAMS`]).
    pub max_streams: u32,
    /// The largest window the server takes for a stream: a client gives no
    /// larger one (0: not said, so [`stream::MAX_WINDOW`]). What the server
    /// gives is its own choice, never more than [`stream::MAX_WINDOW`].
    pub max_window: u32,
    /// The most bytes the server takes in one stream `data` message (0: not
    /// said, so [`stream::MAX_DATA`]).
    pub max_data: u32,
    /// Whether the server runs programs for the client: a stream whose `open`
    /// is a [`stream::Command`]. Independent of `streams`: an administrator
    /// who turns streams off has not turned commands off.
    pub commands: bool,
    /// Whether the bridge keeps a mailbox and gives its client the tickets of
    /// the mail that comes to it (see [`Offers::tickets`]). Written only when
    /// set, so a bridge without one is the bytes it was before there was mail.
    pub mailbox: bool,
}

mod features_key {
    pub const STREAMS: u16 = 1;
    pub const REASON: u16 = 2;
    pub const MAX_STREAMS: u16 = 3;
    pub const MAX_WINDOW: u16 = 4;
    pub const MAX_DATA: u16 = 5;
    pub const COMMANDS: u16 = 6;
    pub const MAILBOX: u16 = 7;
}

impl Features {
    /// What a server with streams on and the limits of this version says.
    pub fn with_streams() -> Features {
        Features {
            streams: true,
            reason: None,
            max_streams: stream::MAX_STREAMS,
            max_window: stream::MAX_WINDOW,
            max_data: u32::try_from(stream::MAX_DATA).unwrap_or(u32::MAX),
            commands: false,
            mailbox: false,
        }
    }

    /// The same features, and the server runs programs too.
    pub fn with_commands(self) -> Features {
        Features {
            commands: true,
            ..self
        }
    }

    /// The same features, and the bridge keeps a mailbox.
    pub fn with_mailbox(self) -> Features {
        Features {
            mailbox: true,
            ..self
        }
    }

    /// What a server that knows streams and has them turned off says, and why.
    pub fn streams_off(why: impl Into<String>) -> Features {
        Features {
            reason: Some(why.into()),
            ..Features::default()
        }
    }

    /// The wire form, a [`tlv`] block with the keys in ascending order. A limit
    /// of zero is not written, nor is `commands` when it is clear: a reply
    /// from before commands existed, and one from a server without them, are
    /// the same bytes.
    pub fn to_block(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        w.put_u8(features_key::STREAMS, u8::from(self.streams));
        if let Some(why) = &self.reason {
            w.put(features_key::REASON, why.as_bytes());
        }
        for (key, limit) in [
            (features_key::MAX_STREAMS, self.max_streams),
            (features_key::MAX_WINDOW, self.max_window),
            (features_key::MAX_DATA, self.max_data),
        ] {
            if limit != 0 {
                w.put_u32(key, limit);
            }
        }
        if self.commands {
            w.put_u8(features_key::COMMANDS, 1);
        }
        if self.mailbox {
            w.put_u8(features_key::MAILBOX, 1);
        }
        w.finish()
    }

    /// Reads the wire form. Every key is optional and reads as its zero when
    /// absent; one that is unknown is skipped.
    pub fn from_block(block: &[u8]) -> Result<Features> {
        let mut features = Features::default();
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            match key {
                features_key::STREAMS => {
                    features.streams = tlv::read_u8(value, "features streams")? & 1 != 0
                }
                features_key::REASON => {
                    features.reason = Some(tlv::read_text(value, "features reason")?)
                }
                features_key::MAX_STREAMS => {
                    features.max_streams = tlv::read_u32(value, "features max streams")?
                }
                features_key::MAX_WINDOW => {
                    features.max_window = tlv::read_u32(value, "features max window")?
                }
                features_key::MAX_DATA => {
                    features.max_data = tlv::read_u32(value, "features max data")?
                }
                features_key::COMMANDS => {
                    features.commands = tlv::read_u8(value, "features commands")? & 1 != 0
                }
                features_key::MAILBOX => {
                    features.mailbox = tlv::read_u8(value, "features mailbox")? & 1 != 0
                }
                _ => {}
            }
        }
        Ok(features)
    }
}

/// What a client says about itself in the body of a `features`. Nothing in it is
/// a promise the bridge can check; a key that is absent reads as its zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Offers {
    /// Whether the client is an app that takes tickets: the bridge gives it one
    /// for each conversation that comes to its mailbox, and gives none to a client
    /// that did not say so.
    pub tickets: bool,
}

mod offers_key {
    pub const TICKETS: u16 = 1;
}

impl Offers {
    /// A client that takes tickets.
    pub fn with_tickets() -> Offers {
        Offers { tickets: true }
    }

    /// The wire form, a [`tlv`] block with the keys in ascending order. It is
    /// never empty, so that a body is told from the absence of one.
    pub fn to_block(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        w.put_u8(offers_key::TICKETS, u8::from(self.tickets));
        w.finish()
    }

    /// Reads the wire form. Every key is optional and reads as zero when
    /// absent; one that is unknown is skipped.
    pub fn from_block(block: &[u8]) -> Result<Offers> {
        let mut offers = Offers::default();
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            if key == offers_key::TICKETS {
                offers.tickets = tlv::read_u8(value, "features tickets")? & 1 != 0;
            }
        }
        Ok(offers)
    }
}

/// Where a bridge's client stands for mail: the payload of `ask_reply`. The
/// terminal it is about is the session id of the packet. A key that is absent
/// reads as its zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Standing {
    /// Whether the client is attached to that terminal.
    pub attached: bool,
    /// How long since the client last used that terminal when it is attached,
    /// and since it last used any terminal of the server when it is not.
    /// Using one is attaching to it or sending it input. Whole milliseconds on
    /// the wire.
    pub idle: Duration,
    /// Whether the client takes tickets (see [`Offers::tickets`]).
    pub tickets: bool,
}

mod standing_key {
    pub const ATTACHED: u16 = 1;
    pub const IDLE: u16 = 2;
    pub const TICKETS: u16 = 3;
}

impl Standing {
    /// A client that is not attached to the terminal, took no tickets, and
    /// has been idle this long.
    pub fn idle(idle: Duration) -> Standing {
        Standing {
            idle,
            ..Standing::default()
        }
    }

    /// The same, and the client is attached to the terminal.
    pub fn with_attached(self) -> Standing {
        Standing {
            attached: true,
            ..self
        }
    }

    /// The same, and the client takes tickets.
    pub fn with_tickets(self) -> Standing {
        Standing {
            tickets: true,
            ..self
        }
    }

    /// The wire form, a [`tlv`] block with the keys in ascending order.
    /// Durations too long for the field (584 million years) are written as the
    /// longest.
    pub fn to_block(&self) -> Vec<u8> {
        let mut w = tlv::Writer::new();
        w.put_u8(standing_key::ATTACHED, u8::from(self.attached));
        w.put_u64(
            standing_key::IDLE,
            u64::try_from(self.idle.as_millis()).unwrap_or(u64::MAX),
        );
        w.put_u8(standing_key::TICKETS, u8::from(self.tickets));
        w.finish()
    }

    /// Reads the wire form. Every key is optional and reads as zero when
    /// absent; one that is unknown is skipped.
    pub fn from_block(block: &[u8]) -> Result<Standing> {
        let mut standing = Standing::default();
        for entry in tlv::entries(block) {
            let (key, value) = entry?;
            match key {
                standing_key::ATTACHED => {
                    standing.attached = tlv::read_u8(value, "ask reply attached")? & 1 != 0
                }
                standing_key::IDLE => {
                    standing.idle = Duration::from_millis(tlv::read_u64(value, "ask reply idle")?)
                }
                standing_key::TICKETS => {
                    standing.tickets = tlv::read_u8(value, "ask reply tickets")? & 1 != 0
                }
                _ => {}
            }
        }
        Ok(standing)
    }
}

/// The key under which a `list_reply` block holds each session's status.
const LISTED: u16 = 1;
/// The key of an entry of a `list_reply` for a terminal that sleeps ([`State::SLEEPING`]), so
/// that a reader from before that state does not take it for a running or an ended one: it
/// skips the key.
const LISTED_SLEEPING: u16 = 2;

/// A message, without the session it concerns (see [`Packet`]).
///
/// Not exhaustive, so that a message can be added without breaking whoever
/// matches on this: end a `match` with an arm for the messages it does not
/// handle. (A reader skips a message of a kind it does not know, so such an arm
/// is reached by what a newer version of this crate adds, not by what a newer
/// peer sends.)
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Message {
    /// Client to server: stream the session starting at `offset` (or
    /// [`OFFSET_END`]). Answered by `Attached`, then a picture of the screen
    /// when the bytes asked for are gone or the `view` asks for one (or asks for
    /// one if they hold a question already answered), then `Output`s.
    Attach {
        /// The first byte the client wants.
        offset: u64,
        /// The client's terminal and what it wants shown first; `None` from
        /// a client that says neither.
        view: Option<View>,
    },
    /// Client to server: stop streaming the session; the session lives on.
    Detach,
    /// Client to server: the terminal is now this size.
    Resize(Size),
    /// Client to server: end the session (`force`: SIGKILL rather than SIGHUP).
    Terminate {
        /// Kill rather than hang up.
        force: bool,
    },
    /// Client to server: replace the session's relay with the binary at this
    /// absolute path.
    Upgrade {
        /// The path, as bytes.
        path: Vec<u8>,
    },
    /// Client to server: ask for the session's [`Status`].
    Status,
    /// Client to server: bytes for the program's terminal.
    Input(Vec<u8>),
    /// Client to server: ask for the [`Status`] of every session.
    List,
    /// Client to server: start a session. The session id in the packet is the
    /// one asked for; without one the server makes a name.
    New(NewSession),
    /// Client to server: answer with a `Pong` carrying the same bytes. A `Ping`
    /// that names a session is answered once the program's terminal has taken
    /// all the `Input` the connection sent before it: a sender that wants to
    /// know how much of what it typed has arrived sends a `Ping` after it, and a
    /// program that reads slowly delays the `Pong` and not the input. (A `Write`
    /// is not waited for: its `Pong` says it was queued whole or refused.) A server that predates this answers at
    /// once, and a client that does not wait for the `Pong` sees no difference.
    /// A `Ping` with no session is a pulse and is answered at once.
    Ping(Vec<u8>),
    /// Client to server: say what you can do beyond sessions. Answered by
    /// `FeaturesReply`, which a server that has it sends before the `Pong` of a
    /// `Ping` that follows (and one that has not skips this and sends only the
    /// `Pong`).
    Features,
    /// Client to server: the same as `Features`, and the client says what it
    /// takes. A `features` with a body that cannot be read is read as one
    /// without, so a body is never a reason to refuse the question.
    FeaturesWith(Offers),
    /// Client to server: ask where the asker stands for mail. The session id of
    /// the packet, if any, is the terminal the question is about; without one it
    /// is about the terminal the asker runs in, which the bridge finds out
    /// itself. Answered by `AskReply`.
    Ask,
    /// Client to server: the client refuses a ticket. The sender's `open` is
    /// answered `failed` with [`stream::FailCode::DECLINED`] and this text.
    Decline {
        /// The ticket refused.
        ticket: u32,
        /// In the client's own words, for a person, who sees it with control
        /// characters removed.
        text: String,
    },
    /// Client to server: type these strokes into the program, in order, from a
    /// connection that has not attached and is not counted as attached. The
    /// server turns each key into the bytes the terminal would send for it in its
    /// modes now and queues everything as one piece, as an `input` (all of it or,
    /// with `INPUT_FULL`, none; `ENDED` when the program has ended). Nothing is
    /// said when it was taken: a `ping` sent after it is answered after its error,
    /// if it has one.
    Write(Vec<Stroke>),
    /// Client to server: ask for the screen from a connection that has not
    /// attached. Answered by one or more `ScreenText`, or by a `Picture` for one
    /// that asks for it.
    Read(Capture),
    /// Client to server: ask to be told when the program ends, from a connection
    /// that has not attached. Answered by `Ended` once the program has ended and
    /// the last of what it wrote is on the screen (at once when it already has).
    /// Hearing of the end this way is not the end having been told to the
    /// session's clients: the session is kept for them as it always was.
    Wait,
    /// Client to server: ask to be told whenever what the terminal is doing changes
    /// (a [`TerminalState`], on the connection and the session it names), and when the
    /// program ends (an `Ended`, as for `Wait`), from a connection that has not attached.
    /// The first is sent at once, so that what the later ones change is known; no more
    /// is sent for what the terminal's output alone does (a program that writes text and
    /// reports nothing changes none of it). A server from before this skips the message,
    /// and says nothing: a client that has had no `TerminalState` soon after it cannot
    /// count on one.
    Watch,
    /// Client to server: the label of the session, replaced by this text, or
    /// cleared when it is empty (at most [`MAX_LABEL`] bytes). The bridge answers
    /// it, as it does `New`; nothing is said when it was done.
    Label(String),
    /// Client to server, from an attached client: forget the past of the session.
    /// The server drops the scrollback its screen keeps and the record of the
    /// output so far: a client that attaches later from an offset before this
    /// moment is told that what it asked for is gone (`Attached` with `truncated`)
    /// and is sent a picture of the screen, which has no scrollback of what came
    /// before; the screen that is shown is what it was. Clients that are attached
    /// are not affected: they get what they are owed and keep their own
    /// scrollback. Nothing is said when it was done; from a connection that is
    /// not attached it is an `error` (`NOT_ATTACHED`). A server from before this
    /// message skips it.
    /// What the server keeps of the session on disk ([`Message::Keep`]) is written
    /// again empty at once, unless `memory_only` says that only what is in memory goes.
    Forget {
        /// Only what is kept in memory is forgotten; what is on disk stays. An appended
        /// flag byte: a server from before it forgets as before.
        memory_only: bool,
    },
    /// Client to server: keep the session on disk, to be started again after the
    /// computer restarts. `request` is how it is to be started then: the command, the
    /// variables to add to the server's environment, the size and the history. The
    /// server keeps the last one said and takes the directory from the session, not
    /// from the request. A session no `keep` named writes nothing to disk. Nothing is
    /// said when it was done. A server from before this message skips it.
    Keep(NewSession),
    /// Client to server, from an attached client: drop the input the program has
    /// not read. Whatever was typed to the terminal (`Input`, `Write`, the
    /// terminal's own answers to the program's questions) and is still waiting for
    /// the program to read it, in the terminal or in the server's hands, is thrown
    /// away, so that a program that comes to read the terminal next (the shell,
    /// after the program that was in front has ended without reading all it was
    /// sent) does not find it and take it for typing. Nothing else is touched: not
    /// the program's output, the screen, the record of the output, or the
    /// program, which is neither ended nor signalled. It is harmless when nothing
    /// is waiting. Nothing is said when it was done; from a connection that is not
    /// attached it is an `error` (`NOT_ATTACHED`). A server from before this
    /// message skips it.
    DropInput,
    /// Server to client: the stream starts at `offset`; `truncated` says the
    /// bytes the client asked for are not coming and a picture is, because they
    /// had left the journal or held a question the server answered (see
    /// [`View::picture_if_answered`]).
    Attached {
        /// The offset of the first `Output` that follows (and of the picture
        /// before it, if one is sent).
        offset: u64,
        /// Whether the picture that follows takes the place of bytes the
        /// client asked for: the journal no longer held the offset asked for,
        /// or the view asked for a picture in place of bytes that hold a
        /// question the server already answered. Not set for a picture the
        /// client asked for outright.
        truncated: bool,
        /// How far the server has answered the questions the program asked its
        /// terminal: every question in the output before this offset was
        /// answered by the server, or left to a client that was attached when
        /// the output was read; the program is owed no answer to them. A client
        /// with a terminal of its own that is shown that output again must not
        /// send that terminal's answers to those questions; the program would
        /// be answered twice. 0 says nothing was answered, and is also what a
        /// server from before this field says; it is not written, so the two are
        /// the same bytes.
        answered: u64,
        /// This `attach` started the terminal again: it was kept on disk and did not run
        /// (the view asked for it, [`View::revive`]). The program is a new one.
        revived: bool,
    },
    /// Server to client: program output starting at `offset`.
    Output {
        /// The offset of the first byte of `data` in the program's output.
        offset: u64,
        /// The bytes, exactly as the program wrote them.
        data: Vec<u8>,
    },
    /// Server to client: the program has exited and everything it wrote has
    /// been sent.
    Ended(Exit),
    /// Server to client: the request failed.
    Error {
        /// Why.
        code: ErrorCode,
        /// For a log, never a program: a client strips control characters
        /// before showing it.
        text: String,
    },
    /// Server to client: the answer to `Ping`.
    Pong(Vec<u8>),
    /// Server to client: the answer to `Status`.
    StatusReply(Status),
    /// Server to client: the answer to `List`.
    ListReply(Vec<Status>),
    /// Server to client: the answer to `New`.
    Created(Status),
    /// Server to client: the answer to `Features`.
    FeaturesReply(Features),
    /// Server to client: what the session's terminal is doing (`state` on the
    /// wire; not [`State`], where the session is in its life). Sent to a client
    /// right after `Attached` and again whenever any of it changes, whole each
    /// time. A server that does not know it sends none, and a client that does
    /// not know it skips it.
    TerminalState(TerminalState),
    /// Server to client: the answer to `Ask`. The session id of the packet is the
    /// terminal the answer is about, and none when there is none.
    AskReply(Standing),
    /// Server to client: bytes are waiting for the client. The number is the
    /// ticket's, which the client answers with an `open` that carries it
    /// ([`stream::Message::OpenTicket`]) or with `Decline`. The session id of
    /// the packet is the terminal the bytes come from, and none when they come
    /// from none.
    Ticket(u32),
    /// Server to client: a piece of the screen as the bytes that build it. A
    /// picture follows an `Attached` (or answers a `Read` that asks for one, with
    /// no `Attached` before it) and is one or more pieces in order, the last
    /// without `more`; the `Output` after it, if there is one, starts at `offset`.
    Picture {
        /// The offset of the program's output the picture is of: the stream
        /// goes on from it.
        offset: u64,
        /// The columns of the terminal the picture was made for.
        cols: u16,
        /// The rows of the terminal the picture was made for.
        rows: u16,
        /// More pieces of this picture follow.
        more: bool,
        /// The bytes, to be written to a freshly reset terminal in order.
        data: Vec<u8>,
    },
    /// Server to client: a piece of the screen as text, the answer to a `Read`.
    /// The text is one or more pieces in order, all with the same `offset`, `cols`
    /// and `rows`, the last without `more`. Put together they are the lines, each
    /// ended by a line feed, and a piece may end anywhere, in the middle of a
    /// line or of a character: the text is read once it is all there.
    ScreenText {
        /// The offset of the program's output the text is of: what it has written
        /// by the time the screen was read.
        offset: u64,
        /// The columns of the terminal the text was read from.
        cols: u16,
        /// The rows of the terminal the text was read from.
        rows: u16,
        /// More pieces of this text follow.
        more: bool,
        /// The bytes of this piece.
        data: Vec<u8>,
    },
}

impl Message {
    /// An `attach` that says nothing of the client's terminal.
    pub fn attach(offset: u64) -> Message {
        Message::Attach { offset, view: None }
    }
}

impl Message {
    /// The kind byte of the message.
    pub fn kind(&self) -> u8 {
        match self {
            Message::Attach { .. } => kind::ATTACH,
            Message::Detach => kind::DETACH,
            Message::Resize(_) => kind::RESIZE,
            Message::Terminate { .. } => kind::TERMINATE,
            Message::Upgrade { .. } => kind::UPGRADE,
            Message::Status => kind::STATUS,
            Message::Input(_) => kind::INPUT,
            Message::List => kind::LIST,
            Message::New(_) => kind::NEW,
            Message::Ping(_) => kind::PING,
            Message::Features | Message::FeaturesWith(_) => kind::FEATURES,
            Message::Ask => kind::ASK,
            Message::Decline { .. } => kind::DECLINE,
            Message::Write(_) => kind::WRITE,
            Message::Read(_) => kind::READ,
            Message::Wait => kind::WAIT,
            Message::Watch => kind::WATCH,
            Message::Label(_) => kind::LABEL,
            Message::Forget { .. } => kind::FORGET,
            Message::Keep(_) => kind::KEEP,
            Message::DropInput => kind::DROP_INPUT,
            Message::Attached { .. } => kind::ATTACHED,
            Message::Output { .. } => kind::OUTPUT,
            Message::Ended(_) => kind::ENDED,
            Message::Error { .. } => kind::ERROR,
            Message::Pong(_) => kind::PONG,
            Message::StatusReply(_) => kind::STATUS_REPLY,
            Message::ListReply(_) => kind::LIST_REPLY,
            Message::Created(_) => kind::CREATED,
            Message::Picture { .. } => kind::PICTURE,
            Message::FeaturesReply(_) => kind::FEATURES_REPLY,
            Message::TerminalState(_) => kind::STATE,
            Message::AskReply(_) => kind::ASK_REPLY,
            Message::Ticket(_) => kind::TICKET,
            Message::ScreenText { .. } => kind::SCREEN_TEXT,
        }
    }

    fn payload(&self) -> Result<Vec<u8>> {
        Ok(match self {
            Message::Detach
            | Message::Status
            | Message::List
            | Message::Features
            | Message::Wait
            | Message::Watch
            | Message::Forget { memory_only: false }
            | Message::DropInput
            | Message::Ask => Vec::new(),
            Message::Forget { memory_only: true } => vec![1],
            Message::Write(strokes) => strokes_to_block(strokes),
            Message::Read(capture) => capture.to_block(),
            Message::Label(label) => {
                check_label(label)?;
                label.as_bytes().to_vec()
            }
            Message::FeaturesWith(offers) => offers.to_block(),
            Message::Decline { ticket, text } => {
                let mut out = ticket.to_be_bytes().to_vec();
                out.extend_from_slice(text.as_bytes());
                out
            }
            Message::Ticket(ticket) => ticket.to_be_bytes().to_vec(),
            Message::Attach { offset, view } => {
                let mut out = offset.to_be_bytes().to_vec();
                if let Some(view) = view {
                    view.write(&mut out);
                }
                out
            }
            Message::Resize(size) => {
                let mut out = Vec::with_capacity(Size::LEN);
                size.write(&mut out);
                out
            }
            Message::Terminate { force } => vec![u8::from(*force)],
            Message::Upgrade { path } => {
                if path.is_empty() || path.len() > MAX_PATH || path.contains(&0) {
                    return Err(Error::Malformed("upgrade path"));
                }
                path.clone()
            }
            Message::Input(bytes) | Message::Ping(bytes) | Message::Pong(bytes) => bytes.clone(),
            Message::New(new) | Message::Keep(new) => new.encode()?,
            Message::Attached {
                offset,
                truncated,
                answered,
                revived,
            } => {
                let mut out = offset.to_be_bytes().to_vec();
                out.push(u8::from(*truncated) | (u8::from(*revived) << 1));
                if *answered != 0 {
                    out.extend_from_slice(&answered.to_be_bytes());
                }
                out
            }
            Message::Output { offset, data } => {
                let mut out = Vec::with_capacity(8 + data.len());
                out.extend_from_slice(&offset.to_be_bytes());
                out.extend_from_slice(data);
                out
            }
            Message::Ended(exit) => exit.to_bytes().to_vec(),
            Message::Error { code, text } => {
                let mut out = code.0.to_be_bytes().to_vec();
                out.extend_from_slice(text.as_bytes());
                out
            }
            Message::Picture {
                offset,
                cols,
                rows,
                more,
                data,
            } => {
                if data.len() > MAX_PICTURE {
                    return Err(Error::Malformed("picture"));
                }
                let mut out = Vec::with_capacity(13 + data.len());
                out.extend_from_slice(&offset.to_be_bytes());
                out.extend_from_slice(&cols.to_be_bytes());
                out.extend_from_slice(&rows.to_be_bytes());
                out.push(u8::from(*more));
                out.extend_from_slice(data);
                out
            }
            Message::ScreenText {
                offset,
                cols,
                rows,
                more,
                data,
            } => {
                if data.len() > MAX_SCREEN_TEXT {
                    return Err(Error::Malformed("screen text"));
                }
                let mut out = Vec::with_capacity(13 + data.len());
                out.extend_from_slice(&offset.to_be_bytes());
                out.extend_from_slice(&cols.to_be_bytes());
                out.extend_from_slice(&rows.to_be_bytes());
                out.push(u8::from(*more));
                out.extend_from_slice(data);
                out
            }
            Message::StatusReply(status) | Message::Created(status) => status.to_block(),
            Message::FeaturesReply(features) => features.to_block(),
            Message::TerminalState(state) => state.to_block(),
            Message::AskReply(standing) => standing.to_block(),
            Message::ListReply(all) => {
                let mut w = tlv::Writer::new();
                for status in all {
                    let key = if status.state == State::SLEEPING {
                        LISTED_SLEEPING
                    } else {
                        LISTED
                    };
                    w.put(key, &status.to_block());
                }
                w.finish()
            }
        })
    }

    /// `Ok(None)` for a kind this version does not know.
    fn parse(kind: u8, payload: &[u8]) -> Result<Option<Message>> {
        let mut f = Fields::new(payload, kind_name(kind));
        Ok(Some(match kind {
            kind::ATTACH => {
                let offset = f.u64()?;
                // Appended after the offset by a client that has more to say; an
                // `attach` without it, or with less than a whole view after the
                // offset, is the one that was always there (what follows a fixed
                // layout is ignored). The view carries the client's name, if it
                // has one, after its flags.
                let view = if f.len() < View::LEN {
                    None
                } else {
                    Some(View::read(&mut f)?)
                };
                Message::Attach { offset, view }
            }
            kind::DETACH => Message::Detach,
            kind::RESIZE => Message::Resize(Size::read(&mut f)?),
            kind::TERMINATE => Message::Terminate {
                force: f.u8()? & 1 != 0,
            },
            kind::UPGRADE => {
                if payload.is_empty() || payload.len() > MAX_PATH || payload.contains(&0) {
                    return Err(Error::Malformed("upgrade path"));
                }
                Message::Upgrade {
                    path: payload.to_vec(),
                }
            }
            kind::STATUS => Message::Status,
            kind::INPUT => Message::Input(payload.to_vec()),
            kind::LIST => Message::List,
            kind::NEW => Message::New(NewSession::decode(payload)?),
            kind::PING => Message::Ping(payload.to_vec()),
            // A body that is not there or cannot be read is a `features` that
            // says nothing, as it has always been: the question is never refused
            // for what is said with it.
            kind::FEATURES => match Offers::from_block(payload) {
                Ok(offers) if !payload.is_empty() => Message::FeaturesWith(offers),
                _ => Message::Features,
            },
            kind::ASK => Message::Ask,
            kind::WRITE => Message::Write(strokes_from_block(payload)?),
            kind::READ => Message::Read(Capture::from_block(payload)?),
            kind::WAIT => Message::Wait,
            kind::WATCH => Message::Watch,
            kind::FORGET => Message::Forget {
                memory_only: !payload.is_empty() && f.u8()? & 1 != 0,
            },
            kind::KEEP => Message::Keep(NewSession::decode(payload)?),
            kind::DROP_INPUT => Message::DropInput,
            kind::LABEL => {
                let label = tlv::read_text(payload, "label")?;
                check_label(&label)?;
                Message::Label(label)
            }
            kind::DECLINE => Message::Decline {
                ticket: f.u32()?,
                text: String::from_utf8_lossy(f.rest()).into_owned(),
            },
            kind::ATTACHED => {
                let offset = f.u64()?;
                let flags = f.u8()?;
                let truncated = flags & 1 != 0;
                let revived = flags & 2 != 0;
                // Appended after the flags by a server that has more to say; an
                // `attached` without a whole one, as the first servers sent it,
                // answered nothing.
                let answered = if f.len() < 8 { 0 } else { f.u64()? };
                Message::Attached {
                    offset,
                    truncated,
                    answered,
                    revived,
                }
            }
            kind::OUTPUT => Message::Output {
                offset: f.u64()?,
                data: f.rest().to_vec(),
            },
            kind::ENDED => Message::Ended(Exit::read(&mut f)?),
            kind::ERROR => {
                let code = ErrorCode(f.u16()?);
                Message::Error {
                    code,
                    text: String::from_utf8_lossy(f.rest()).into_owned(),
                }
            }
            kind::PONG => Message::Pong(payload.to_vec()),
            kind::STATUS_REPLY => Message::StatusReply(Status::from_block(payload)?),
            kind::LIST_REPLY => {
                let mut all = Vec::new();
                for entry in tlv::entries(payload) {
                    let (key, value) = entry?;
                    if key == LISTED || key == LISTED_SLEEPING {
                        all.push(Status::from_block(value)?);
                    }
                }
                Message::ListReply(all)
            }
            kind::CREATED => Message::Created(Status::from_block(payload)?),
            kind::FEATURES_REPLY => Message::FeaturesReply(Features::from_block(payload)?),
            kind::STATE => Message::TerminalState(TerminalState::from_block(payload)?),
            kind::ASK_REPLY => Message::AskReply(Standing::from_block(payload)?),
            kind::TICKET => Message::Ticket(f.u32()?),
            kind::PICTURE => Message::Picture {
                offset: f.u64()?,
                cols: f.u16()?,
                rows: f.u16()?,
                more: f.u8()? & 1 != 0,
                data: f.rest().to_vec(),
            },
            kind::SCREEN_TEXT => Message::ScreenText {
                offset: f.u64()?,
                cols: f.u16()?,
                rows: f.u16()?,
                more: f.u8()? & 1 != 0,
                data: f.rest().to_vec(),
            },
            _ => return Ok(None),
        }))
    }
}

/// A message and the session it concerns: what one frame carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    /// The session, or `None` for a connection-level message (`list`, `ping`,
    /// a `new` that lets the server choose the name).
    pub session: Option<SessionId>,
    /// The message.
    pub message: Message,
}

impl Packet {
    /// A message about a session.
    pub fn about(session: SessionId, message: Message) -> Packet {
        Packet {
            session: Some(session),
            message,
        }
    }

    /// A message about the connection.
    pub fn connection(message: Message) -> Packet {
        Packet {
            session: None,
            message,
        }
    }

    /// An error, about `session` or about the connection.
    pub fn error(session: Option<SessionId>, code: ErrorCode, text: &str) -> Packet {
        Packet {
            session,
            message: Message::Error {
                code,
                text: text.to_owned(),
            },
        }
    }

    /// The frame this packet is.
    pub fn to_frame(&self) -> Result<RawFrame> {
        Ok(RawFrame {
            kind: self.message.kind(),
            channel: CHANNEL_SESSION,
            session: self
                .session
                .as_ref()
                .map(|s| s.as_str().as_bytes().to_vec())
                .unwrap_or_default(),
            payload: self.message.payload()?,
        })
    }

    /// Reads a packet out of a frame. `Ok(None)` for a frame this version
    /// skips: a channel other than the session channel, or a kind it does not
    /// know.
    pub fn from_frame(frame: RawFrame) -> Result<Option<Packet>> {
        if frame.channel != CHANNEL_SESSION {
            return Ok(None);
        }
        let Some(message) = Message::parse(frame.kind, &frame.payload)? else {
            return Ok(None);
        };
        let session = if frame.session.is_empty() {
            None
        } else {
            Some(SessionId::from_bytes(&frame.session)?)
        };
        Ok(Some(Packet { session, message }))
    }

    /// Appends the packet's bytes to `out` (for a writer that buffers).
    pub fn encode(&self, out: &mut Vec<u8>) -> Result<()> {
        frame::encode_frame(out, &self.to_frame()?)
    }
}

/// Reads the next packet, skipping frames this version does not know.
/// `Ok(None)` is the stream ending between frames. After an
/// [`Error::is_recoverable`] error the next call reads the next frame.
pub fn read_packet<R: Read>(reader: &mut R) -> Result<Option<Packet>> {
    frame::read_with(reader, Packet::from_frame)
}

/// Writes one packet.
pub fn write_packet<W: Write>(writer: &mut W, packet: &Packet) -> Result<()> {
    frame::write_frame(writer, &packet.to_frame()?)
}

/// Turns bytes pushed in arbitrary pieces into packets: [`read_packet`] for a
/// reader that cannot block.
#[derive(Debug, Default)]
pub struct PacketDecoder {
    frames: FrameDecoder,
}

impl PacketDecoder {
    /// An empty decoder.
    pub fn new() -> PacketDecoder {
        PacketDecoder::default()
    }

    /// Adds bytes that arrived.
    pub fn push(&mut self, bytes: &[u8]) {
        self.frames.push(bytes);
    }

    /// How many pushed bytes are not yet part of a returned packet.
    pub fn pending(&self) -> usize {
        self.frames.pending()
    }

    /// The next packet, or `None` when more bytes are needed.
    pub fn next_packet(&mut self) -> Result<Option<Packet>> {
        self.frames.next_with(Packet::from_frame)
    }
}

/// Reads a fixed layout field by field.
struct Fields<'a> {
    rest: &'a [u8],
    what: &'static str,
}

impl<'a> Fields<'a> {
    fn new(rest: &'a [u8], what: &'static str) -> Fields<'a> {
        Fields { rest, what }
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (head, tail) = self
            .rest
            .split_first_chunk::<N>()
            .ok_or(Error::Malformed(self.what))?;
        self.rest = tail;
        Ok(*head)
    }

    fn bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let (head, tail) = self
            .rest
            .split_at_checked(len)
            .ok_or(Error::Malformed(self.what))?;
        self.rest = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(u8::from_be_bytes(self.array()?))
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    fn len(&self) -> usize {
        self.rest.len()
    }

    fn rest(self) -> &'a [u8] {
        self.rest
    }
}
