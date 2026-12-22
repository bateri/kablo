# Changelog

All notable changes to kablo are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/).

kablo is the part of bateri that keeps terminals, and is not used anywhere
else. This file is for the people who run it and for the bateri builds that pin
a version of it and read this file when they move to the next one. Write what
they will notice, not how the code changed: the commands, what they print and
how they exit, what a session does, what the README promises, and the protocol
(`docs/PROTOCOL.md`), the public API of `kablo-proto`, the keys of `kablo list
--json` and `kablo version`, the names and targets of the release files and
where `kablo_proto::install` puts them, and the vte fork in `vendor/vte` (its
changes are listed in its `FORK.md`). Use **Added**, **Changed**, **Fixed** and
**Removed**.

A change to the protocol's format is a new protocol version, read alongside the
one before it (`docs/PROTOCOL.md`, Compatibility).

Write a change under **Unreleased** in the commit that makes it, not on the
day of the release. At release time rename the section to the new version and
date, above a new empty Unreleased. `make release` takes that section as the
release notes, which are the text of the GitHub release. A version without a
section is not released.

## [Unreleased]

### Added

- **A terminal can be kept on disk.** bateri can ask kablo to keep how a terminal was started and what it shows, so that it can be started again later. The screen and history are then written to `~/.local/share/bateri/kept/`, readable only by you, and removed when you end the terminal or exit its program; the line being typed is never in them.
- **A kept terminal comes back after a restart.** An app that asks for it gets the same terminal number, a new shell in the directory the old one was in, and the old screen and history above it. `kablo list` shows the ones waiting as `sleeping`, and `kablo end` removes one.
- **A program can come back after a restart** (`OSC 7577`, the Program Resume Protocol). A program that says how to resume it, signed with its terminal's token, is run again once when a kept terminal is started again. Apps: `resume` in `list --json`, `Status` and `TerminalState`, and `takes_resume` and `only_resume` in `keep`.

### Changed

- **`kablo-proto`: `Message::Forget` is now `Message::Forget { memory_only }`,** and there is a new message, `keep`. Forgetting with `memory_only: false` also empties what is kept on disk.
- **`kablo-proto`: starting a sleeping terminal.** `Message::Attached` has a new field, `revived`, and there are `View::revive`, `State::SLEEPING` and `ErrorCode::REVIVE_FAILED`. An app that lists terminals sees the sleeping ones only with this version of the library.
- **`kablo-screen`: the kept screen is read as it grows.** `Screen::keep` reads the rows that came since the look before and tells what became of the lines (`Change`), so writing a long history costs no more than writing a short one. The `alacritty_terminal` fork counts its history for it (`Grid::history_pushed`, `Grid::history_epoch`).

### Fixed

- **A full-screen program keeps its screen when kablo is updated under it.** A relay that was replaced built its screen again from the last 8 MiB of output, so a program that had moved to the alternate screen, set its modes or named the window before that came back on the main screen without them. The relay now leaves its screen to the next one in `<id>.screen` in the socket directory, where only you can read it, and the next relay takes the file away; the line being typed is not in it. This starts with the relay that is replaced: one from before this version leaves none.
- **The last output of a program is not lost to a pane that fell behind.** When a program ended just as bateri let go of a pane too busy to take its output, the terminal was removed before the pane came back for the rest.
- **A program that ends at once is no longer reported as one that could not start**, on a busy Mac: a terminal opened for one failed with "cannot watch the program", and a command bateri ran failed with "No such process".
- **Many terminals can be opened at once on a Mac.** One of them now and then failed with "cannot open a terminal: Unknown error: -6".
- **What a program says last is no longer lost on a Mac.** A program that printed something and ended at once, such as a command that failed, now and then left an empty screen.
- A program that gives its terminal a label as soon as it starts keeps it.

## [0.13.0] - 2026-12-14

### Added

- **`bateri events`** prints what changes in bateri as it happens, one line each: windows, tabs, panes and what the program in a terminal reports. `--json` gives the same to programs.
- **A terminal remembers what its program reports.** When a program such as Claude Code says it is working, waiting for you or done, the terminal keeps it even when no window shows it.
- **`bateri capture` points to `bateri view`** when the pane shows a page instead of a terminal.

### Changed

- **`bateri --help` is short.** It lists the commands; `bateri help COMMAND` explains one.
- **Release files are built on GitHub's machines**, and you can check where a Linux one was built with `gh attestation verify`.

## [0.12.1] - 2026-11-30

### Added

- **`bateri hotkey [toggle|show|hide|pin|unpin]`** shows, hides or toggles your bateri's hotkey window, or keeps it in
  front, from any terminal or launcher.

## [0.12.0] - 2026-11-25

### Added

- **`bateri haptic [NAME]` and `bateri sound [NAME]`.** Play one of the ready vibrations on your computer's trackpad, or one of the ready sounds on its speaker, from a terminal here or on a server. With no name the app says which there are. A bateri that does not have them yet says so and asks you to update.

### Changed

- **A session that answers for itself says it is bateri.** A program that asks its terminal who it is while nobody is attached (`CSI c`, and `ESC Z`) is told what bateri tells it, a VT220 with ANSI colour (`ESC [ ? 62 ; 22 c`), not a VT102 (`ESC [ ? 6 c`), and takes the terminal for the one it runs in. What only bateri can answer (colours, sizes in pixels, pictures) still gets no answer.

## [0.11.0] - 2026-11-23

### Added

- **An agent can read and use a program's screen.** `bateri view` prints what a pane shows and can click,
  type, fill, scroll, run a command an element offers, bring a row into view, and take a picture, so Claude
  can work with a program the way you do.
- **`bateri browser` drives a browser shown in a pane.** It can list and read pages, click, type, open an
  address, go back, reload and take a picture.
- **`bateri browser clear` and `bateri browser console`.** Empty a browser's cache or a site's data, and print
  what a page logged.
- **Your browser sign-ins follow you across Macs.** `kablo profile` keeps them on the server for your account
  only; `kablo profile off` deletes them.

## [0.10.0] - 2026-11-18

### Added

- **A `new` can mark its command as a program somebody asked for.** Key 9 of `new` (`NewSession::program`, `ProgramEnd`) says whether the terminal ends with the program or keeps a login shell after it. Such a program is looked for before the terminal starts, and runs through bateri's `start` (`kablo_bateri::paths::START`) when the machine has one. An older kablo skips the key.
- **`bateri split --float --minimized` opens the floating pane as a capsule.** The card never shows and the pane stays open when its program ends. In the app channel (still version 2) `place` takes the key `minimized`, and `Place::float` is now an `Option<Floating>`.
- **`bateri config` reads and changes the settings of this computer's bateri.** `list`, `get`, `set`, `reset` and `path`; the bateri app checks and writes the value and says what to print. In the app channel (still version 2) the verb is `config`, with the command's `words` as hex, and the answer is `ok relayed`.

### Changed

- **A program that is not there starts no terminal, with `--keep-open` too.** `bateri split`, `tab` and `window` say the program cannot be started and exit 1, where `--keep-open` used to open a pane with the error in it. A program that is there but fails when it runs still starts.
- **A session's kablo only goes forward.** `kablo upgrade` is refused when the binary is installed as a release older than the one the relay runs (`.../kablo/0.9.0/kablo`): `not replaced: 0.9.0 is older than the 0.9.1 this terminal runs`, and the session stays as it is. A build for development is exempt, whichever side it is on. Two computers that bring different releases to one server no longer carry its terminals back and forth.
- **kablo installs inside bateri's folder.** `kablo_proto::install::ROOT` is now `.local/share/bateri/kablo`, so a version is at `.local/share/bateri/kablo/<version>/kablo`. The old place stays as `FORMER_ROOT` (`.local/share/kablo`), with `former_install_dir`, `former_install_path` and `former_install_path_in` for a version installed there.
- **A Production server no longer starts with updating off.** The first program installed on a machine leaves updating on whatever the app says about the machine. The `production` line of an offer is still read.
- **`bateri` commands say bateri where they said kablo.** The lines of `bateri new`, `split`, `tab`, `window`, `rename` and of a command sent to another machine that name who failed.

## [0.9.1] - 2026-11-12

### Changed

- **A client that attaches for a picture is shown the questions a session kept for it.** A session started with a `wait` kept its terminal's questions only for a client that attached for the bytes; a pane made for a session that runs already asks for a picture of the screen, and had them answered by the session first. Such a client is now sent the screen as it stood before the questions and then the bytes that were kept, from the picture's offset, and answers them itself (`attached`'s `answered` says where they begin). A client that attaches for the end of the stream with no picture is still not shown them, and a session without a `wait` is unchanged.

### Fixed

- **A program started with `bateri split`, `tab` or `window` is answered by its pane.** The program runs before the app has made its pane and asks its terminal at once. The session answered for it, as a plain terminal, so a program that shows a view in its pane came up without it (`bateri split -- textpen FILE` opened `vi` on a server). The command now starts the terminal of a program with a `wait` of 1500 ms, which keeps the questions for the pane. A terminal with no pane to go beside and the shell of a pane with no program start as before.

## [0.9.0] - 2026-11-12

### Added

- **A session can keep the terminal's questions for the client it is started for.** A program that is started with its session asks its terminal the moment it starts, before the one who started the session can have attached, and was answered by the session itself: a program that tells terminals apart by the answer then took the client's terminal for another (an editor that shows its page in bateri opened as a plain editor when bateri started it on a server). A `new` can now say how long the session waits for its first client (`wait`, key 8 of `new`, at most 10000 ms; `NewSession::wait_for_client`, `MAX_WAIT_FOR_CLIENT`; `kablo new --wait-for-client MILLISECONDS`): until a client has attached, or the wait has passed, the session answers nothing, and the client that attaches for the bytes is told that nothing was answered and answers itself. A client that attaches for a picture or for the end of the stream is not shown the questions: for it the session answers them first, as it does when the wait passes. Without it a session answers at once, as before. A server from before this skips the key and answers at once.

## [0.8.0] - 2026-11-09

### Added

- **`bateri message` hands the last thing an agent said to the app.** `message TEXT...` sends the
  words (after `--` when the first starts with a dash), and `message --json-field FIELD` or
  `--json-field=FIELD` reads the string member FIELD of the JSON on standard
  input, which is what an agent's hook is given (Claude Code's `Stop` hook, with
  `last_assistant_message`); the verb knows no agent, the hook names the field. The text is made one
  line like `notify`'s and cut to 1000 bytes at a character, not refused. A hook must not get in the
  agent's way, so an input with no such text (no JSON, a document that is cut short or followed by
  anything, no such member at the top level, a member that is no string, one that says nothing, more
  than 1 MiB) sends nothing and ends with 0; a command written wrong is 64, and no bateri app is 69,
  as for `notify`. In the app channel (`kablo-bateri`, still version 2) the new verb `message` takes
  the key `text`, as `notify` does, and is not one of the commands a window relays to another
  machine; an app from before this change answers it with "`message` is no verb" (64).
- **`bateri package`: the programs a machine has, and asking the bateri app for them.** kablo
  keeps them in `~/.local/share/bateri/apps` and is the only one that writes it, on a computer and
  on a server alike: `apps/<name>/<version>/` holds the program, its `app.json` and the signature,
  `apps/bin/<name>` is a link to the newest, and small notes sit beside (`source`, `key`,
  `stopped`, `auto-off`, `not-here`). The folder is the record. `list`, `remove`, `auto [on|off]`
  and `not-here [NAME]...` need no bateri app. `install SOURCE [--trust KEY]` asks the app of the
  bridge for the release, judges it itself, has the file brought and puts it in; `update [NAME
  [--trust KEY]]` does that for what is here; `watch` tells the app what the machine has (`package state`) and then
  looks for newer releases once a day, for as long as the bridge that started it is there, unless `auto off` (then it only tells the state again each day); it ends, with status 69, when the app is gone, whether it had anything to look at or not. A release goes in only when the signature of its `app.json` holds, its key is the one
  approved for the program (or one kablo ships with, bateri's), it is newer than what is there, and
  the file is the one the `app.json` signs by its sum. Any other key is asked about at a terminal
  (`Trust it? [y/N]`) and refused where there is none, unless `--trust` names that very key (`install SOURCE --trust KEY` and `update NAME --trust KEY` alike; any other key is 77, even where the release's own key needs no approval, and `update` tells the app the key it was given, not the old one). What a held program prints as the way on says the key must be known to be right. A newer
  release signed with another key stops the program where it is, tells the app once, and waits for
  `update NAME` to be answered. The link only goes forward; the machine keeps the version linked, the
  one before it and any younger than thirty days. With no bateri app connected these ask for, the
  status is 69 ("no bateri is connected to bring it"); where `/etc/kablo/no-forwarding` is, they are
  refused (77).
- **The messages for it** are in `kablo_bateri::package`, version 2 like the rest: `package state`,
  `package offer` (answered `ok current` or `ok offered`, the `app.json` and its signature as hex),
  `package fetch` (answered `ok brought`) and `package key-changed`; a bateri that does not know
  them answers "is no verb" and `kablo_bateri::package::is_old` says so. The names of the folder are
  `kablo_bateri::paths` (`APPS` and the rest) and the keys kablo trusts without being asked are
  `kablo_bateri::keys`; the new crate `kablo-package` does the work on the folder.
- **A Production server starts with updating off.** The app's `ok offered` may carry a line
  `production yes` when it keeps the machine as a Production server. When it does and the program
  `install` puts in is the first on the machine (`names` of the folder is empty, read before it
  goes in), kablo writes `auto-off` before the program goes in, takes it back if the install fails (unless the person had it off already), and says so; any later install leaves the note as the person
  left it, so `bateri package auto on` stays on. A reply is read leaving out a line it does not know (a bare word too), so that the app may say more later; the line is left out when it is not for a Production
  machine, which makes the answer the text it always was. A kablo of the first build of these verbs
  (before this line) refuses an `ok offered` with it ("`offered` takes no `production`"), which only a
  Production machine is sent.
- **`app::converse_at` and `app::talk_with`** ask the app of one bridge (by its pid) instead of the
  one that was used last; a program a bridge started (`watch`) asks the one that started it.

### Changed

- **The binaries carry pencere's check of an `app.json`** (`pencere-host`, with `ed25519-dalek`
  for the signature and `serde`), as `THIRD-PARTY-LICENSES.txt` lists. Only `kablo bateri package`
  uses it; the keeper and the bridge do not.

## [0.7.0] - 2026-11-09

### Added

- **`bateri split --float` opens a pane that floats over its tab, and `bateri move pane` lifts, moves,
  resizes and sets one back.** `split [PANE | --tab TAB] --float [--at X,Y] [--size W,H]` opens the
  pane over the tab of PANE (the caller's own with none named) or the tab `--tab` names; it goes
  with no `--left`, `--right`, `--above`, `--below` and no `--ratio`, and `--at` and `--size` go with
  `--float`. `move pane [PANE] --float [--at X,Y] [--size W,H]` lifts a pane of the flat area,
  `move pane [PANE] --at X,Y` and `--size W,H` (one of them at least, both allowed) move and resize
  a floating one, and `move pane [PANE] --dock` sets it back in the flat area. Each stands alone: with
  `--beside`, `--tab`, `--new-tab` or a side it is 64, as is `--float` with `--dock`, and `--dock`
  with `--at` or `--size`. `X,Y` is the corner and `W,H` the size, whole percents of the tab from 0
  to 100, written with no sign, space or leading zero (`--at 10,20`). Whether a pane is floating
  already, or can be, is the app's to say, as 64. `tab` and `window` take none of these flags. In
  the app channel (`kablo-bateri`, still version 2) a `place` takes the new keys `float`, `at` and
  `size`, and a `move` takes `float`, `dock`, `at` and `size`; the frozen `V2_*` texts are read as they
  were, and an app from before this change answers the new keys with "takes no `float`" (64).
- **`bateri minimize [PANE]` shrinks a floating pane to a capsule, or opens it again.** It works like
  `zoom`: the pane named, or the one it runs in; whether the pane floats, so that it has a card to
  minimize, is the app's to say, as 64. In the app channel (`kablo-bateri`, still version 2) the new
  verb `minimize` takes the key `terminal`, written as `zoom`'s is; an app from before this change
  answers it with "`minimize` is no verb" (64).

## [0.6.1] - 2026-11-05

### Fixed

- **A relay that is replaced tells the next one the shell's marks.** A picture ends with the marks
  of the commands, the directories and the dock, and the relay that took over could only find the
  ones its ring still held. A program that had printed more than the ring holds came back with no
  sign that a command was running, and a terminal app took it for a shell at its prompt. The relay
  now leaves them in `<id>.marks` in the socket directory when it lets go, and the next one takes
  the file away when it goes on. The line being typed (OSC 8133 `u`) is not written to it: the next
  relay finds that in the ring. A relay that crashed leaves nothing, and the marks come back at the
  shell's next prompt. This starts with the relay that is replaced: one from before this version
  leaves nothing.

## [0.6.0] - 2026-11-05

### Added

- **`kablo bateri VERB`, the `bateri` command of a terminal app, is a command of kablo.** The
  verbs that open no terminal work: `send`, `send-key`, `capture` and `wait` (kablo's own, with
  the checks of what a pane is called), `ls`, `notify`, `focus`, `zoom`, `swap`, `rename`,
  `close`, `move` and `resize`, with `--help`. A verb the app answers (`ls`, `focus`, `move` and
  the like) asks the app connected to this machine, in a conversation of its own, in the
  text of the `kablo-bateri` crate, and prints what it says; with none connected it ends with 69,
  except `ls`, which lists what the server has, `rename pane`, which labels the session, and
  `close pane`, which ends it. A target is a terminal number (`p9`), never a bare number or a
  label; a word of another kind (`t3`, a tab) is 64 with the command that was meant. The exit
  codes are 0, 1, 64 (a mistake in the command), 69 (no app), 77 (the app refused), 124 (`wait`
  ran out of time), 128 plus the signal, and 255 (kablo's own trouble).
- **`kablo bateri split`, `tab` and `window` start the terminal and ask the app where its pane goes.**
  The terminal is started by kablo itself (numbered `p1`, `p2`, … by a counter in
  `~/.local/share/bateri/next`, which `kablo bateri --next-number` also gives to a program that
  numbers terminals of its own), in the caller's directory and with the caller's umask, and what
  the app answers is printed as the pane's number or, with `--json`, where it stands. With no
  program, or a shell named alone, the app is asked first and says who starts the terminal: it
  makes the pane itself, or answers `ok start` and the command starts the terminal with the
  bootstrap of a server's pane; with no app connected, or one that says nothing that is read, the
  pane that asked decides: one of the app on this machine (`BATERI_TAB_URL` is set) ends with 69
  (the app makes that pane), one of another machine's app (only `LC_BATERI_TAB_URL` is set, which
  `ssh` carries) starts it with the bootstrap and leaves the message in
  `~/.local/share/bateri/placing` for that app to read when it connects, and one of neither (cron,
  a shell `ssh` opened on its own) ends with 69 and says why.
  Everything the command keeps is under `~/.local/share/bateri`, and no environment variable moves
  it. `--keep-open` follows the program with the login shell on every machine. `-S SERVER` starts
  the terminal on another machine, and `p9@prod` names one of
  its terminals to `send`, `send-key`, `capture` and `wait`: the app says how that machine is
  reached: `relay`, and the command is handed to the app, which runs it there over the connection it
  keeps (kablo starts no `ssh` for it), or `here` when it is this one.
  `kablo bateri --hex` takes the words of a command written in hex, as the app of another machine
  writes them; a command that came that way asks that app, whatever its pane's environment says,
  and says nothing of a pane it has no anchor for. `--hex-here` is the same for the app of this
  machine relaying a command of a program on a server (`-S @local`): the program it names is
  started as it is, and a terminal with no program is an error that says to name one.
- **`kablo-proto` gains `tune` and `v1::Packet::error`.** `tune` is the rule for how large a
  stream's window is (`Rtt`, `Tuner`, `START`, `LEAST`, `GAIN`, `RATES`), which both ends of a
  stream apply: it was inside `kablo`, and a client that opens streams of its own takes it from
  here, so its windows are the server's. It changes no byte of the wire. `Packet::error(session,
  code, text)` makes an `error` packet, about a session or, with `None`, about the connection.

### Changed

- **A program that writes a lot, `cat` of a big file for one, reaches the terminal app faster.**
  The session sends a flood of output in larger pieces and does less bookkeeping per read; a
  keystroke's echo or a line of output still goes out at once.
- **`kablo-bateri`, the text bateri and its `bateri` command say to each other.** A new crate in
  this workspace, with no I/O and no dependency but `kablo-proto`: the `bateri 2` messages that ride
  one conversation with the app (the requests `place`, `ls`, `close`, `notify`, `focus`, `zoom`,
  `swap`, `move`, `rename`, `resize`, `ssh` and `relay`, and the replies to them), with the writer
  and the strict reader both ends share, and the names they carry (a terminal `p9`, a tab `t3`, a
  side, a shell). It is not part of kablo's frozen wire: it changes with bateri, and an app takes it
  from the same revision as `kablo-proto`. Version 2 of the text gains two words, both only ever
  sent in answer to a request that could not have been made before: `ok start` (a `place` of a
  terminal the machine that asks has not started, answered by an app that is not that machine's: start
  it and ask again) and `here` as the text of an `ssh` reply (the server named is the machine that
  asked; any other is `relay`).
- **A client that falls behind the journal now reads the end of the stream with its own side
  still open.** The server closes only its side, and reads what the client types (`input`,
  `write`) until the client closes; nothing else it sends is acted on or answered. A client that
  closes when it reads the end has nothing to change. One that has not closed in 30 seconds has
  its connection closed, and what it writes after that is lost (`docs/PROTOCOL.md`, A slow reader).
- **Protocol: a client can ask not to be lapped.** The flags byte of the `attach` view gains bit
  4, `every_byte` (`kablo-proto`: `v1::View::every_byte`, `false` from `View::new`, so this breaks
  no one that builds one). An app that sets it reads the session's stream as fast as it can and
  wants every byte of it: while it is behind by more than half the journal the relay stops
  reading the program's output, so a program that writes faster than the app reads waits instead
  of writing over what the app has not read, and the app is not sent a picture of the screen in
  place of the bytes it lost (its scrollback with them). An app that stops reading releases the
  program after a second, and is lapped as without the bit, and so is one slower than another
  client that set it: the one furthest along sets the pace, and a client without the bit has no
  say. Leave it off on a slow link, where
  the picture is the right answer; the bridge keeps the bit across a resize and a new connection
  as it does the others. A relay from before the bit ignores it, and so does a bridge from before
  it (a `kablo attach` still running from before the upgrade decodes the view and encodes it
  again without the bit, while `status` already reports the new relay), so an app reads `version`
  in `status` and goes through a bridge started after the upgrade before it relies on it
  (`docs/PROTOCOL.md`, Attach). The relay gives the socket of a client that sets the bit a larger
  send buffer (a megabyte where the system allows), for as long as the connection lasts, so it can
  write ahead of a client that reads flat out; a connection on which the bit was never set has the
  system's. An app on the session's machine that leaves the bit off is lapped sooner than it was:
  the relay reads a flood faster than a macOS socket of 8 KiB carries, and a lap closes the
  connection (`docs/PROTOCOL.md`, A slow reader), with whatever was typed in that moment. Set it.
- **The vte fork's handler gained two methods, with defaults.** `Perform::print_ascii(&str)` and
  `ansi::Handler::input_ascii(&str)` take a run of printable ASCII (`0x20..=0x7e`, never empty)
  where the parser used to call `print` and `input` for each character; the parser hands every
  maximal run of such bytes in a read to `print_ascii`, and everything else (DEL, controls,
  anything outside ASCII) goes the way it always went. The defaults call `print` and `input` per
  character, so a type that does not implement them behaves as before. A type that forwards
  `Handler` method by method (bateri's does, with `clippy::missing_trait_methods`) must forward
  `input_ascii` as well to get the gain: the default, which it would otherwise use, is the slow
  per-character path. The emulator fork (`vendor/alacritty_terminal`) implements it for `Term`
  and ends in the same state as `input` for each character would leave; it now needs the vte fork
  to build (`input_ascii` is a method of the fork's `Handler`), which an app that takes both by
  `rev` already has. See the two `FORK.md` files.
- **Two more methods of the same kind, for text outside ASCII.** `Perform::print_text(&str)` and
  `ansi::Handler::input_text(&str)` take a run of printable text that has at least one character
  outside ASCII (the ASCII around it comes along; a control, DEL or a C1 control ends the run). A
  run of ASCII alone still goes to `print_ascii` and `input_ascii`. The defaults call `print` and
  `input` for each character, so nothing changes for a type that does not implement them, and one
  that forwards `Handler` method by method must forward `input_text` as well to get the gain. The
  parser now checks UTF-8 while it dispatches, and tells the performer what it always told it
  about the same bytes; a character cut off by the end of a read is still printed whole when the
  next read completes it.
  `alacritty_terminal::term::text_width` is public: a type that wraps the handler and asks a
  character's width gets the same answer without the table.
- **The emulator fork pins `unicode-width` to exactly `0.2.2`**, the table `text_width` was made
  from. An app that takes the fork by `rev` takes that version with it, and a requirement elsewhere
  in the app's tree that rules out `0.2.2` does not resolve.

### Fixed

- **A key pressed while a program's output outruns your connection reaches the program.** `^C`
  during a big `cat` over a slow link could be lost: the session had already let go of a
  connection that fell too far behind, and the connection did not know yet. The session now reads
  what you typed until the connection has noticed. The output that was on its way still comes
  first, so on a slow link the prompt can take seconds to show.

### Removed

- **The commands for using kablo on its own: `kablo connect`, `kablo exec`, `kablo forward` and
  `kablo app`.** kablo is used through bateri, which holds the sessions' terminals and reaches a
  server by its own connection. The server side is as it was: `kablo attach` still carries
  programs and TCP connections for a client of the protocol, and `/etc/kablo/no-forwarding`
  still turns the connections off (programs are not connections, and still run). `kablo new
  --wait` and `kablo upgrade --all` are gone with them; `kablo wait` ends with a program's
  status as before.
- **`kablo list --json` no longer has `remote` and `remote_port`.** A session's state no longer
  names the target of an ssh or mosh in front; the protocol's fields for it stay and are not
  sent.

## [0.5.1] - 2026-10-31

### Fixed

- **Typing a lot at a program that reads slowly no longer loses input without a word.** A
  ping that names a session is now answered after the program's terminal has taken
  everything the connection typed to the session before it, where it used to be answered at once. A client
  that sends a ping after each batch of input knows how much of it has arrived and can hold
  the rest back, instead of overflowing the one megabyte the bridge and the session keep
  for a program that is not reading (the overflow was an `unavailable` or `input_full`
  error that did not say which input it dropped).

### For apps

- **`ping` is a barrier for the input before it.** A `Ping` that names a session gets its
  `Pong` once the program's terminal has taken all the `Input` the connection sent before the
  ping (`kablo-proto`'s `Message::Ping`); a `Write` is not waited for, as before. A ping with
  no session is a pulse and is answered at once. Through `kablo attach`, a ping that follows `Input` is sent
  on to the session, as one after `Write` always was; if the connection to the session is
  lost before the `Pong`, the ping is answered with the same `unavailable` error that a
  `Write` gets. An older server answers at once, so a client that waits for the `Pong` to
  send more must also bound how much it sends without one.

## [0.5.0] - 2026-10-30

A terminal shown from a picture, after more output than the session kept, now comes back
with its shell's prompt and commands: the picture ends with the marks a shell integration
left in the stream.

### Changed

- **A terminal shown from a picture keeps its shell's prompt.** When a client missed more
  output than the session kept (a long build, a program that redraws for an hour), the
  picture it gets now ends with the marks a shell integration left in the stream: where
  its prompts and commands started and ended, its directory and the line it is editing.
  A terminal that draws its prompts and commands from those marks shows them again,
  instead of plain text until the shell's next prompt.

### For apps

- **A picture ends with the shell's marks, in the order they came** (`kablo-screen`'s
  `Screen::image`), after the modes and before the sequence the stream stopped in, as
  `ESC ] … BEL`: every OSC 133 mark (the newest 128 KiB of them, a mark longer than 512
  bytes left out), the last OSC 7 of each host (the `file://` URL's authority; the newest
  8 hosts), and the last OSC 8133 of each kind `u`, `e`, `o`, `b`, `w` and `g` (up to
  64.5 KiB; a longer one leaves its kind with none), apart for each set of `name=` fields
  before the kind (`bt_remote=`), whatever their values. The other OSC 8133 kinds
  (`f`, `i`) say what happened once and are not told again. A full reset (`ESC c`) and a
  forgotten past (`forget_past`) leave them: a picture taken after either still has them.
  A client that reads them from a picture reads them as the past, as it reads the output
  it replays (the program is not waiting for an answer to them).

## [0.4.0] - 2026-10-24

An app can now ask a session to drop the input its program has not read, so the
shell that takes the terminal after a program ended does not type what the program
never took.

### Added

- **A client can ask a session to drop the input its program has not read.** The new
  `drop_input` request throws away what was typed to the terminal and waits there
  unread. An app uses it when a program ends without reading all it was sent, so that
  the shell that reads the terminal next does not find it and type it at its prompt.
  The program's output and the screen are not touched, and nothing is ended or
  signalled.

### For apps

- **Protocol: `drop_input` (kind 0x13).** A client request with no payload and a
  session, from an attached connection (from one that is not: `error` `NOT_ATTACHED`,
  nothing dropped; nothing is said when it was done, or when there was nothing to do).
  The session drops the input its program has not read, both what its terminal holds
  and what the session itself still holds back for the terminal (a terminal takes only
  so much at once), and does nothing else: no output, screen, journal or offset changes,
  no signal, and what is sent after it is taken by the program as ever. It is made on
  the program's side of the terminal, opened and closed again for it, because a flush
  on the master side drops the program's input on macOS but its output on Linux. A
  session whose program has ended ignores it. A relay or bridge from before this release
  skips the kind, so nothing is dropped and nothing says so; an app that needs to know
  reads `version` from `status` and sends it only to a relay from the release that has
  it (0.3.0 and earlier do not). `kablo-proto`: `v1::kind::DROP_INPUT`, `Message::DropInput`
  (`v1::kind_name` is `"drop_input"`); the kind after it, 0x14, is the first this
  version has no name for.

## [0.3.0] - 2026-10-23

A session can now be told to forget its past, so what an app cleared does not come
back when it reconnects, and a terminal that reconnects keeps the pixel mouse and
size reports the program asked for.

### Added

- **A client can ask a session to forget its history.** The new `forget` request
  (an app's clear-history command) makes the session drop the scrollback its
  screen keeps and the record of its output so far: a client that attaches later
  and asks for bytes from before that moment is told they are gone and is given
  the screen as it is, with no scrollback from before. Until now what a client had
  cleared came back with the next picture. Clients that are attached are not
  affected, and `kablo list` shows the offset the past starts at in the place it
  showed the oldest byte the session held.

### Changed

- **A picture of a session now turns on the pixel mouse and size report modes.**
  A program that asked for pointer reports in pixels (`CSI ? 1016 h`) or for the
  size in the stream (`CSI ? 2048 h`) keeps getting them from a terminal that
  reconnects, because the picture it is given says they are on; it used to leave
  them off, so the program was answered as if it had never asked. A full reset
  (`ESC c`) turns them off again.
- **A build made with `make dist` is named for its commit.** `kablo version` and
  the file names say `0.2.0-dev+<commit>` (and
  `.dirty-<digest>` when the working tree is not that commit) instead of the
  version of `Cargo.toml`, so a development build is told apart from the release
  and from every other commit; `make release` and the released files are named
  by the version as before.

### For apps

- **Protocol: `forget` (kind 0x12).** A client request with no payload and a
  session, from an attached connection (from one that is not: `error`
  `NOT_ATTACHED`, nothing forgotten; nothing is said when it was done): the
  session drops the scrollback of its screen and takes the end of the output it has
  read as the oldest offset it gives without a picture. An `attach` from an offset
  before it is answered `attached` with `truncated` and a picture, as one from an
  offset the ring has lost; the picture has no scrollback from before the forget.
  `status` key 9 (`retained` in `kablo list --json`) is that offset when it is
  later than the oldest the ring holds. Clients that are attached are given the
  bytes they are owed, including the one that asked: the ring still has them. The
  offset lives in the journal's header (the reserved bytes at 48, zero in a journal
  an earlier warden made, so the journal's layout and version are as before) and a
  relay that replaces or follows another forgets at it too. A program that holds
  the alternate screen makes the forget wait until it gives the screen back. A
  relay or bridge from before this release skips the kind, so nothing is forgotten
  and nothing says so; an app that needs to know reads `version` from `status`
  (0.2.0 does not have it). `kablo-proto`: `v1::kind::FORGET`, `Message::Forget`
  (`v1::kind_name` is `"forget"`), and `kablo-screen`: `Screen::forget_history`.

- **Pictures carry `?1016` and `?2048`.** `Screen::image` and the `picture` messages
  end, before the open sequence the stream stopped in, with `CSI ? 1016 h` and
  `CSI ? 2048 h` for the modes that are on, and write nothing for those that are
  off, so the picture of a session that never turned either on is the bytes it was.
  The screen follows them in the stream itself (alacritty drops both): a list of
  modes in one sequence counts each, `ESC c` turns both off, and the soft reset and
  the switch of screens leave them. It does not report the size when `?2048` is
  turned on; the terminal that gets the picture does. An app that feeds a picture to
  a terminal with no sink and the same two modes kept (bateri) turns them on without
  having to ask the program again.

- **Development builds are named for their commit.** `make dist` (and
  `make dist-signed` alone) names the files `kablo-<version>-dev+<commit>-<target>`,
  with `.dirty-<8 hex digits>` after the commit when the working tree has changes
  (the digest is of the changes, tracked and not), and the binary says the same in
  `kablo version`, `status` and `warden_version`; the name is told to the compiler
  (`KABLO_BUILD_VERSION`), so a plain `cargo build` is still the version of
  `Cargo.toml`. `kablo_proto::install` takes the name as it takes a release
  candidate's (`install_dir`, `artifact_name`), and its numbers are the release's
  (`0.2.0-dev+...` counts as 0.2.0 where a build is asked to be 0.2.0 or later). A
  build is named by its version alone only by `make release`, `make publish` and
  `make ship`, which still need `x.y.z`. Two builds with the same name are of the same
  sources: an app that keeps one directory per version can rely on it.

## [0.2.0] - 2026-10-22

Programs on a server can now work with the sessions there and with the app
that reaches the server: type into a session and read its screen without
attaching, name and end sessions, see who is attached, and hand bytes to the
connected app with `kablo app`.

### Added

- **`kablo app`: hand bytes to the app that is connected.** A program on a
  server (an agent in a terminal, a script, a cron job) can send bytes to the
  app that reaches that server through `kablo attach` and read bytes back:
  `kablo app` joins its standard input and output to one conversation with the
  app. kablo carries the bytes without reading them and tells the app which
  session the program runs in, or that it runs in none; what they mean is
  between the program and the app. It goes to the app that was last used at the
  program's session, or else the one last used anywhere on the machine. It ends
  with `0` when the conversation ended, `64` when it is given an argument (it
  takes none), `69` when no app that takes these conversations is connected, `1`
  for anything else that went wrong (each says what on standard error), 128 plus
  the signal's number after a signal, and `141` when whatever reads its output
  goes away. A bridge that is running when kablo is upgraded keeps no mailbox
  until its app connects again, which the message for `69` says (README, Talking
  to the app). To be reachable, each `kablo attach` now listens on a socket of
  its own in the socket directory, which it makes if it is not there, for as
  long as it runs; only the same user connects to it (README, Security).

- **Drive a session from the machine it runs on, without attaching to it:
  `kablo send`, `send-key`, `capture`, `wait` and `label`.** A program there
  (an agent, a script) types text and keys into a session, reads its screen,
  waits for its program to end and names the session, while the session goes on
  answering what its program asks its terminal and an app that shows it is not
  disturbed. `kablo send [ID] [TEXT | -]` types text without pressing Enter
  (from the input when there is none), `kablo send-key [ID] KEY...` presses
  keys (`enter`, `tab`, `escape`, `backspace`, `space`, the arrows, `home`,
  `end`, `pageup`, `pagedown`, `insert`, `delete`, `f1` to `f12`, `shift+tab`,
  `ctrl+X`, `alt+X`) as the terminal would send them in the modes the program
  has set, `kablo capture [ID] [--history ROWS] [--unwrap] [--trim] [--vt]`
  prints the screen as text or, with `--vt`, as the bytes that draw it, `kablo
  wait ID [--for TIME]` ends with the program's status (128 plus the signal's
  number after a signal) and `kablo label [ID] [TEXT]` sets or shows the
  session's label. A session is named by its id or its label (the label
  without regard to case); a name that fits more than one session does
  nothing and lists them. With no name a command means the terminal it runs
  in, and from outside every session it ends with `64`. `wait` ends with `124`
  when `--for` ran out and `255` for kablo's own trouble; the others end with
  `0`, or `1` for kablo's own trouble (`capture` ends with `141` when its output
  is closed on it). A relay replaced by `kablo upgrade`
  does not end a `wait`, and text is never typed twice. A session started by
  kablo 0.1.0 has a relay that does not know these commands: each one says so
  and names `kablo upgrade` instead of waiting for ever (README, Driving a
  session).
- **`kablo new --label TEXT` and `--wait`; `kablo list` shows labels.** A label
  is a name for a session that can be changed, at most 64 bytes. `--wait`
  prints the id, waits for the program to end, ends with its status and takes
  the session over, so it is not kept for a day. `kablo list` has a `LABEL`
  column at the end, and `kablo list --json` the key `label`.
- **`kablo end ID [--force]` ends a session's program, and `kablo here` says which
  session a program runs in.** `kablo end` hangs up on the program (the shell and
  the programs in front of it, as a closing terminal window would; `--force` kills
  them) and waits up to 5 seconds for it to end, so it works with no app attached
  and from a script or an agent. It ends with `0` once the program has ended, or
  had; with `1` when it had not ended in time, saying to try `--force`, or when
  kablo could not (no such session, a name that fits several, a relay that is too
  old, a `broken` session); `64` without a session, which is always named. As with
  `wait`, the end is kept for the clients that have not been told, so `capture`
  still reads the last output. `kablo here` prints the id of the session it runs in
  and ends with `0`, with `1` and the reason run outside every session, with `64`
  given an argument; the answer is the system's, not a variable the process could
  set, and works with any relay (README, Driving a session). A program that
  ignores `--force` too, or a `broken` session, is still ended with `kill`
  (README, Limits).

- **`kablo list` shows how long a session has been open and how long it has
  been quiet.** The new columns `AGE` and `QUIET` come before `LABEL`: the time
  since the session's program started and since it last wrote, from the process
  table and the relay's clock, without anyone attached and without reading what
  the program wrote. `-` stands for a time that is not known (a program that has
  not written since the relay began, which a replaced relay is too). `kablo
  list --json` has the keys `started`, `front_started`, `front_is_own` and
  `output_at` (README, `kablo list`).

- **`kablo list` says who is attached.** An app that attaches under a name (the
  Mac it runs on, say) is listed by that name in the `CLIENTS` column:
  `MacBook,iMac` for two, `MacBook+1` for one named and one not. A session whose
  clients have no name (`kablo connect` without `--name`, an app that gives none)
  shows how many there are, as before, and so does one served by a relay from before
  the names. `kablo list --json` has the key `clients_named`, the names in the order
  the clients' connections were made, `""` for one with none; it is left out when
  the relay does not say, except that a session nobody is attached to has `[]`
  whichever relay serves it (README, `kablo list`).

- **`kablo connect --take`: use a session from this terminal only.** The other
  clients attached to it are let go, each told which computer took it, and the
  session's terminal takes this window's size. `--name NAME` (1 to 63 bytes) is what
  this connection calls itself, to them and in `kablo list`. A `connect` whose
  session is taken says `kablo: taken by NAME; the session keeps running` (`taken by
  another client` when the one that took gave no name) and ends with `0`, as after
  Ctrl-\: the session goes on, it is just not on that terminal any more (README,
  Use).

### Fixed

- **A program kept under its version number is named by the name you started it
  with.** Claude Code, installed as a file named `2.1.296` and started as `claude`,
  was listed in `kablo list` (`PROGRAM`, `--json`'s `program`) and told to the apps
  that show the terminal as `2.1.296`; it is now `claude`. Only a program the system
  names with digits and dots alone is looked at, and only the first word of its
  command line is read for it; everything else keeps the system's name (README,
  `kablo list`).

### For apps

- **Protocol: an attached client has a name, and `status` tells whose.** The view
  of an `attach` (`docs/PROTOCOL.md`, attach) may end with a name after its flags
  byte: a length byte and that many bytes of UTF-8, at most 63. A view that ends at
  its flags, an `attach` with no view and a name of length 0 are a client with no
  name, so every `attach` from before is the bytes it was; a name too long, not all
  there or not UTF-8 makes the `attach` malformed (`BAD_REQUEST`, nothing attached,
  the connection goes on). A relay from before this release reads the view and
  ignores the name, and so does a bridge from before it (a `kablo attach` that was
  running when kablo was upgraded): it does not carry the name on. `status` (and so `list_reply` and `created`) gains key 21, one
  entry per attached client in the order their connections were made, empty for one with no name,
  as many as `clients`: a reader that does not know it skips it, and a list shorter
  than `clients` is a relay from before the names, not clients without them. The
  name is for a person to read, not an identity: two clients may have the same one,
  and one that is shown is stripped of control characters first. `kablo-proto`:
  `v1::ClientName` (at most `v1::MAX_CLIENT_NAME` bytes, made with `ClientName::new`,
  or `ClientName::clipped` for a name that may be longer), `v1::View` gains the field
  `name` (`Option<ClientName>`) and `v1::Status` gains `clients_named`
  (`Vec<Option<ClientName>>`); both are built with their constructors, so this breaks
  no one that builds them, and `Message::Attach` is unchanged. `v1::MAX_CLIENTS` (64)
  is the most connections a session serves, named now because a `status` lists no
  more clients than that. The bridge keeps the name across a resize and a new
  connection to the session, as it does the flags. `kablo list --json` gains
  `clients_named`, absent when the relay does not say.

- **Protocol: a client can take the terminal from the others.** The view of an
  `attach` gains bit 3 of its flags byte, `take`. When the server has attached the
  client, every other client attached to the session is let go: each is sent an
  `error` with the new code `TAKEN` (9) whose text is the name the client that took
  gave itself (empty if it gave none), is no longer attached, and gets no more of the
  stream; its connection stays, so a bridge goes on serving the app's other
  terminals, and the client may attach again. `input` and `resize` from it are
  answered `NOT_ATTACHED`; a connection that only waits or asks is not told. The
  terminal takes the size of the taking client's view. A server from before the bit
  ignores it and attaches the client beside the others, so an app that needs to be
  the only one reads who is attached from `status`. An error code a reader has no
  name for stays a valid `error` (`docs/PROTOCOL.md`, Compatibility): a client from
  before `TAKEN` reads it as an error about a session it is attached to, which
  `kablo connect` takes as the end of its attachment; a bridge from before it passes
  the error on but keeps the attach it remembers for a relay that starts anew, so it
  attaches the client again if its relay is replaced meanwhile (README, Limits).
  `kablo-proto`: `v1::View` gains the field `take` (`bool`) and `v1::ErrorCode` the
  constant `TAKEN`. The bridge sends a view with `take` once: it forgets the bit
  when the `attached` comes, so a connection it makes again (the relay was replaced)
  attaches as the client it is and does not let go of whoever attached since, and
  forgets the attach for a session it was told `TAKEN` about.

- **Protocol: `program` is the name a versioned release was started by.** The `program`
  of `status` (key 3, and so `list_reply` and `created`) and of `state` (key 1) is
  the name the system gives the foreground process, as before, unless that name is
  only digits and dots (a release kept as the file `2.1.296` and started through a
  link or under a name of its own): then it is the last part of the process's first
  argument (`claude`). The key, its type and its meaning, the name of the program, are
  unchanged; what changes is the value for such a program, which was the version
  number. That first word is the only part of a command line read for a program that
  is not an ssh or mosh session, the environment is still never read, and the name
  is kept as the system's when the word is empty, longer than 255 bytes or more than
  one word (a space or a control character in it). A client that shows the name to a
  person removes control characters first, as before. `docs/PROTOCOL.md` (status,
  state) and the docs of `v1::Status::program` and `v1::TerminalState` say so; the
  protocol version and the Rust API are unchanged.

- **Protocol: an ended terminal can be kept for a program that comes after the
  app.** The view of an `attach` (`docs/PROTOCOL.md`, attach) gains bit 2 of its
  flags byte, `keep after the end`. An app that sets it and is attached when the
  program ends, or attaches after, is told `ended` as before, and from that moment
  the session is kept for ten minutes more whoever else is told, whether or not the
  app stays attached: `status`, `list`, `read` and `wait` answer as they do for any
  ended session, so a program on the server that was waiting for the end of a
  terminal the app opened can still read its last screen and take its status
  (`kablo capture`, `kablo wait`); a `write` is refused and an `input` is dropped.
  The ten minutes start once, when the first such client is told (or another is,
  while such a client is attached and behind), and a session whose relay dies and
  is started again meanwhile is kept as long as before: until a client that asks is
  told again, or the day. A client that does not set the bit, and `kablo connect`
  and `kablo wait`, are as they were; `kablo new --wait` on a session an app keeps
  ends up to five seconds after the program does, because the session it would
  take over stays. A relay from before this release ignores the bit and removes the
  session as it always did: an app reads `version` in `status` before it relies on
  it. `kablo-proto`: `v1::View`
  gains the field `keep_after_end` (`bool`; it is built with `View::new`, so this
  breaks no one that builds it). The bridge keeps the bit across a resize and a new
  connection to the session, as it does the others.
- **Protocol: when things happened to a session.** `status` (and so `list_reply`
  and `created`) gains the keys 17 `started` (u64: when the session's own
  program started, in seconds since the Unix epoch of the server's clock), 18
  `front_started` (u64: when the program in the foreground did), 19
  `front_is_own` (u8: 1 when the foreground is the session's own program, which
  for a session opened with a shell is the shell waiting for a command) and 20
  `output_at` (u64: when the relay last read output, in whole seconds)
  (`docs/PROTOCOL.md`, status). They are written only when known and a reader
  that does not know them skips them, so every `status` from before is the bytes
  it was; `started` is kept after the program has ended, the others are not
  there once it has. `output_at` is the relay's clock at the read, so a relay
  does not know it until it has read output itself: not for what the program
  wrote before the relay began, nor after a relay was replaced, until the
  program writes again. An app
  reads `version` before relying on them, as with the rest.
  `kablo list --json` gains `started`, `front_started` and `output_at` (a number,
  or `null`) and `front_is_own` (`true`, `false` or `null`); nothing else of it
  changes. `kablo-proto`: `v1::Status` gains `started`, `front_started`,
  `output_at` (`Option<u64>`) and `front_is_own` (`Option<bool>`); like `label`,
  it is built with its constructor, so this breaks no one that builds it.
- **Protocol: driving a session without attaching.** An app, or a program on the
  server, can type to a session, read its screen and wait for its program to end
  from a connection that has not attached, without being counted as attached and
  without the server stopping to answer the questions the program asks its
  terminal (`docs/PROTOCOL.md`, section 5, Driving a session without attaching).
  Added to version 1 and nothing else changed: on the session channel `write`
  (0x0e: text and keys, a key being a number in the kitty keyboard protocol's
  numbering with the modifiers held), `read` (0x0f: the screen as text, with
  scrollback and wrapped rows joined if asked, or as a `picture`) and `wait`
  (0x10: answered by `ended`, which is not delivery, so the session is kept for
  the clients that have not been told) from the client, `label` (0x11: set or
  clear the session's label; the bridge answers it, as it does `new`) and
  `screen_text` (0x8e: the answer to a text `read`, in pieces with `more`) from
  the server; in `new` key 7 and in `status` key 16 (`label`, at most 64 bytes of
  UTF-8, written only when there is one); error code 8 (a `write` to a program that
  has ended). `picture` can now also answer a `read`, with no `attached` before it.
  A reader that does not know the kinds skips them, so a relay from before this
  release answers none of them: an app finds out which relay it has from `status`'s
  `version`, not from silence. A `status` and a `new` without a label are the bytes
  they were.
- **`kablo attach` serves them.** The bridge carries `write`, `read` and `wait` to
  the session's relay without attaching to it, and a `ping` that names a session
  a `write` of the client's is waiting to be confirmed at goes to that relay too,
  so its `pong` comes after the `error` that the `write` has, if it has one (any
  other `ping`, named session or not, is still the bridge's own, so a pulse is
  answered while a relay is being replaced). When the relay is replaced (`kablo upgrade`) a
  `read` and a `wait` are asked again of the new one and the client notices
  nothing; a `write` never is, because it would press the keys twice: one that
  comes while the connection to the session is being made again is answered
  `unavailable` and typed nowhere, and a `ping` whose connection is lost before
  the `pong` comes (or a `write` that finds the connection gone as it is sent) is
  answered `unavailable` instead, which says the `write` may or may not have been
  typed. The bridge answers `label` by writing the session's label to a file
  in the socket directory, which the relay reads for `status` and removes when the
  session is gone (`UNKNOWN_SESSION` when there is no such session); a `new` that
  carries a label makes it, and a session made under the name of one that is gone
  does not have its label.
- **`kablo-proto`: the API for it.** `v1::Message` gains `Write(Vec<Stroke>)`,
  `Read(Capture)`, `Wait`, `Label(String)` and `ScreenText { offset, cols, rows,
  more, data }`; `v1::kind` gains `WRITE`, `READ`, `WAIT`, `LABEL` and
  `SCREEN_TEXT`; `v1::ErrorCode` gains `ENDED`. `v1::Stroke` (not exhaustive: `text`
  or `key`, made with `Stroke::text` and `Stroke::key`), `v1::Key` (not
  exhaustive: `code` and `mods`, made with `Key::new`) and `v1::Capture` (not
  exhaustive: `picture`, `history`, `unwrap`; `to_block` and `from_block`) are new,
  as is `v1::key` with the numbers of the keys, `key::function(n)` for F1 to F35 and
  `key::mods` for the modifiers' bits. `v1::Status` and `v1::NewSession` gain the
  field `label` (`Option<String>`; both are built with their constructors, so this
  breaks no one that builds them), and `v1::MAX_LABEL` (64) and
  `v1::MAX_SCREEN_TEXT` are new. A label over `MAX_LABEL` is refused when it is
  sent and when it is read, in a `label` and in a `new`; a `status` carries what the
  server says and is read whole.
- **`kablo end` and `kablo here`, and what an app can rely on of them.** `kablo end
  ID [--force]` sends the protocol's `terminate` (`force`: `--force`) to the session
  and, on the same connection, a `wait` for 5 seconds; it ends with `0` when `ended`
  came (or the session's `status` already said `ended`, in which case nothing is
  sent), `1` when it did not come in time or kablo could not (the session cannot
  take a `terminate` when its warden is gone: `unavailable`, which it reports), and
  `64` when no session is named. The `wait` is not delivery, so the session is kept
  for the clients that have not been told, and a relay from before 0.2.0 is refused
  as the other commands do. `kablo here` prints the session's id and a newline,
  asking every running session's `status` and no more, and ends with `0`; outside
  every session with `1` and the reason, and with `64` for an argument. Both end
  as `send`, `send-key`, `capture` and `label` do: `0`, `1` for kablo's own
  trouble, `64` for a command line that does not parse.
- **The commands that drive a session, and what an app can rely on of them.** A
  relay from kablo 0.2.0 on takes the messages above and a label; a session's
  `status` says which release serves it (`version`), and a program or an app that
  wants these reads that, because an older relay answers none of them. `kablo
  list --json` gains the key `label` (a string, or `null` for a session with
  none; nothing else of it changes). The exit status of `kablo wait` and `kablo
  new --wait` is the program's (its exit code, or 128 plus the signal's number),
  `124` when `--for` ran out and `255` when kablo itself could not (no such
  session, a name that fits several, a relay that is too old, the connection
  lost); `kablo send`, `send-key`, `capture` and `label` end with `0`, with `1`
  when kablo could not, and with `64` for a command line that does not parse
  (`capture` also ends quietly with `141` if whatever reads its output goes away).
  A program's own `124` or `255` cannot be told from kablo's by the status alone.
- **Protocol: mail.** A program on the server can hand bytes to the app that is
  connected, and get bytes back, with kablo carrying them unread and saying which
  terminal they come from (`docs/PROTOCOL.md`, section 5, Mail). Added to
  version 1 and nothing else changed: on the session channel `ask` (0x0c) and
  `decline` (0x0d) from the client, `ask_reply` (0x8c) and `ticket` (0x8d) from
  the bridge; on the stream channel an `open` key 6 (`ticket`) and failure code 9
  (the app declined); in `features` an optional body (key 1, `tickets`: the app
  takes tickets) and in `features_reply` key 7 (`mailbox`). A reader that does
  not know them skips them, so an older bridge or app is unaffected and an app
  tells an older bridge from one with a mailbox by `mailbox` being absent. The
  sender's side is the command `kablo app` (below).
- **`kablo app`: the sender, and what an app can rely on of it.** It asks the
  mailbox of every bridge on the machine (`ask`), keeps the bridges whose client
  takes tickets (`tickets` in `ask_reply`), and opens the conversation on the one
  attached to the terminal it runs in that was used last (`idle` least), or else
  the one used last of all; an app is `attached` to a terminal by attaching to it
  and is used by attaching, typing or connecting, so the app that connected again
  after a lost connection is chosen over the half-dead bridge it left. A
  conversation is a stream: the sender's input is `data` and then `eof`, the
  app's output is `data`, and the app's `close` ends it (what the app sent before
  is still written out); both ending with `eof` ends it as well. The sender waits
  5 seconds for a bridge to answer `ask` and 10 for the app to answer a ticket
  (it then sends `close`), and nowhere else; a bridge that does not answer is
  left out. Exit codes: `0` ended, `69` no app that takes tickets is connected
  (no mailbox, no client that says `tickets`, or the bridge's `failed` code 2
  with no client to give a ticket to), `64` an argument was given, `1` the app
  declined (code 9), did not answer, went away without `close`, the bridge
  refused for another reason (`failed` code 5 or 8: a window or a number of
  streams over a limit, tickets used up, the terminal could not be looked for) or
  the conversation could not be written, and 128 plus the signal's number when it
  was ended by `SIGINT`, `SIGTERM` or `SIGHUP` (141 for `SIGPIPE`: whatever reads
  its output went away).
- **`kablo-proto`: the API for it.** `v1::Message` gains `FeaturesWith(Offers)`
  (a `features` with a body; `Features` stays the one without, and is also what a
  body that cannot be read reads as), `Ask`, `Decline`, `AskReply(Standing)` and
  `Ticket`; `v1::stream::Message` gains `OpenTicket` and the constructor `open_mail`;
  `v1::stream::FailCode::DECLINED` is 9; `v1::Features` gains the field `mailbox`
  (build it with `Features::with_mailbox`). `v1::kind` gains `ASK`, `DECLINE`,
  `ASK_REPLY` and `TICKET`. `Offers` and `Standing` are `#[non_exhaustive]` and
  made with `Offers::with_tickets` and `Standing::idle` (then
  `Standing::with_attached` and `Standing::with_tickets`); both have `to_block`
  and `from_block`.
  The bridge keeps a mailbox (`mail-<pid>` in the socket directory, made if the
  directory is not there), answers `ask` on it, says `mailbox` in
  `features_reply`, and gives a client that has said it takes tickets a `ticket`
  for each stream a program opens there; the client's `open` that answers it
  joins the two streams, and the bridge passes `data`, `credit`, `eof` and
  `close` between them under the windows the two ends gave (an end that breaks
  one loses the stream: both are sent `close`). The client going away ends the
  bridge and with it every connection to the mailbox, with no `close` on the
  streams that were open.
- **Changed, `kablo-proto`: breaking once, for code that matches `Message`.**
  `v1::Message` and `v1::stream::Message` have the variants above now, and they
  and `v1::stream::Incoming` are `#[non_exhaustive]`, so a `match` on one of
  them with no catch-all arm no longer compiles: end it with an arm for the
  messages it does not handle. That is the last time it breaks: a variant added
  to them later breaks no app, and a message of a kind a reader does not know is
  skipped as before. A `features` that has a body reads as `FeaturesWith`, so a
  server that answers only `Message::Features` does not answer it.
- **Changed, `kablo-proto`: `Features`, `Status`, `NewSession`, `TerminalState`,
  `View` and `v1::stream::Command` are `#[non_exhaustive]`.** Code outside the
  crate could write them as struct expressions in 0.1.0 (`Features { streams:
  true, ..Features::default() }`) and can no longer. Make one with its
  constructor and set the fields, which stay public: `Features::with_streams()`,
  `Features::streams_off(why)` or `Features::default()`; `Status::new(id)`;
  `NewSession::default()`; `TerminalState::default()`; `View::new(size)`;
  `Command::new(argv)`. Reading is as before, except that a pattern naming the
  fields of one ends in `..`. This is so that a field added to them later, as
  `Features::mailbox` is in this release, breaks no app that builds them. The
  wire format is not touched.
- **The terminal emulator is a fork too, as the parser is: `vendor/alacritty_terminal`.**
  Upstream 0.26.0 with one addition, `Term::hidden_primary_grid()`, which lets the screen
  behind a full screen program be read, and one fix upstream made after the release: a full
  kitty keyboard mode stack drops its own bottom entry instead of the title stack's, which
  panicked when no title was pushed (`vendor/alacritty_terminal/FORK.md`). Same name and
  version as upstream, so a dependent resolves to it through `[patch.crates-io]`; bateri takes
  it from this repository by a pinned commit, next to `vendor/vte`. Nothing of the relay's
  behavior changes.

## [0.1.0] - 2026-10-15

The first release. kablo holds the terminal of a shell so the programs in it
outlive the connection that started them, and draws nothing of its own: a
terminal app puts the windows on top.

### Added

- **Sessions that outlive the connection.** `kablo new` starts your shell (or
  the program you name) in a session that goes on without you; `kablo connect`
  picks it up from any terminal. Close the laptop, lose the network, restart
  the terminal app, and the programs keep running. While you are attached, the
  bytes a program writes reach you unchanged.
- **One ssh connection carries every session.** `ssh host kablo attach` speaks
  kablo's protocol on its standard input and output, so a terminal app can
  list, start and attach any number of sessions over one login, and sshd's
  limit on sessions per connection never comes into it. The protocol is in
  `docs/PROTOCOL.md`.
- **A broken connection continues from the byte it stopped at.** A client that
  comes back asks for the bytes after the last one it received and gets
  exactly those. If a session's relay dies or is replaced while a client is
  attached, `attach` connects again and the stream goes on without a gap or a
  repeat.
- **A picture of the screen when the journal has wrapped.** A client that was
  away longer than the journal reaches (8 MiB by default, `--journal-size`)
  gets a picture of the session's screen first (cells, colours, attributes,
  links, both screens, the scrollback, the cursor and the modes), then the
  program's output as it comes.
- **Programs get their answers while nobody is attached.** Device attributes,
  the cursor position and mode and size reports are answered by the session
  itself, so a program that asks its terminal something does not stall until a
  client returns.
- **A client can show what runs in the terminal.** Every attached client is
  told which program is in front and its directory, whether the terminal is
  asking for a password, and where an interactive `ssh` or `mosh` in front
  connects to (the target and nothing else of its command line). It is told
  when that changes, and the session looks only after output or typing, never
  on a timer while nothing happens. The protocol's `status` carries the same,
  and so does `kablo list --json` (`secret`, `remote`, `remote_port`).
- **A program is not answered twice when you come back.** A question that was
  answered already (where the cursor is, what the terminal is) used to be
  answered again by your terminal when the output was shown again, and the
  second answer was typed into the program. `kablo connect` is now shown a
  picture of the screen in place of such output, and an app with a terminal of
  its own is told how far the questions were answered.
- **Ports through kablo's own connection.** `kablo forward 8080:localhost:3000
  -- ssh devbox kablo attach` does what `ssh -L` does, over the one connection
  of `kablo attach`, so it works where sshd has forwarding turned off. Only
  the loopback listens unless you pass `--bind`, and a large transfer never
  holds up typing and replies. An administrator who does not want connections
  carried creates `/etc/kablo/no-forwarding`; kablo then refuses them, on
  running bridges too.
- **Programs run on the server over the same connection.** `kablo exec
  -- ssh devbox kablo attach -- tar -cf - project` does what `ssh devbox tar
  -cf - project` does, without asking ssh for another channel: the program has
  no terminal, its input comes from here, its output and errors come back
  apart, and `kablo exec` ends with its exit status (255 when kablo itself
  could not run it). The program ends with the connection, or when `kablo
  exec` is interrupted. Apps that speak the protocol get the same through an
  `open` that names a program, and learn whether a server can from `features`.
  An administrator's `/etc/kablo/no-forwarding` does not touch programs.
- **Transfers as fast as the link, and typing that does not wait behind
  them.** A forwarded connection or a program's input and output may have up
  to as much on its way as an ssh channel (2 MiB), so a server far away is not
  slower through kablo; and no more than the link needs, which kablo measures
  as the transfer goes, so a slow link is not filled with a queue that what
  you type then waits behind: over a link of 1 MB/s, typing during a transfer
  echoes in about a third of a second where a fixed 2 MiB made it two.
- **Upgrades under running sessions.** `kablo upgrade ID /path/to/new/kablo`
  (or `--all`) replaces a session's relay and then its warden, the process
  that keeps the shell, in place: the shell keeps running and an attached
  client is reconnected without noticing. Fixes to the warden reach sessions
  that are already running, not only new ones.
- **Binaries for Linux (x86_64, aarch64) and macOS (Apple silicon, Intel).**
  The Linux ones are static, so they run on any distribution; the macOS ones
  are signed with a Developer ID and notarized by Apple, so a Mac opens them
  without a prompt, and over ssh they need no desktop session. Every release
  lists the binaries' checksums in `SHA256SUMS` and carries the license
  notice for the third-party code inside them.

### Known limits

- A macOS binary a browser saved asks Apple about itself the first time it
  runs, so that first run needs the network (a bare executable cannot carry
  its notarization ticket). One fetched with `curl` or copied over ssh is not
  asked about.
- The screen picture is of a text screen: it does not carry images, and the
  rest of what a returning client does not get back is in the README, under
  [Limits](https://github.com/bateri/kablo#limits).
- Windows and the BSDs are not supported.
