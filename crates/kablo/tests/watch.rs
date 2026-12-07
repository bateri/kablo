//! What a session says of its program without anyone attached: the records of its status
//! (`OSC 7501`), told to a connection that sent `watch` and answered by `status`, and the
//! quiet of a program that only writes text. Real sessions, over the relay's own socket and
//! over the bridge.

// Test support: a failure here is a failed test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::time::Duration;

use common::{Bridge, Conn, Env};
use kablo_proto::v1::{
    Activity, Capture, Exit, Message, State, StatusRecord, Stroke, TerminalState,
};

/// A shell that reads a line, then reports a record that waits for an answer, reads
/// another and only writes text, reads a third and reports that the record works, and
/// then a fourth and exits with 3.
const REPORTS: [&str; 4] = [
    "--",
    "/bin/sh",
    "-c",
    "IFS= read a; printf '\\033]7501;id=build:state=blocked:title=UnVuPw==\\007'; \
     IFS= read b; printf 'only-text'; \
     IFS= read c; printf '\\033]7501;id=build:state=working:app=claude\\007'; \
     IFS= read d; exit 3",
];

fn type_line(conn: &mut Conn, line: &str) {
    conn.write(vec![Stroke::text(line), Stroke::text("\n")])
        .unwrap();
}

fn activity(state: &TerminalState) -> &Activity {
    state.activity.as_ref().expect("a state with an activity")
}

fn records(state: &TerminalState) -> &[StatusRecord] {
    activity(state)
        .records
        .as_deref()
        .expect("records that are known")
}

fn record<'a>(state: &'a TerminalState, id: &str) -> Option<&'a StatusRecord> {
    records(state).iter().find(|r| r.id == id)
}

/// The states a bridge has been told of session `id`, the last one last.
fn told(bridge: &Bridge, id: &str) -> Vec<TerminalState> {
    bridge
        .sessions
        .get(id)
        .map(|seen| seen.states.clone())
        .unwrap_or_default()
}

/// Pumps until the screen shows `needle` (a `read` is answered after everything the
/// program wrote that the relay has read).
fn until_shown(conn: &mut Conn, needle: &str) {
    for _ in 0..200 {
        if conn.read_text(Capture::default()).2.contains(needle) {
            return;
        }
        conn.pump(Duration::from_millis(25));
    }
    panic!("the screen never showed {needle:?}");
}

#[test]
fn a_connection_that_watches_is_told_at_once_and_when_a_program_reports_and_not_when_it_only_writes()
 {
    let mut env = Env::new();
    let id = env.start("watch-reports", &REPORTS);
    let mut watcher = env.connect(&id);
    watcher.send(Message::Watch);
    watcher.until("the first state", |c| !c.states.is_empty());
    // How the terminal is: the shell in front, the records known and none, the size and the
    // time the session started; nobody is attached.
    let first = watcher.states[0].clone();
    let shell = first.program.clone().expect("the shell in front");
    assert_eq!(activity(&first).records, Some(Vec::new()));
    assert!(first.size.is_some_and(|s| s.cols > 0 && s.rows > 0));
    assert!(first.started.is_some());
    assert_eq!(first.front_is_own, Some(true));
    assert_eq!(first.front_started, first.started);
    assert!(watcher.attached.is_none() && watcher.data.is_empty());

    // The program reports: the watcher is told, with the time and the program that reported.
    type_line(&mut watcher, "a");
    watcher.until("the record", |c| {
        c.states.last().is_some_and(|s| {
            s.activity
                .as_ref()
                .is_some_and(|a| a.records.as_ref().is_some_and(|r| !r.is_empty()))
        })
    });
    let told = watcher.states.last().unwrap().clone();
    let built = record(&told, "build").unwrap().clone();
    assert_eq!(built.state, "blocked");
    assert_eq!(built.title.as_deref(), Some("Run?"));
    assert!(built.updated_at.is_some() && built.since.is_some());
    assert_eq!(built.owner, Some(shell));

    // The time is of the report, not of the question: a status asked later says the same.
    watcher.pump(Duration::from_millis(1300));
    let status = watcher.status();
    let again = status.activity.as_ref().unwrap().records.as_ref().unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(
        (again[0].updated_at, again[0].since),
        (built.updated_at, built.since)
    );
    assert_eq!(again[0], built);

    // A program that only writes text changes nothing it says of itself: no state follows,
    // though the relay looks at the terminal after the output (the settle is 200 ms).
    let states = watcher.states.len();
    type_line(&mut watcher, "b");
    until_shown(&mut watcher, "only-text");
    watcher.pump(Duration::from_millis(700));
    assert_eq!(watcher.states.len(), states, "{:?}", watcher.states.last());

    // The same state again is a new report and a new time, in the state it was.
    type_line(&mut watcher, "c");
    watcher.until("the record working", |c| {
        c.states
            .last()
            .is_some_and(|s| record(s, "build").is_some_and(|r| r.state == "working"))
    });
    let now = watcher.states.last().unwrap();
    let built_now = record(now, "build").unwrap();
    assert_eq!(built_now.app.as_deref(), Some("claude"));
    assert_eq!(built_now.effective_app.as_deref(), Some("claude"));
    assert_eq!(built_now.title, None, "a report replaces the record");
    assert!(built_now.since.unwrap() >= built.since.unwrap());
    assert!(activity(now).bells == 0 && activity(now).notices == 0);

    // The end of the program is told as to one that waits, after the last state.
    type_line(&mut watcher, "d");
    watcher.until("the end", |c| c.ended.is_some());
    assert_eq!(watcher.ended, Some(Exit::Code(3)));
    // A program that said nothing since it was last told of leaves nothing in its terminal.
    assert_eq!(
        watcher.states.last().unwrap(),
        &TerminalState::default(),
        "nothing is left in the terminal of a program that has ended"
    );
}

#[test]
fn what_a_program_says_as_it_ends_is_told_before_its_end() {
    let mut env = Env::new();
    let id = env.start(
        "watch-last-words",
        &[
            "--",
            "/bin/sh",
            "-c",
            "IFS= read a; printf '\\033]7501;id=build:state=done\\007\\033]9;bye\\007'; exit 2",
        ],
    );
    let mut watcher = env.connect(&id);
    watcher.send(Message::Watch);
    watcher.until("the first state", |c| !c.states.is_empty());
    type_line(&mut watcher, "a");
    watcher.until("the end", |c| c.ended.is_some());
    assert_eq!(watcher.ended, Some(Exit::Code(2)));
    let last = watcher.states.last().unwrap();
    assert_eq!(
        record(last, "build").map(|r| r.state.as_str()),
        Some("done"),
        "{last:?}"
    );
    assert_eq!(activity(last).notices, 1);
    assert_eq!(
        activity(last).notice.as_ref().map(|n| n.body.as_str()),
        Some("bye")
    );
    // And a status of the ended session says the same.
    let status = watcher.status();
    assert_eq!(status.activity.as_ref().unwrap().notices, 1);
}

#[test]
fn a_client_that_is_attached_is_told_of_a_report_the_screens_thread_read() {
    let mut env = Env::new();
    let id = env.start("watch-attached", &REPORTS);
    let mut client = env.connect(&id);
    client.attach(0);
    client.until("the first state", |c| !c.states.is_empty());
    assert_eq!(activity(&client.states[0]).records, Some(Vec::new()));

    // Typed by another connection, so that what the client is told is the relay's own look.
    let mut typist = env.connect(&id);
    type_line(&mut typist, "a");
    client.until("the record", |c| {
        c.states
            .last()
            .is_some_and(|s| record(s, "build").is_some())
    });
    let built = record(client.states.last().unwrap(), "build").unwrap();
    assert_eq!(built.state, "blocked");
    assert!(built.updated_at.is_some());
}

#[test]
fn a_status_says_the_records_and_the_time_of_a_report_nobody_was_there_for() {
    let mut env = Env::new();
    let id = env.start("watch-nobody", &REPORTS);
    let mut typist = env.connect(&id);
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    type_line(&mut typist, "a");
    // The report is read and the time taken while nobody is attached or watches. Asked
    // later, by another connection, the time is still that of the report.
    typist.pump(Duration::from_millis(1600));
    drop(typist);
    let mut asker = env.connect(&id);
    let status = asker.status();
    let said = status.activity.unwrap().records.unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    let at = said[0].updated_at.unwrap();
    assert!(at >= before && at <= before + 1, "{at} for {before}");
    assert_eq!(said[0].since, said[0].updated_at);
    assert_eq!(status.state, State::RUNNING);
    // Asked again later: the same.
    asker.pump(Duration::from_millis(1100));
    let again = asker.status().activity.unwrap().records.unwrap();
    assert_eq!(again, said);
}

#[test]
fn the_title_the_bell_and_the_commands_are_what_the_stream_said() {
    let mut env = Env::new();
    // A shell that reads a line and then says a title, rings, asks for a notification and
    // runs a command that is marked started and ended with a code.
    let id = env.start(
        "watch-counters",
        &[
            "--",
            "/bin/sh",
            "-c",
            "IFS= read a; printf '\\033]2;my title\\007\\007\\033]9;ready\\007\\033]133;C\\007\\033]133;D;7\\007'; \
             exec sleep 600",
        ],
    );
    let mut watcher = env.connect(&id);
    watcher.send(Message::Watch);
    watcher.until("the first state", |c| !c.states.is_empty());
    assert_eq!(activity(&watcher.states[0]).bells, 0);
    type_line(&mut watcher, "go");
    watcher.until("the counters", |c| {
        c.states
            .last()
            .is_some_and(|s| s.activity.as_ref().is_some_and(|a| a.ended == 1))
    });
    let said = activity(watcher.states.last().unwrap()).clone();
    assert_eq!(said.title.as_deref(), Some("my title"));
    assert_eq!((said.bells, said.notices, said.ended), (1, 1, 1));
    assert_eq!(said.notice.as_ref().map(|n| n.body.as_str()), Some("ready"));
    assert_eq!(said.exit, Some(7));
    assert!(!said.command_running);
    // The same through a status, and the program in front changed to `sleep` meanwhile.
    let status = watcher.status();
    assert_eq!(status.activity.unwrap(), said);
}

#[test]
fn a_watch_through_the_bridge_goes_on_when_the_relay_is_replaced_and_the_records_come_over() {
    let mut env = Env::new();
    let id = env.start("watch-swap", &REPORTS);
    let newer = env.newer_kablo("watch");
    let mut bridge = Bridge::start(&env);
    bridge.send(Some(&id), Message::Watch);
    bridge.until("the first state", |b| !told(b, &id).is_empty());
    bridge
        .write(&id, vec![Stroke::text("a"), Stroke::text("\n")])
        .unwrap();
    bridge.until("the record", |b| {
        told(b, &id)
            .last()
            .is_some_and(|s| record(s, "build").is_some())
    });
    let before = told(&bridge, &id).last().unwrap().clone();
    let built = record(&before, "build").unwrap().clone();
    assert!(built.updated_at.is_some());
    let states = told(&bridge, &id).len();

    let said = env
        .kablo()
        .arg("upgrade")
        .arg(&id)
        .arg(&newer)
        .output()
        .unwrap();
    assert!(
        said.status.success(),
        "{}",
        String::from_utf8_lossy(&said.stderr)
    );
    // The bridge asks the new relay again; its first state has the records the old one
    // kept, and not the times: it was not there when they were reported.
    bridge.until("a state from the new relay", |b| {
        told(b, &id).len() > states
    });
    let after = told(&bridge, &id).last().unwrap().clone();
    let carried = record(&after, "build").unwrap();
    assert_eq!(
        (carried.state.as_str(), carried.title.as_deref()),
        ("blocked", Some("Run?"))
    );
    assert_eq!(
        (carried.updated_at, carried.since, carried.owner.clone()),
        (None, None, None)
    );
    // And what is reported next has them.
    bridge
        .write(&id, vec![Stroke::text("b"), Stroke::text("\n")])
        .unwrap();
    bridge
        .write(&id, vec![Stroke::text("c"), Stroke::text("\n")])
        .unwrap();
    bridge.until("the next report", |b| {
        told(b, &id)
            .last()
            .is_some_and(|s| record(s, "build").is_some_and(|r| r.state == "working"))
    });
    let last = told(&bridge, &id).last().unwrap().clone();
    assert!(record(&last, "build").unwrap().updated_at.is_some());
}
