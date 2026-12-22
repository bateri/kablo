//! Whole sessions, with real shells, over the real socket.

mod common;

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Conn, Env, PATIENCE};
use kablo_proto::WIRE;
use kablo_proto::v1::{ErrorCode, Exit, Message, OFFSET_END, Size, State};

const SH: [&str; 2] = ["--", "/bin/sh"];

#[test]
fn a_returning_client_gets_exactly_the_bytes_it_missed() {
    let mut env = Env::new();
    let id = env.start("resume", &SH);

    // A witness sees everything from the first byte.
    let mut witness = env.connect(&id);
    assert_eq!(witness.attach(0), (0, false));
    let mut a = env.connect(&id);
    a.attach(0);
    a.type_in("echo $((6*7))\n");
    a.wait_for("42\r\n", 0);
    witness.wait_for("42\r\n", 0);

    // The client goes away; the session does not notice.
    let seen = a.next;
    let before = a.data.clone();
    drop(a);

    // Output while nobody who matters is attached.
    witness.type_in("echo later-$((1+2))\n");
    witness.wait_for("later-3\r\n", 0);
    let mut control = env.connect(&id);
    loop {
        let status = control.status();
        witness.pump(Duration::from_millis(20));
        if status.offset == witness.next {
            break;
        }
    }

    let mut back = env.connect(&id);
    assert_eq!(back.attach(seen), (seen, false), "nothing was cut");
    let target = witness.next;
    back.until("everything it missed", |c| c.next == target);
    assert!(back.next > seen, "there was something to catch up on");
    let mut whole = before;
    whole.extend_from_slice(&back.data);
    assert_eq!(whole, witness.data, "not one byte more or less");
}

#[test]
fn attaching_at_the_end_replays_nothing_and_a_detached_client_gets_nothing() {
    let mut env = Env::new();
    let id = env.start("end", &SH);
    let mut a = env.connect(&id);
    a.attach(0);
    a.type_in("echo first\n");
    a.wait_for("first\r\n", 0);

    let mut b = env.connect(&id);
    let status = b.status();
    assert_eq!(status.clients, 1);
    let (start, truncated) = b.attach(OFFSET_END);
    assert!(!truncated);
    assert!(start >= a.next.min(status.offset));
    b.type_in("echo second\n");
    b.wait_for("second\r\n", 0);
    assert!(!String::from_utf8_lossy(&b.data).contains("first\r\n"));

    b.send(Message::Detach);
    b.pump(Duration::from_millis(100));
    assert_eq!(b.status().clients, 1, "only a is attached now");
    b.type_in("echo third\n");
    b.until("an error", |c| !c.errors.is_empty());
    assert_eq!(b.errors[0].0, ErrorCode::NOT_ATTACHED);
}

#[test]
fn terminate_ends_the_shell_and_everything_is_cleaned_up() {
    let mut env = Env::new();
    let id = env.start("term", &SH);
    let mut a = env.connect(&id);
    a.attach(0);
    let status = a.status();
    assert!(status.pid > 1);
    // `/bin/sh` is bash on one system and dash on another.
    assert!(
        matches!(status.program.as_deref(), Some(b"sh" | b"bash" | b"dash")),
        "{:?}",
        status.program
    );
    a.send(Message::Terminate { force: false });
    a.until("the end", |c| c.ended.is_some());
    env.wait_gone(&id);
    // The shell itself is gone, not just its keepers.
    let start = Instant::now();
    // SAFETY: signal 0 only asks whether the pid exists.
    while unsafe { libc::kill(status.pid as libc::pid_t, 0) } == 0 {
        assert!(start.elapsed() < PATIENCE, "the shell is still alive");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_dead_relay_is_replaced_and_no_byte_is_lost() {
    let mut env = Env::new();
    let id = env.start("relay", &SH);
    let mut witness = env.connect(&id);
    witness.attach(0);
    let before = witness.status();
    let relay = env.find("relay", &id).expect("a relay");

    // A steady stream of numbered lines, so that a missing or doubled byte
    // shows as a missing or doubled number.
    witness.type_in("i=0; while [ $i -lt 150 ]; do echo line$i; i=$((i+1)); sleep 0.02; done &\n");
    witness.wait_for("line20\r\n", 0);

    // SAFETY: a signal to the relay of this test's own session.
    unsafe { libc::kill(relay as libc::pid_t, libc::SIGKILL) };
    witness.until_closed();

    let mut back = env.connect(&id);
    let (start, truncated) = back.attach(witness.next);
    assert_eq!((start, truncated), (witness.next, false));
    back.wait_for("line149\r\n", 0);

    let after = back.status();
    assert_eq!(after.pid, before.pid, "the shell was never touched");
    let new_relay = env.find("relay", &id).expect("a new relay");
    assert_ne!(new_relay, relay);

    let mut whole = witness.data.clone();
    whole.extend_from_slice(&back.data);
    let text = String::from_utf8_lossy(&whole);
    // A number sits at the end of a line, after the prompt on the first one.
    let numbers: Vec<u32> = text
        .split("\r\n")
        .filter_map(|l| l.rsplit_once("line"))
        .filter_map(|(_, n)| n.parse().ok())
        .collect();
    assert_eq!(numbers, (0..150).collect::<Vec<u32>>());
}

#[test]
fn a_client_that_stops_reading_is_dropped_and_the_program_never_stalls() {
    let mut env = Env::new();
    let id = env.start("slow", &["--journal-size", "1M", "--", "/bin/sh"]);
    let mut stuck = env.connect(&id);
    stuck.attach(0);
    // `stuck` is never read from again: its socket fills and stays full.
    let mut control = env.connect(&id);

    // Somebody types the command and goes; the program writes 8 MB, which
    // is eight times what the journal holds.
    let mut typist = env.connect(&id);
    typist.attach(OFFSET_END);
    typist.type_in("head -c 8000000 /dev/zero | tr '\\0' x; echo done-$((1+1))\n");
    typist.pump(Duration::from_millis(50));
    drop(typist);

    // The terminal keeps being read: the journal reaches the end of the
    // program's output although nobody takes the bytes. A busy machine is slow about it; a
    // stall is a program that gets no further.
    let mut moved = (0, Instant::now());
    loop {
        let status = control.status();
        if status.offset >= 8_000_000 {
            assert_eq!(status.retained_from, status.offset - (1 << 20));
            break;
        }
        if status.offset > moved.0 {
            moved = (status.offset, Instant::now());
        }
        assert!(
            moved.1.elapsed() < PATIENCE,
            "the program stalled at {}",
            status.offset
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    // The program ran to its end and the shell is at its prompt again.
    let status = loop {
        let before = control.status().offset;
        std::thread::sleep(Duration::from_millis(300));
        let status = control.status();
        if status.offset == before {
            break status;
        }
    };
    let mut tail = env.connect(&id);
    let (from, truncated) = tail.attach(status.offset - 100);
    assert!(!truncated);
    tail.until("the tail", |c| c.next == status.offset);
    assert!(
        String::from_utf8_lossy(&tail.data).contains("done-2\r\n"),
        "{:?}",
        String::from_utf8_lossy(&tail.data)
    );
    assert_eq!(from, status.offset - 100);

    // The one that did not read was let go, with what it had been sent.
    assert_eq!(
        status.clients, 0,
        "nobody is attached, the stuck one was let go"
    );
    stuck.until_closed();
    let last = stuck.next;
    assert!(last < status.retained_from);

    // It comes back with its offset and is told what it lost.
    let mut back = env.connect(&id);
    let (resume, truncated) = back.attach(last);
    assert!(truncated);
    assert!(resume >= status.retained_from);
}

#[test]
fn a_shell_that_exits_is_reported_to_the_client_that_comes_for_it() {
    let mut env = Env::new();
    let id = env.start("exit", &["--", "/bin/sh", "-c", "echo bye; exit 3"]);
    // Nobody is attached when it ends; the session waits.
    std::thread::sleep(Duration::from_millis(500));
    assert!(env.socket(&id).exists());
    assert!(env.find("warden", &id).is_some());

    let mut a = env.connect(&id);
    let status = a.status();
    assert_eq!(status.exit, Some(Exit::Code(3)));
    a.attach(0);
    a.until("the end", |c| c.ended.is_some());
    assert_eq!(a.ended, Some(Exit::Code(3)));
    assert!(String::from_utf8_lossy(&a.data).contains("bye\r\n"));
    env.wait_gone(&id);
}

#[test]
fn a_shell_that_exits_while_attached_is_reported_at_once() {
    let mut env = Env::new();
    let id = env.start(
        "exit2",
        &["--", "/bin/sh", "-c", "sleep 1; echo bye; exit 5"],
    );
    let mut a = env.connect(&id);
    a.attach(0);
    a.until("the end", |c| c.ended.is_some());
    assert_eq!(a.ended, Some(Exit::Code(5)));
    assert!(String::from_utf8_lossy(&a.data).ends_with("bye\r\n"));
    env.wait_gone(&id);
}

/// How long an ended session is kept for a client that asked, in a test.
const KEPT: Duration = Duration::from_millis(3000);

/// Starts a session whose program writes, waits a moment and ends with 5, in a
/// directory where the wait after the end is [`KEPT`].
fn ending_in_a_second(env: &mut Env, label: &str) -> String {
    env.set_var(kablo::ENV_TEST_END_KEEP, &KEPT.as_millis().to_string());
    env.start(
        label,
        &[
            "--",
            "/bin/sh",
            "-c",
            "echo before; sleep 1; echo bye; exit 5",
        ],
    )
}

#[test]
fn a_client_that_asks_leaves_the_ended_session_to_be_read_for_a_while_and_then_it_goes() {
    let mut env = Env::new();
    let id = ending_in_a_second(&mut env, "kept");
    let mut a = env.connect(&id);
    a.attach_keeping(0);
    a.until("the end", |c| c.ended.is_some());
    let told = Instant::now();
    assert_eq!(a.ended, Some(Exit::Code(5)));
    // It reads it and goes: nobody is here, and the session is not removed, as
    // it is for a client that did not ask.
    drop(a);
    std::thread::sleep(Duration::from_millis(500));
    assert!(env.socket(&id).exists());
    assert!(env.find("warden", &id).is_some());

    // Whoever comes finds it ended, with its last output, and cannot type to
    // it; being told, as a client that did not ask is, does not take it away.
    let mut b = env.connect(&id);
    let status = b.status();
    assert_eq!(
        (status.state, status.exit),
        (State::ENDED, Some(Exit::Code(5)))
    );
    b.attach(0);
    b.until("the end", |c| c.ended.is_some());
    assert!(String::from_utf8_lossy(&b.data).ends_with("bye\r\n"));
    assert!(b.write(vec![kablo_proto::v1::Stroke::text("x")]).is_err());
    drop(b);
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        told.elapsed() < KEPT,
        "the test was too slow to say anything"
    );
    assert!(env.socket(&id).exists(), "kept until its time is up");

    // Its time is up with no client here to be told anything: it goes.
    env.wait_gone(&id);
    assert!(
        told.elapsed() >= KEPT - Duration::from_millis(300),
        "gone after {:?}",
        told.elapsed()
    );
}

#[test]
fn a_client_that_did_not_ask_does_not_shorten_what_one_that_did_is_owed() {
    let mut env = Env::new();
    let id = ending_in_a_second(&mut env, "both");
    let mut keeper = env.connect(&id);
    keeper.attach_keeping(0);
    let mut plain = env.connect(&id);
    plain.attach(0);
    // Both are attached when the program ends.
    keeper.until("the end", |c| c.ended.is_some());
    plain.until("the end", |c| c.ended.is_some());
    let told = Instant::now();
    std::thread::sleep(Duration::from_millis(700));
    assert!(
        told.elapsed() < KEPT,
        "the test was too slow to say anything"
    );
    assert!(
        env.socket(&id).exists(),
        "the plain one was told, and it is kept"
    );
    // Each can still be asked, and the one that asked is not forgotten when the
    // other leaves.
    drop(plain);
    assert_eq!(keeper.status().exit, Some(Exit::Code(5)));
    env.wait_gone(&id);
    assert!(told.elapsed() >= KEPT - Duration::from_millis(300));
}

#[test]
fn a_client_that_asks_after_the_end_is_kept_for_and_asking_again_does_not_start_the_wait_again() {
    let mut env = Env::new();
    let id = ending_in_a_second(&mut env, "late");
    // The end comes with nobody attached: the session waits as it always did
    // (for the day, which is not what this tests).
    std::thread::sleep(Duration::from_millis(1700));
    let mut a = env.connect(&id);
    assert_eq!(a.status().exit, Some(Exit::Code(5)));
    a.attach_keeping(0);
    a.until("the end", |c| c.ended.is_some());
    let first = Instant::now();
    std::thread::sleep(Duration::from_millis(2000));
    // Told again, it does not start the wait again.
    a.ended = None;
    a.attach_keeping(0);
    a.until("the end again", |c| c.ended.is_some());
    drop(a);
    env.wait_gone(&id);
    assert!(
        first.elapsed() < KEPT + Duration::from_millis(1200),
        "gone after {:?}",
        first.elapsed()
    );
    assert!(first.elapsed() >= KEPT - Duration::from_millis(300));
}

#[test]
fn a_signal_death_is_a_signal_not_a_code() {
    let mut env = Env::new();
    let id = env.start("sig", &["--", "/bin/sh", "-c", "sleep 1; kill -9 $$"]);
    let mut a = env.connect(&id);
    a.attach(0);
    a.until("the end", |c| c.ended.is_some());
    assert_eq!(a.ended, Some(Exit::Signal(libc::SIGKILL)));
}

#[test]
fn a_directory_that_is_not_private_is_refused() {
    let mut env = Env::new();
    std::fs::set_permissions(
        &env.dir,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let why = env.try_start("open", &SH).unwrap_err();
    assert!(why.contains("0700"), "{why}");
    assert!(env.find("warden", &env.name("open")).is_none());
    // And it was not repaired.
    let mode = std::os::unix::fs::MetadataExt::mode(&std::fs::metadata(&env.dir).unwrap());
    assert_eq!(mode & 0o777, 0o755);
}

#[test]
fn a_session_name_is_taken_once() {
    let mut env = Env::new();
    let id = env.start("twice", &SH);
    let why = env.try_start("twice", &SH).unwrap_err();
    assert!(why.contains("exists already"), "{why}");
    // The first one is untouched.
    let mut a = env.connect(&id);
    assert!(a.status().pid > 1);
}

#[test]
fn a_program_that_is_not_there_is_an_error() {
    let mut env = Env::new();
    let why = env
        .try_start("nope", &["--", "/nonexistent/program"])
        .unwrap_err();
    assert!(why.contains("cannot start the program"), "{why}");
    assert!(env.find("warden", &env.name("nope")).is_none());
    assert!(!env.socket(&env.name("nope")).exists());
}

#[test]
fn status_and_the_listing_name_the_version_of_the_warden_as_well_as_the_relay() {
    let mut env = Env::new();
    let id = env.start("versions", &["--", "/bin/sleep", "600"]);
    let status = env.connect(&id).status();
    assert_eq!(status.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(status.warden_version, env!("CARGO_PKG_VERSION"));

    let json = env.kablo().args(["list", "--json"]).output().unwrap();
    let json = String::from_utf8_lossy(&json.stdout).into_owned();
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        json.contains(&format!(
            "\"version\":\"{version}\",\"warden_version\":\"{version}\""
        )),
        "{json}"
    );
}

#[test]
fn status_names_the_foreground_program_its_directory_and_the_size() {
    let mut env = Env::new();
    let cwd = std::fs::canonicalize(&env.dir).unwrap();
    let id = env.start(
        "status",
        &[
            "--cols",
            "100",
            "--rows",
            "30",
            "--cwd",
            cwd.to_str().unwrap(),
            "--",
            "/bin/sleep",
            "600",
        ],
    );
    let mut a = env.connect(&id);
    let status = a.status();
    assert_eq!(status.program.as_deref(), Some(&b"sleep"[..]));
    assert_eq!(
        status.cwd.as_deref(),
        Some(cwd.to_str().unwrap().as_bytes())
    );
    assert_eq!((status.size.cols, status.size.rows), (100, 30));
    assert_eq!(status.version, env!("CARGO_PKG_VERSION"));

    a.attach(0);
    a.send(Message::Resize(Size {
        cols: 90,
        rows: 20,
        xpixel: 0,
        ypixel: 0,
    }));
    let start = Instant::now();
    while (a.status().size.cols, a.status().size.rows) != (90, 20) {
        assert!(start.elapsed() < PATIENCE);
    }
}

#[test]
fn the_socket_speaks_the_protocol_and_answers_what_it_cannot_do() {
    let mut env = Env::new();
    let id = env.start("proto", &SH);
    let mut a = env.connect(&id);
    a.send(Message::Ping(b"hello".to_vec()));
    a.until("a pong", |c| {
        c.replies
            .iter()
            .any(|p| matches!(&p.message, Message::Pong(b) if b == b"hello"))
    });
    a.send(Message::List);
    a.until("a list", |c| {
        c.replies
            .iter()
            .any(|p| matches!(&p.message, Message::ListReply(all) if all.len() == 1))
    });
    a.send(Message::attach(1 << 40));
    a.until("an error", |c| !c.errors.is_empty());
    assert_eq!(a.errors[0].0, ErrorCode::BAD_REQUEST);
    a.send(Message::Upgrade {
        path: b"/bin/true".to_vec(),
    });
    a.until("a refusal", |c| c.errors.len() > 1);
    assert_eq!(a.errors[1].0, ErrorCode::UPGRADE_FAILED);

    // A banner before the signature is skipped.
    use std::io::{Read, Write};
    let mut raw = std::os::unix::net::UnixStream::connect(env.socket(&id)).unwrap();
    raw.write_all(b"Welcome to somewhere\r\n").unwrap();
    kablo_proto::WIRE.write_hello(&mut raw).unwrap();
    let reply = kablo_proto::WIRE.read_reply(&mut raw).unwrap();
    assert_eq!(reply.selected, 1);
    // Another protocol's hello is refused without a version.
    let mut other = std::os::unix::net::UnixStream::connect(env.socket(&id)).unwrap();
    other.write_all(b"KABLO\0\x07\x09").unwrap();
    let mut said = Vec::new();
    other.read_to_end(&mut said).unwrap();
    assert_eq!(said, b"KABLO\0\0\x01\x01");
}

#[test]
fn many_clients_see_the_same_stream_and_any_of_them_may_type() {
    let mut env = Env::new();
    let id = env.start("many", &SH);
    let mut clients: Vec<Conn> = (0..3).map(|_| env.connect(&id)).collect();
    for client in &mut clients {
        client.attach(0);
    }
    clients[0].type_in("echo one\n");
    clients[1].type_in("echo two\n");
    for client in &mut clients {
        client.wait_for("one\r\n", 0);
        client.wait_for("two\r\n", 0);
    }
    let target = clients[0].next;
    for client in &mut clients {
        client.until("the same end", |c| c.next >= target);
    }
    let first = clients[0].data[..usize::try_from(target).unwrap()].to_vec();
    for client in &clients {
        assert_eq!(client.data[..first.len()], first[..]);
    }
}

/// Stops process `pid` (`SIGSTOP`) and waits until it has stopped.
fn pause(pid: u32) {
    // SAFETY: a signal to a relay of this test's own session.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGSTOP) };
    let start = Instant::now();
    loop {
        let state = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .map(|output| output.stdout)
            .unwrap_or_default();
        if state.trim_ascii_start().starts_with(b"T") {
            return;
        }
        assert!(start.elapsed() < PATIENCE, "{pid} never stopped");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Lets a process stopped by [`pause`] go on.
fn resume(pid: u32) {
    // SAFETY: as in `pause`.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGCONT) };
}

/// Starts a program that waits for a word, says it and ends at once: `cat` of a fifo, which is
/// the one returned. Not a shell: one opens its terminal once more for itself, and macOS keeps
/// what such a session said last whoever holds what.
fn start_one_that_waits_for_its_last_word(env: &mut Env, label: &str) -> (String, PathBuf) {
    let fifo = env.dir.join(format!("{label}.fifo"));
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.is_ok_and(|status| status.success()), "a fifo");
    let id = env.start(label, &["--", "/bin/cat", &fifo.display().to_string()]);
    (id, fifo)
}

/// The program is given its word while `relay`, the session's, does not read: the word is there
/// when it does.
fn says_its_last_word_to_nobody(env: &Env, id: &str, relay: u32, fifo: &Path) {
    let mut client = env.connect(id);
    client.attach(0);
    pause(relay);
    assert!(std::fs::write(fifo, "last word\n").is_ok(), "the word");
    // Longer than macOS keeps what a program that has ended left in a terminal nobody holds
    // (0.6 s).
    std::thread::sleep(Duration::from_millis(1500));
    resume(relay);
    client.until("the end", |c| c.ended.is_some());
    assert_eq!(client.ended, Some(Exit::Code(0)));
    assert_eq!(String::from_utf8_lossy(&client.data), "last word\r\n");
}

#[test]
fn what_a_program_says_last_is_not_lost_when_it_is_read_late() {
    let mut env = Env::new();
    let (id, fifo) = start_one_that_waits_for_its_last_word(&mut env, "last-word");
    let relay = env.find("relay", &id).expect("a relay");
    says_its_last_word_to_nobody(&env, &id, relay, &fifo);
}

#[test]
fn what_a_program_says_last_is_not_lost_under_a_warden_that_was_renewed() {
    let mut env = Env::new();
    let (id, fifo) = start_one_that_waits_for_its_last_word(&mut env, "last-word-renewed");
    let newer = env.newer_kablo("last-word");
    let said = env.kablo().arg("upgrade").arg(&id).arg(&newer).output();
    assert!(said.unwrap().status.success());
    env.warden_running(&id, &newer);
    let relay = env.find("relay", &id).expect("a relay");
    says_its_last_word_to_nobody(&env, &id, relay, &fifo);
}

#[test]
fn a_status_does_not_count_a_client_that_left_before_it_was_asked() {
    let mut env = Env::new();
    let id = env.start("asked", &SH);
    // The one that asks connects first, so the relay looks at its connection
    // before the others'.
    let mut asker = env.connect(&id);
    let mut closer = env.connect(&id);
    let mut detacher = env.connect(&id);
    let mut typist = env.connect(&id);
    for client in [&mut closer, &mut detacher, &mut typist] {
        client.attach(OFFSET_END);
    }
    assert_eq!(asker.status().clients, 3);

    // While the relay is not looking, three clients go, each its own way, and
    // then the question is asked, with an attach behind it: the relay finds it
    // all at once.
    let relay = env.find("relay", &id).unwrap();
    pause(relay);
    drop(closer);
    detacher.send(Message::Detach);
    typist.type_in("echo bye\n");
    drop(typist);
    asker.send(Message::Status);
    asker.send(Message::attach(OFFSET_END));
    resume(relay);

    asker.until("a status", |c| {
        c.replies
            .iter()
            .any(|p| matches!(p.message, Message::StatusReply(_)))
    });
    let Message::StatusReply(status) = asker.replies.remove(0).message else {
        panic!("a status reply");
    };
    assert_eq!(
        status.clients, 0,
        "the three left before the question, and the asker attached after it"
    );
    asker.until("attached", |c| c.attached.is_some());
    assert_eq!(asker.status().clients, 1, "the asker alone");
}

#[test]
fn a_session_whose_relay_keeps_dying_still_has_its_terminal_read() {
    let mut env = Env::new();
    // The program waits for the relays to be killed, then writes far more
    // than a terminal buffers: it can only finish if somebody reads.
    let id = env.start(
        "strikes",
        &[
            "--",
            "/bin/sh",
            "-c",
            "sleep 2; head -c 2000000 /dev/zero | tr '\\0' x",
        ],
    );
    let mut a = env.connect(&id);
    let pid = a.status().pid;
    drop(a);

    let mut killed = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let relay = loop {
            match env.find("relay", &id) {
                Some(relay) if !killed.contains(&relay) => break relay,
                _ => {
                    assert!(start.elapsed() < PATIENCE, "no new relay after {killed:?}");
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        };
        // SAFETY: a signal to the relay of this test's own session.
        unsafe { libc::kill(relay as libc::pid_t, libc::SIGKILL) };
        killed.push(relay);
    }
    // Five young deaths in a row: the warden stops starting relays.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(env.find("relay", &id), None);
    assert!(env.find("warden", &id).is_some(), "the warden stays");

    // The shell finishes: the warden reads its terminal in the relay's place.
    let start = Instant::now();
    // SAFETY: signal 0 only asks whether the pid exists.
    while unsafe { libc::kill(pid as libc::pid_t, 0) } == 0 {
        assert!(
            start.elapsed() < PATIENCE,
            "the program is stuck on a full terminal"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_shell_starts_with_the_default_signals_whoever_started_the_keeper() {
    // `nohup kablo new`, or a script that runs it in the background, hands the
    // keeper signals that are ignored; a shell that kept them would shrug off
    // the hang-up `terminate` sends.
    let mut env = Env::new();
    let id = env.name("ignored");
    env.track(&id);
    let mut command = env.kablo();
    command.args([
        "new",
        "--id",
        &id,
        "--",
        "/bin/sh",
        "-c",
        "kill -HUP $$; echo survived; sleep 3",
    ]);
    // SAFETY: the closure only calls `signal`, which is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM] {
                libc::signal(signal, libc::SIG_IGN);
            }
            Ok(())
        });
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");

    let mut a = env.connect(&id);
    a.attach(0);
    a.until("the end", |c| c.ended.is_some());
    assert_eq!(a.ended, Some(Exit::Signal(libc::SIGHUP)));
    assert!(!String::from_utf8_lossy(&a.data).contains("survived"));
}

#[test]
fn a_relay_whose_keeper_is_gone_and_whose_program_has_ended_goes_too() {
    let mut env = Env::new();
    let id = env.start("orphan", &["--", "/bin/sh", "-c", "sleep 1"]);
    let warden = env.find("warden", &id).expect("a keeper");
    // SAFETY: a signal to the keeper of this test's own session.
    unsafe { libc::kill(warden as libc::pid_t, libc::SIGKILL) };

    // Nothing can tell the relay to quit, or keep the session for a client
    // that comes later: when the program is over it has nothing left to do.
    let start = Instant::now();
    while env.find("relay", &id).is_some() {
        assert!(
            start.elapsed() < PATIENCE,
            "the relay of a session nobody keeps is still there"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Seconds of processor time the process has used, as `ps` tells it (`M:SS.cc`
/// on macOS, `HH:MM:SS` on Linux).
fn cpu_seconds(pid: u32) -> Option<f64> {
    let output = std::process::Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .split(':')
        .try_fold(0.0, |total, part| {
            Some(total * 60.0 + part.parse::<f64>().ok()?)
        })
}

#[test]
fn a_relay_out_of_descriptors_neither_spins_nor_turns_away_those_who_wait() {
    let mut env = Env::new();
    let id = env.name("fds");
    env.track(&id);
    let mut command = env.kablo();
    command.args(["new", "--id", &id, "--", "/bin/sh"]);
    // SAFETY: the closure only calls `setrlimit`, which is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            let limit = libc::rlimit {
                rlim_cur: 24,
                rlim_max: 24,
            };
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
            Ok(())
        });
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");

    // More connections than the relay has descriptors for, each saying hello.
    // The ones it has no descriptor for wait in the listening socket's queue,
    // which stays readable while they do: a relay that waits on it spins.
    let mut hello = Vec::new();
    WIRE.write_hello(&mut hello).unwrap();
    let crowd: Vec<UnixStream> = (0..40)
        .filter_map(|_| UnixStream::connect(env.socket(&id)).ok())
        .collect();
    assert!(crowd.len() >= 30, "{} connections", crowd.len());
    for sock in &crowd {
        assert!((&*sock).write_all(&hello).is_ok(), "{TURNED_AWAY}");
        sock.set_nonblocking(true).unwrap();
    }
    std::thread::sleep(Duration::from_millis(500));
    let relay = env.find("relay", &id).expect("a relay");
    let before = cpu_seconds(relay).expect("the processor time of the relay");
    std::thread::sleep(Duration::from_secs(2));
    let spent = cpu_seconds(relay).expect("the processor time of the relay") - before;
    assert!(spent < 1.0, "the relay used {spent} s of processor in two");

    // Seats free one at a time, and every connection that waited is served in
    // its turn: none is turned away, the way an `accept` that finds no
    // descriptor would turn it away on macOS.
    let mut waiting = crowd;
    let mut seated = std::collections::VecDeque::new();
    let start = Instant::now();
    while !waiting.is_empty() {
        let mut still = Vec::new();
        for sock in waiting {
            match answered(&sock) {
                Some(true) => seated.push_back(sock),
                Some(false) => still.push(sock),
                None => panic!("{TURNED_AWAY}"),
            }
        }
        waiting = still;
        assert!(
            start.elapsed() < PATIENCE,
            "{} never got a seat",
            waiting.len()
        );
        drop(seated.pop_front());
        std::thread::sleep(Duration::from_millis(10));
    }

    // And whoever comes later is served too.
    drop(seated);
    let mut a = env.connect(&id);
    assert_eq!(a.status().id.as_str(), id);
}

const TURNED_AWAY: &str = "a connection that waited for a seat was turned away";

/// Whether the session has answered the hello on `sock`: `Some(false)` while
/// it has not yet, `None` when it closed the connection instead.
fn answered(sock: &UnixStream) -> Option<bool> {
    let mut buf = [0u8; 64];
    match (&*sock).read(&mut buf) {
        Ok(0) => None,
        Ok(_) => Some(true),
        Err(e) if common::nothing_yet(&e) => Some(false),
        Err(_) => None,
    }
}

/// Types more than a session holds for its program at a connection, and
/// returns once the session has refused some of it.
fn type_past_what_the_session_holds(typist: &mut Conn) {
    let chunk = "x".repeat(256 * 1024);
    for _ in 0..12 {
        typist.type_in(&chunk);
    }
    typist.until("the input to be refused", |c| {
        c.errors
            .iter()
            .any(|(code, _)| *code == ErrorCode::INPUT_FULL)
    });
}

#[test]
fn a_program_that_ignores_its_input_does_not_keep_anyone_from_asking_or_ending_it() {
    let mut env = Env::new();
    // `sleep` never reads the terminal. The terminal is raw so that its own
    // line discipline does not throw the excess away: it stops taking bytes
    // instead, as it does for a program that reads in its own time.
    let id = env.start(
        "deaf",
        &[
            "--",
            "/bin/sh",
            "-c",
            "stty raw -echo; echo ready; exec sleep 300",
        ],
    );
    let mut typist = env.connect(&id);
    typist.attach(0);
    typist.wait_for("ready", 0);
    type_past_what_the_session_holds(&mut typist);

    // The one who typed is told and still served.
    assert_eq!(typist.status().state, State::RUNNING);
    typist.send(Message::Resize(Size {
        cols: 90,
        rows: 30,
        xpixel: 0,
        ypixel: 0,
    }));
    let start = Instant::now();
    while typist.status().size.cols != 90 {
        assert!(start.elapsed() < PATIENCE, "the size never followed");
    }
    // So is everyone else, and a new connection.
    let mut other = env.connect(&id);
    assert_eq!(other.status().state, State::RUNNING);
    let mut late = env.connect(&id);
    assert!(late.status().pid > 1);

    // And the session can be ended.
    other.send(Message::Terminate { force: false });
    typist.until("the end", |c| c.ended.is_some());
    env.wait_gone(&id);
}
