//! `bateri events`: the lines of a stream the bateri app tells, written as they come, with a test in
//! the place of the app (a connection to `kablo attach`, as the app is a program with one) and the
//! real `kablo bateri events` as a process.

// Test support: a failure here is a failed test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use common::{Bridge, Env};

/// How long the test waits for a line it expects.
const WAIT: Duration = Duration::from_secs(30);

/// `kablo bateri events ARGS` as a process whose lines of standard output come through a channel.
struct Events {
    child: Child,
    lines: Receiver<String>,
}

fn events(env: &Env, args: &[&str]) -> Events {
    let home = env.dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut child = env
        .kablo()
        .env("HOME", &home)
        .env_remove("BATERI_TAB_URL")
        .env_remove("LC_BATERI_TAB_URL")
        .arg("bateri")
        .arg("events")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (sender, lines) = channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            }
        }
    });
    Events { child, lines }
}

impl Events {
    /// The next line of standard output, with its line break.
    fn line(&self) -> String {
        match self.lines.recv_timeout(WAIT) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => panic!("no line came in {WAIT:?}"),
            Err(RecvTimeoutError::Disconnected) => panic!("the output ended"),
        }
    }

    /// Whether a line has come that was not asked for yet.
    fn quiet(&self) -> bool {
        self.lines.recv_timeout(Duration::from_millis(300)).is_err()
    }

    /// What it ended with, and what it said on standard error.
    fn end(mut self) -> (i32, String) {
        let status = self.child.wait().unwrap().code().unwrap_or(-1);
        let mut said = String::new();
        if let Some(mut stderr) = self.child.stderr.take() {
            std::io::Read::read_to_string(&mut stderr, &mut said).unwrap();
        }
        (status, said)
    }
}

/// An app that takes mail, and the conversation `events` opens with it: the message it was told
/// and the flow to answer on.
fn app_and_conversation(env: &Env, args: &[&str]) -> (Bridge, Events, u32, String) {
    let mut app = Bridge::start(env);
    app.take_tickets();
    let events = events(env, args);
    let a = app.take_ticket(0, 65536);
    app.until("the whole message", |b| b.flows[&a].eof);
    let told = String::from_utf8_lossy(&app.flows[&a].data).into_owned();
    (app, events, a, told)
}

#[test]
fn each_line_is_written_when_the_app_says_it_and_the_end_of_the_stream_is_the_end_of_the_command() {
    let env = Env::new();
    let (mut app, events, a, told) = app_and_conversation(&env, &[]);
    assert_eq!(told, "bateri 2\nevents\n");

    // The head and the first line, then half of a line: the first is out before the rest is said.
    app.stream_send(a, b"bateri 2\nok text\nscene 2 terminals\npane p4 ", 11);
    assert_eq!(events.line(), "scene 2 terminals\n");
    assert!(events.quiet(), "half a line is not a line");
    // The conversation is still open: nothing has ended it.
    app.stream_send(a, b"state working\x1b[31m\x07 now\npane p9 bell\n", 5);
    assert_eq!(events.line(), "pane p4 state working[31m now\n");
    assert_eq!(events.line(), "pane p9 bell\n");
    app.stream_close(a);
    let (status, said) = events.end();
    assert_eq!((status, said.as_str()), (0, ""));
}

#[test]
fn json_is_asked_for_and_the_lines_come_as_they_are() {
    let env = Env::new();
    let (mut app, events, a, told) = app_and_conversation(&env, &["--json"]);
    assert_eq!(told, "bateri 2\nevents\nformat json\n");
    app.stream_send(
        a,
        b"bateri 2\nok text\n{\"type\":\"scene\",\"at\":1}\n{\"type\":\"bell\",\"at\":2,\"pane\":\"p4\"}\n",
        64,
    );
    assert_eq!(events.line(), "{\"type\":\"scene\",\"at\":1}\n");
    assert_eq!(
        events.line(),
        "{\"type\":\"bell\",\"at\":2,\"pane\":\"p4\"}\n"
    );
    app.stream_close(a);
    assert_eq!(events.end().0, 0);
}

#[test]
fn a_line_with_no_end_when_the_stream_ends_is_written_as_it_is() {
    let env = Env::new();
    let (mut app, events, a, _) = app_and_conversation(&env, &[]);
    app.stream_send(a, b"bateri 2\nok text\none\ntwo", 7);
    assert_eq!(events.line(), "one\n");
    app.stream_close(a);
    assert_eq!(events.line(), "two");
    assert_eq!(events.end().0, 0);
}

#[test]
fn an_app_that_does_not_know_the_verb_is_told_to_update() {
    let env = Env::new();
    let (mut app, events, a, _) = app_and_conversation(&env, &[]);
    app.stream_send(a, b"bateri 2\nerror usage `events` is no verb\n", 16);
    app.stream_close(a);
    assert!(events.quiet());
    let (status, said) = events.end();
    assert_eq!(status, 69);
    assert!(
        said.contains("does not know events") && said.contains("update"),
        "{said}"
    );
}

#[test]
fn an_app_that_refuses_ends_it_with_the_status_of_the_refusal() {
    let env = Env::new();
    let (mut app, events, a, _) = app_and_conversation(&env, &[]);
    app.stream_send(
        a,
        b"bateri 2\nerror refused the level of commands is off\n",
        16,
    );
    app.stream_close(a);
    let (status, said) = events.end();
    assert_eq!(status, 77);
    assert!(said.contains("the level of commands is off"), "{said}");
}

#[test]
fn with_no_app_the_status_is_69() {
    let env = Env::new();
    let events = events(&env, &[]);
    let (status, said) = events.end();
    assert_eq!(status, 69);
    assert!(said.contains("not connected"), "{said}");
}

#[test]
fn an_interrupt_ends_it_with_its_own_status_and_lets_go_of_the_conversation() {
    let env = Env::new();
    let (mut app, events, a, _) = app_and_conversation(&env, &[]);
    app.stream_send(a, b"bateri 2\nok text\nscene\n", 64);
    assert_eq!(events.line(), "scene\n");
    let pid = events.child.id();
    // SAFETY: a signal to a process of this test.
    unsafe { libc::kill(i32::try_from(pid).unwrap(), libc::SIGINT) };
    let (status, _) = events.end();
    assert_eq!(status, 128 + libc::SIGINT);
    app.until("the conversation closed", |b| b.flows[&a].eof);
}

#[test]
fn a_command_that_is_not_events_is_not_read_as_one() {
    let env = Env::new();
    let output = Command::new(env!("CARGO_BIN_EXE_kablo"))
        .env("KABLO_DIR", &env.dir)
        .env("HOME", &env.dir)
        .args(["bateri", "events", "--nope"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&output.stderr).contains("events takes no '--nope'"));
}
