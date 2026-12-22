//! Program resume (`OSC 7577`) over a real terminal: which reports are kept, how long, and
//! that the token is nowhere. Every test keeps under its own home (`Env::home`).

// Test support: a failure here is a failed test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::*;
use kablo_proto::program_status::base64_encode;
use kablo_proto::sha256;
use kablo_proto::v1::{Capture, ErrorCode, Message, NewSession, ProgramEnd, Size, Status, View};

const SH: [&str; 2] = ["--", "/bin/sh"];

fn env() -> Env {
    let mut env = Env::new();
    env.set_var("KABLO_TEST_KEPT_AFTER_MS", "100");
    env
}

/// A terminal that runs `/bin/sh`, attached, with what its program was given.
struct Pane {
    id: String,
    conn: Conn,
    token: String,
    sent: u32,
}

impl Pane {
    fn new(env: &mut Env, label: &str) -> Pane {
        let id = env.start(label, &SH);
        let mut conn = env.connect(&id);
        conn.attach(0);
        let token = token_of(env, &mut conn, label);
        Pane {
            id,
            conn,
            token,
            sent: 0,
        }
    }

    /// One that is kept, so that what is reported is kept with it.
    fn kept(env: &mut Env, label: &str) -> Pane {
        let mut pane = Pane::new(env, label);
        pane.keep();
        pane
    }

    fn keep(&mut self) {
        self.keep_as(|request| request.argv = vec![b"/bin/sh".to_vec()]);
    }

    fn keep_as(&mut self, change: impl FnOnce(&mut NewSession)) {
        let mut request = NewSession::default();
        change(&mut request);
        self.conn.send(Message::Keep(request));
        // A status is answered after the keep has been taken.
        let _ = self.conn.status();
    }

    /// Types `text` and waits for `answer`.
    fn run(&mut self, text: &str, answer: &str) {
        let from = self.conn.data.len();
        self.conn.type_in(text);
        self.conn.wait_for(answer, from);
    }

    /// Has the shell print the report `body` and returns once the server has read it.
    fn print(&mut self, body: &str) {
        self.sent += 1;
        let n = self.sent;
        let typed = format!("printf '\\033]7577;%s\\033\\\\' '{body}'; echo sent$((0+{n}));\n");
        self.run(&typed, &format!("sent{n}\r\n"));
        // A look at the screen has it read all of what was written.
        let _ = self.conn.read_text(Capture::default());
    }

    /// Prints `body` with the mac its token gives it.
    fn report(&mut self, body: &str) {
        let signed = signed(body, &self.token);
        self.print(&signed);
    }

    /// Starts a background `sleep` in the terminal and returns its pid.
    fn sleeper(&mut self) -> u32 {
        self.sleeper_by("")
    }

    /// The same, started by the command `starter`, which becomes it.
    fn sleeper_by(&mut self, starter: &str) -> u32 {
        let from = self.conn.data.len();
        // No `!` before another character: an interactive bash reads it as history.
        self.conn.type_in(&format!(
            "{starter} sleep 100 & echo pid$((0))=$! end$((0))\n"
        ));
        self.conn.wait_for(" end0", from);
        let said = String::from_utf8_lossy(&self.conn.data[from..]).into_owned();
        let pid = said
            .split("pid0=")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|pid| pid.parse().ok())
            .expect("a pid");
        // The shell's child is not `sleep` until it has become it.
        wait("the sleep to start", || {
            let said = std::process::Command::new("ps")
                .args(["-o", "command=", "-p", &format!("{pid}")])
                .output()
                .unwrap();
            said.stdout.starts_with(b"sleep")
        });
        pid
    }

    fn status(&mut self) -> Status {
        self.conn.status()
    }

    fn resume(&mut self) -> Option<String> {
        self.status()
            .resume
            .map(|name| String::from_utf8_lossy(&name).into_owned())
    }
}

/// The token the shell of `conn` was given, read through a file that is taken away again.
fn token_of(env: &Env, conn: &mut Conn, label: &str) -> String {
    let file = env.home.join(format!("token-{label}"));
    let from = conn.data.len();
    conn.type_in(&format!(
        "printf %s \"$OSC7577_TOKEN\" > '{}'; echo told$((0))\n",
        file.display()
    ));
    conn.wait_for("told0", from);
    let token = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    token
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn signed(body: &str, token: &str) -> String {
    let mac = sha256::hex(&sha256::sum(format!("{body}:{token}").as_bytes()));
    format!("{body}:mac={mac}")
}

/// A report that `pid` comes back as `sleep 100`, made at `time`.
fn set(pid: u32, time: u64) -> String {
    format!(
        "pid={pid}:time={time}:argv={},{}",
        base64_encode(b"sleep"),
        base64_encode(b"100")
    )
}

fn record_file(env: &Env, id: &str) -> PathBuf {
    env.home
        .join(".local/share/bateri/kept")
        .join(id)
        .join("resume")
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kill(pid: u32) {
    // SAFETY: a signal to a process this test started.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
}

/// A connection to the relay that serves `id` now, once there is one.
fn connect(env: &Env, id: &str) -> Conn {
    let mut conn = None;
    wait("a relay that answers", || {
        conn = Conn::try_open(env.socket(id), id, Duration::from_secs(1)).ok();
        conn.is_some()
    });
    conn.unwrap()
}

fn files_under(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => files_under(&entry.path(), found),
            Ok(kind) if kind.is_file() => found.push(entry.path()),
            _ => {}
        }
    }
}

#[test]
fn a_report_of_a_program_in_the_terminal_is_kept_with_a_kept_terminal() {
    let mut env = env();
    let mut pane = Pane::new(&mut env, "kept");
    let sleeper = pane.sleeper();
    pane.report(&set(sleeper, now()));
    // Nothing comes back of a terminal that is not kept, so nothing is said of it.
    assert_eq!(pane.resume(), None);
    assert!(!record_file(&env, &pane.id).exists());

    // What was reported before the `keep` is kept with it.
    pane.keep();
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
    let file = record_file(&env, &pane.id);
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let kept = std::fs::read(&file).unwrap();
    assert!(kept.starts_with(b"KBKP\x01"));
    assert!(kept.windows(5).any(|w| w == b"sleep"));

    let listed = env.kablo().args(["list", "--json"]).output().unwrap();
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(listed.contains("\"resume\":\"sleep\""), "{listed}");
    assert!(!listed.contains("\"100\""), "{listed}");

    pane.report(&format!("pid={sleeper}:time={}:clear=1", now()));
    assert_eq!(pane.resume(), None);
    assert!(!file.exists());

    // A terminal ended by the person takes the record with everything else.
    pane.report(&set(sleeper, now()));
    assert!(file.exists());
    pane.conn.send(Message::Terminate { force: true });
    wait("the record to go", || !file.parent().unwrap().exists());
}

#[test]
fn a_report_made_while_nobody_is_attached_is_kept() {
    let mut env = env();
    let mut pane = Pane::kept(&mut env, "alone");
    let sleeper = pane.sleeper();
    let body = signed(&set(sleeper, now()), &pane.token);
    pane.conn.type_in(&format!(
        "(sleep 1; printf '\\033]7577;%s\\033\\\\' '{body}') &\n"
    ));
    pane.conn.send(Message::Detach);
    let file = record_file(&env, &pane.id);
    wait("the record", || file.exists());
}

#[test]
fn what_is_not_from_the_terminals_program_leaves_no_record() {
    let mut env = env();
    let mut other = Pane::kept(&mut env, "other");
    let mut pane = Pane::kept(&mut env, "pane");
    assert_ne!(pane.token, other.token);
    assert_eq!(pane.token.len(), 43);
    let sleeper = pane.sleeper();
    let file = record_file(&env, &pane.id);

    // Text that is printed (a `cat`, a log, a remote host) with a made-up mac.
    pane.print(&format!("{}:mac={}", set(sleeper, now()), "0".repeat(64)));
    // Another pane's token, an old time, and no token at all.
    let body = set(sleeper, now());
    pane.print(&signed(&body, &other.token));
    pane.report(&set(sleeper, now() - 100));
    pane.print(&set(sleeper, now()));
    assert_eq!(pane.resume(), None);

    // A process of another terminal, or of none, reporting itself.
    pane.report(&set(std::process::id(), now()));
    assert_eq!(pane.resume(), None);
    // The pane's program in the other pane: its terminal is not that one.
    other.report(&set(sleeper, now()));
    assert_eq!(other.resume(), None);
    assert!(!file.exists() && !record_file(&env, &other.id).exists());

    pane.report(&set(sleeper, now()));
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
}

#[test]
fn a_rejected_report_takes_the_record_of_its_owner_and_an_ignored_one_does_not() {
    let mut env = env();
    let mut pane = Pane::kept(&mut env, "reject");
    let sleeper = pane.sleeper();
    let shell = pane.status().pid;
    let at = now();
    pane.report(&set(sleeper, at));
    assert_eq!(pane.resume().as_deref(), Some("sleep"));

    // Ignored: a wrong mac, a report earlier than the accepted one, another owner's clear.
    pane.print(&format!("{}:mac={}", set(sleeper, at), "1".repeat(64)));
    pane.report(&format!("pid={sleeper}:time={}:clear=1", at - 10));
    pane.report(&format!("pid={shell}:time={at}:clear=1"));
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
    // A report the server does not take is ignored when it is earlier than the accepted one:
    // one printed again from saved output takes nothing.
    pane.report(&format!(
        "pid={sleeper}:time={}:argv={}",
        at - 10,
        base64_encode(b"./x")
    ));
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
    // Rejected for another owner: nothing of this one goes.
    pane.report(&format!(
        "pid={shell}:time={at}:argv={}",
        base64_encode(b"./x")
    ));
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
    // Rejected for this one: the command it had is not the one any more.
    pane.report(&format!(
        "pid={sleeper}:time={at}:argv={}",
        base64_encode(b"./x")
    ));
    assert_eq!(pane.resume(), None);
    assert!(!record_file(&env, &pane.id).exists());
}

#[test]
fn what_an_owner_said_before_it_went_is_taken_when_it_is_read_after() {
    let mut env = env();
    let mut pane = Pane::kept(&mut env, "last");
    let sleeper = pane.sleeper();
    pane.report(&set(sleeper, now()));
    let file = record_file(&env, &pane.id);
    let later = signed(
        &format!(
            "pid={sleeper}:time={}:argv={},{}",
            now(),
            base64_encode(b"sleep"),
            base64_encode(b"222")
        ),
        &pane.token,
    );
    // Printed once the owner is gone, as a report that is read late is.
    pane.run(
        &format!(
            "kill {sleeper}; wait {sleeper}; printf '\\033]7577;%s\\033\\\\' '{later}'; echo late$((0))\n"
        ),
        "late0\r\n",
    );
    let _ = pane.conn.read_text(Capture::default());
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
    let kept = std::fs::read(&file).unwrap();
    assert!(
        kept.windows(3).any(|w| w == b"222"),
        "the earlier command stayed"
    );
    // Its owner is gone all the same.
    wait("the record to go", || !file.exists());
}

#[test]
fn the_record_outlives_a_reset_and_goes_a_moment_after_its_owner() {
    let mut env = env();
    let mut pane = Pane::kept(&mut env, "gone");
    let sleeper = pane.sleeper();
    pane.report(&set(sleeper, now()));
    let file = record_file(&env, &pane.id);
    // A reset, the alternate screen, an erase and a prompt mark are not protected by the
    // token, so they change nothing.
    pane.run(
        "printf '\\033c\\033[?1049h\\033[?1049l\\033[2J\\033[3J\\033]133;A\\007'; echo reset$((0))\n",
        "reset0\r\n",
    );
    assert_eq!(pane.resume().as_deref(), Some("sleep"));

    let killed = Instant::now();
    pane.run(
        &format!("kill {sleeper}; echo killed$((0))\n"),
        "killed0\r\n",
    );
    wait("the record to go", || !file.exists());
    // Not before the two seconds a shutdown is given.
    assert!(
        killed.elapsed() >= Duration::from_millis(1900),
        "{:?}",
        killed.elapsed()
    );
    assert_eq!(pane.resume(), None);
}

#[test]
fn the_record_stays_when_kablo_is_killed_before_its_owner_is_forgotten() {
    let mut env = env();
    let mut pane = Pane::kept(&mut env, "killed");
    let sleeper = pane.sleeper();
    pane.report(&set(sleeper, now()));
    let file = record_file(&env, &pane.id);
    let warden = env.find("warden", &pane.id).expect("a warden");
    let relay = env.find("relay", &pane.id).expect("a relay");
    kill(sleeper);
    kill(warden);
    kill(relay);
    std::thread::sleep(Duration::from_millis(2600));
    assert!(file.exists());
}

/// Reports `pid` with a time that is about to leave the window, and waits until it has: a
/// relay that starts after a crash reads the journal again, and must not find the record
/// there when it is the one on disk that is looked at.
fn report_and_let_it_grow_old(pane: &mut Pane, pid: u32) {
    pane.report(&set(pid, now() - 57));
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
    std::thread::sleep(Duration::from_secs(4));
}

/// Kills the relay of `pane` and connects to the one that takes its place.
fn restart_the_relay(env: &Env, pane: &mut Pane) {
    kill(env.find("relay", &pane.id).expect("a relay"));
    pane.conn.until_closed();
    pane.conn = connect(env, &pane.id);
}

#[test]
fn a_relay_that_starts_anew_looks_for_the_owner_again() {
    let mut env = env();
    let mut pane = Pane::kept(&mut env, "anew");
    let sleeper = pane.sleeper();
    let file = record_file(&env, &pane.id);

    // The owner lives: the record is taken back, and it goes when the owner does.
    report_and_let_it_grow_old(&mut pane, sleeper);
    restart_the_relay(&env, &mut pane);
    pane.conn.attach(0);
    // Longer than the two seconds a record whose owner is gone has.
    std::thread::sleep(Duration::from_millis(2600));
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
    pane.run(
        &format!("kill {sleeper}; echo killed$((0))\n"),
        "killed0\r\n",
    );
    wait("the record to go once the owner does", || !file.exists());

    // A pid that another process has now: the start time tells them apart.
    let sleeper = pane.sleeper();
    report_and_let_it_grow_old(&mut pane, sleeper);
    let mut kept = std::fs::read(&file).unwrap();
    // The start time is entry 2 of the record, eight bytes long.
    let at = kept
        .windows(6)
        .position(|w| w == [0, 2, 0, 0, 0, 8])
        .expect("a start time")
        + 6;
    let started = u64::from_be_bytes(kept[at..at + 8].try_into().unwrap());
    kept[at..at + 8].copy_from_slice(&(started - 100).to_be_bytes());
    std::fs::write(&file, kept).unwrap();
    restart_the_relay(&env, &mut pane);
    wait("the record to go for another start", || !file.exists());
}

#[test]
fn the_token_is_in_no_file_and_an_inherited_one_is_not_passed_on() {
    let mut env = env();
    let inherited = "an-inherited-token-of-the-outer-terminal";
    env.set_var("OSC7577_TOKEN", inherited);
    let mut pane = Pane::kept(&mut env, "secret");
    assert_eq!(pane.token.len(), 43);
    assert_ne!(pane.token, inherited);
    let sleeper = pane.sleeper();
    pane.report(&set(sleeper, now()));
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
    let status = format!("{:?}", pane.status());
    assert!(!status.contains(&pane.token), "{status}");
    for args in [&["list", "--json"][..], &["list"]] {
        let said = env.kablo().args(args).output().unwrap();
        let said = String::from_utf8_lossy(&said.stdout).into_owned();
        assert!(!said.contains(&pane.token), "{said}");
    }
    // The screen is written a moment after output.
    std::thread::sleep(Duration::from_millis(500));
    let mut files = Vec::new();
    files_under(&env.dir, &mut files);
    assert!(files.iter().any(|f| f.ends_with("resume")), "{files:?}");
    for file in files {
        if file.file_name().is_some_and(|name| name == "kablo") {
            continue;
        }
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(
            !bytes
                .windows(pane.token.len())
                .any(|w| w == pane.token.as_bytes()),
            "{}",
            file.display()
        );
    }
}

/// Only root can start a program as another user: this is a test where the gate runs as root, as
/// the Linux one does in its container.
#[cfg(target_os = "linux")]
#[test]
fn a_program_that_root_runs_as_another_user_leaves_no_command_for_root() {
    // SAFETY: no arguments, cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        return;
    }
    let mut env = env();
    let mut pane = Pane::kept(&mut env, "rights");
    let nobody = pane.sleeper_by("setpriv --reuid 65534 --regid 65534 --clear-groups");
    pane.report(&set(nobody, now()));
    assert_eq!(pane.resume(), None);
    assert!(!record_file(&env, &pane.id).exists());
    // One of root's own in the same terminal does.
    let own = pane.sleeper();
    pane.report(&set(own, now()));
    assert_eq!(pane.resume().as_deref(), Some("sleep"));
    kill(nobody);
    kill(own);
}

#[test]
fn a_relay_and_a_warden_that_are_replaced_keep_the_token() {
    let mut env = env();
    let mut pane = Pane::kept(&mut env, "upgraded");
    let sleeper = pane.sleeper();
    pane.report(&set(sleeper, now()));
    let newer = env.newer_kablo("resume");
    let said = env
        .kablo()
        .arg("upgrade")
        .arg(&pane.id)
        .arg(&newer)
        .output()
        .unwrap();
    assert!(
        said.status.success(),
        "{}",
        String::from_utf8_lossy(&said.stderr)
    );
    env.warden_running(&pane.id, &newer);
    pane.conn.until_closed();
    pane.conn = connect(&env, &pane.id);
    pane.conn.attach(0);
    assert_eq!(pane.resume().as_deref(), Some("sleep"));

    let other = pane.sleeper();
    pane.report(&format!(
        "pid={other}:time={}:argv={}",
        now(),
        base64_encode(b"vim")
    ));
    assert!(
        std::fs::read(record_file(&env, &pane.id))
            .unwrap()
            .windows(3)
            .any(|w| w == b"vim")
    );

    // A terminal opened again after this one gets a token of its own.
    let next = Pane::new(&mut env, "next");
    assert_ne!(next.token, pane.token);
}

#[test]
fn what_a_program_says_as_the_machine_goes_down_is_kept() {
    let mut env = env();
    let mut pane = Pane::kept(&mut env, "down");
    let sleeper = pane.sleeper();
    let relay = env.find("relay", &pane.id).expect("a relay");
    let signal = |signal| {
        // SAFETY: a signal to a process this test started.
        assert_eq!(unsafe { libc::kill(relay.cast_signed(), signal) }, 0);
    };
    let written = env.home.join("written");
    let signed = signed(&set(sleeper, now()), &pane.token);
    pane.conn.type_in(&format!(
        "sleep 0.5; printf '\\033]7577;%s\\033\\\\' '{signed}'; : > '{}'\n",
        written.display()
    ));
    // What the shell was typed is on its way; the relay reads nothing of what it answers until
    // the signal is there too.
    std::thread::sleep(Duration::from_millis(200));
    signal(libc::SIGSTOP);
    wait("the report to be written", || written.exists());
    assert!(!record_file(&env, &pane.id).exists());
    // The keeper goes too, as in a shutdown: a relay it started again would read the report
    // from the journal.
    kill(env.find("warden", &pane.id).expect("a warden"));
    signal(libc::SIGTERM);
    signal(libc::SIGCONT);
    wait("the record", || record_file(&env, &pane.id).exists());
}

// Starting a terminal again.

/// The `attach` of a client that wants a sleeping terminal started.
fn reviving() -> Message {
    let mut view = View::new(Size {
        cols: 80,
        rows: 24,
        xpixel: 0,
        ypixel: 0,
    });
    view.revive = true;
    Message::Attach {
        offset: 0,
        view: Some(view),
    }
}

/// Ends every process of terminal `id` at once, as a machine that goes down does, and takes
/// the sockets with it.
fn switch_off(env: &Env, id: &str) {
    let all = env.processes();
    let mut ours: Vec<u32> = ["warden", "relay"]
        .iter()
        .filter_map(|role| env.find(role, id))
        .collect();
    loop {
        let below: Vec<u32> = all
            .iter()
            .filter(|(pid, parent, _)| ours.contains(parent) && !ours.contains(pid))
            .map(|&(pid, _, _)| pid)
            .collect();
        if below.is_empty() {
            break;
        }
        ours.extend(below);
    }
    for &pid in &ours {
        kill(pid);
    }
    wait("the processes to end", || {
        ours.iter()
            .all(|&pid| unsafe { libc::kill(pid.cast_signed(), 0) } != 0)
    });
    // The sockets, their locks and marks; this test's home is under the same directory and
    // stays.
    for entry in std::fs::read_dir(&env.dir).unwrap() {
        let path = entry.unwrap().path();
        if path != env.home {
            std::fs::remove_file(path).unwrap();
        }
    }
}

/// Starts the sleeping terminal `id` and waits until it is attached to.
fn wake(bridge: &mut Bridge, id: &str) {
    bridge.send(Some(id), reviving());
    bridge.until("attached", |b| {
        b.sessions
            .get(id)
            .is_some_and(|seen| !seen.attached.is_empty())
    });
}

fn count(data: &[u8], what: &[u8]) -> usize {
    data.windows(what.len()).filter(|w| *w == what).count()
}

/// Reads from `id` for a moment, answering what a shell asks of its terminal when it starts
/// (fish waits to hear). `answered` is how much was answered before.
fn attend(bridge: &mut Bridge, id: &str, answered: &mut [usize; 2]) {
    let asked: [(&[u8], &[u8]); 2] = [(b"\x1b[0c", b"\x1b[?62;22c"), (b"\x1b[6n", b"\x1b[1;1R")];
    bridge.pump(Duration::from_millis(20));
    let data = bridge.seen(id).data.clone();
    for ((question, reply), answered) in asked.iter().zip(answered) {
        while count(&data, question) > *answered {
            *answered += 1;
            bridge.send(Some(id), Message::Input(reply.to_vec()));
        }
    }
}

/// Waits for `answer` in what `id` wrote after `from`.
fn hear(bridge: &mut Bridge, id: &str, from: usize, answer: &str) {
    let mut answered = [0; 2];
    // What was asked before `from` was answered then.
    let before = bridge.seen(id).data[..from].to_vec();
    answered[0] = count(&before, b"\x1b[0c");
    answered[1] = count(&before, b"\x1b[6n");
    let start = Instant::now();
    loop {
        attend(bridge, id, &mut answered);
        let data = &bridge.seen(id).data;
        if count(&data[from..], answer.as_bytes()) > 0 {
            return;
        }
        assert!(
            start.elapsed() < PATIENCE,
            "no {answer:?} in {:?}",
            String::from_utf8_lossy(data)
        );
    }
}

/// Types `text` at `id` and waits for `answer`.
fn say(bridge: &mut Bridge, id: &str, text: &str, answer: &str) {
    let from = bridge.seen(id).data.len();
    bridge.send(Some(id), Message::Input(text.as_bytes().to_vec()));
    hear(bridge, id, from, answer);
}

/// The shell answers: what is typed is not in the answer.
fn say_after(bridge: &mut Bridge, id: &str) {
    say(bridge, id, "printf 'af%s\\n' ter\n", "after");
}

/// A directory of this test's, by the name the system says it has.
fn place(env: &Env, name: &str) -> PathBuf {
    let path = env.home.join(name);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::canonicalize(path).unwrap()
}

/// A script of this test's, where `switch_off` leaves it.
fn tool(env: &Env, name: &str, body: &str) -> PathBuf {
    let path = env.home.join(name);
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// The program that is brought back: it says what it was started with, where, and whether its
/// record is still there, then does `then`.
fn program(env: &Env, id: &str, then: &str) -> PathBuf {
    tool(
        env,
        "comes-back",
        &format!(
            "#!/bin/sh\n\
             printf '%s\\0' \"$0\" \"$@\" > \"$HOME/ran.args\"\n\
             pwd -P > \"$HOME/ran.dir\"\n\
             if [ -e '{}' ]; then echo present; else echo gone; fi > \"$HOME/ran.record\"\n\
             echo run >> \"$HOME/ran.count\"\n\
             {then}\n",
            record_file(env, id).display()
        ),
    )
}

/// What `program` is reported with: words a shell that read them would act on.
fn words(program: &Path) -> [Vec<u8>; 5] {
    [
        program.as_os_str().as_bytes().to_vec(),
        b"$(touch \"$HOME/ran.shell\")".to_vec(),
        b"a; b".to_vec(),
        Vec::new(),
        b"--c d".to_vec(),
    ]
}

/// A report of `pid` that comes back as `argv` in `cwd`.
fn comes_back_as(pid: u32, argv: &[Vec<u8>], cwd: &Path) -> String {
    let argv: Vec<String> = argv.iter().map(|word| base64_encode(word)).collect();
    format!(
        "pid={pid}:time={}:argv={}:cwd={}",
        now(),
        argv.join(","),
        base64_encode(cwd.as_os_str().as_bytes())
    )
}

/// A terminal kept as `keep` says, whose program reported `program` in `work`.
fn reported(
    env: &mut Env,
    label: &str,
    then: &str,
    keep: impl FnOnce(&mut NewSession),
) -> (String, Vec<Vec<u8>>, PathBuf) {
    let work = place(env, "work");
    let mut pane = Pane::new(env, label);
    pane.keep_as(keep);
    let script = program(env, &pane.id, then);
    let argv = words(&script);
    let sleeper = pane.sleeper();
    pane.report(&comes_back_as(sleeper, &argv, &work));
    let file = record_file(env, &pane.id);
    wait("the record", || file.exists());
    (pane.id.clone(), argv.to_vec(), work)
}

fn shell_of(shell: &Path) -> impl FnOnce(&mut NewSession) {
    let shell = shell.as_os_str().as_bytes().to_vec();
    move |request| request.env.push((b"SHELL".to_vec(), shell))
}

fn ran(env: &Env, what: &str) -> Vec<u8> {
    std::fs::read(env.home.join(format!("ran.{what}"))).unwrap_or_default()
}

fn joined(argv: &[Vec<u8>], by: u8) -> Vec<u8> {
    argv.iter()
        .flat_map(|word| word.iter().copied().chain([by]))
        .collect()
}

fn brought_back_by(shell: &str) {
    let mut env = env();
    // Startup files that move elsewhere: the program still starts where it was. (A zsh with no
    // startup file asks to make one.)
    std::fs::create_dir_all(env.home.join(".config/fish")).unwrap();
    for file in [
        ".zshrc",
        ".bash_profile",
        ".profile",
        ".config/fish/config.fish",
    ] {
        std::fs::write(env.home.join(file), "cd /\n").unwrap();
    }
    let shell = match shell {
        // A shell kablo does not know.
        "other" => tool(
            &env,
            "other-shell",
            "#!/bin/sh\necho OTHER \"$@\"\nexec /bin/sh\n",
        ),
        path => PathBuf::from(path),
    };
    let (id, argv, work) = reported(&mut env, "back", "", shell_of(&shell));
    switch_off(&env, &id);

    let mut bridge = Bridge::start(&env);
    wake(&mut bridge, &id);
    wait_while(&mut bridge, &id, "the program", || {
        !ran(&env, "count").is_empty()
    });
    assert_eq!(ran(&env, "args"), joined(&argv, 0), "{}", shell.display());
    assert_eq!(
        ran(&env, "dir"),
        [work.as_os_str().as_bytes(), b"\n"].concat()
    );
    assert_eq!(ran(&env, "record"), b"gone\n");
    assert!(
        !env.home.join("ran.shell").exists(),
        "a word was read as shell text"
    );
    // Then the login shell.
    say_after(&mut bridge, &id);
    if shell.ends_with("other-shell") {
        // It may have said so before the client came: the screen has it either way.
        let (_, _, text) = bridge.read_text(&id, Capture::default());
        assert!(text.contains("OTHER -l"), "{text:?}");
    }
    assert_eq!(bridge.status(&id).resume, None);
}

#[test]
fn a_program_comes_back_under_sh_with_its_words_as_they_were() {
    brought_back_by("/bin/sh");
}

#[test]
fn a_program_comes_back_under_bash() {
    brought_back_by("/bin/bash");
}

#[test]
fn a_program_comes_back_under_zsh() {
    if Path::new("/bin/zsh").exists() {
        brought_back_by("/bin/zsh");
    }
}

#[test]
fn a_program_comes_back_under_fish() {
    let fish = [
        "/opt/homebrew/bin/fish",
        "/usr/local/bin/fish",
        "/usr/bin/fish",
    ];
    if let Some(fish) = fish.into_iter().find(|path| Path::new(path).exists()) {
        brought_back_by(fish);
    }
}

#[test]
fn a_program_comes_back_under_a_shell_that_is_not_known() {
    brought_back_by("other");
}

#[test]
fn a_program_is_brought_back_once() {
    let mut env = env();
    let (id, _, _) = reported(
        &mut env,
        "once",
        "exec sleep 100",
        shell_of(Path::new("/bin/sh")),
    );
    switch_off(&env, &id);
    let mut bridge = Bridge::start(&env);
    wake(&mut bridge, &id);
    wait_while(&mut bridge, &id, "the program", || {
        !ran(&env, "count").is_empty()
    });
    // It dies before it has said anything of coming back again.
    drop(bridge);
    switch_off(&env, &id);
    let mut bridge = Bridge::start(&env);
    wake(&mut bridge, &id);
    say_after(&mut bridge, &id);
    assert_eq!(ran(&env, "count"), b"run\n");
}

#[test]
fn a_shell_that_takes_the_command_is_given_it_as_a_file() {
    let mut env = env();
    env.set_var("KABLO_RUN_FILE", "/nowhere/of/another/terminal");
    let shell = shell_of(Path::new("/bin/sh"));
    let (id, argv, work) = reported(&mut env, "taken", "", |request| {
        shell(request);
        request.takes_resume = true;
    });
    switch_off(&env, &id);
    let mut bridge = Bridge::start(&env);
    wake(&mut bridge, &id);
    say(
        &mut bridge,
        &id,
        "cp \"$KABLO_RUN_FILE\" \"$HOME/run\"; echo \"$KABLO_RUN_FILE\" > \"$HOME/at\"; \
         pwd -P > \"$HOME/ran.dir\"; printf 'af%s\\n' ter\n",
        "after",
    );
    assert_eq!(
        std::fs::read(env.home.join("run")).unwrap(),
        joined(&argv, b'\n')
    );
    let at = env.dir.join(format!("{id}.run"));
    assert_eq!(
        std::fs::read_to_string(env.home.join("at")).unwrap(),
        format!("{}\n", at.display())
    );
    assert_eq!(
        std::fs::metadata(&at).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        ran(&env, "dir"),
        [work.as_os_str().as_bytes(), b"\n"].concat()
    );
    assert!(ran(&env, "count").is_empty(), "kablo started it too");
    assert!(!record_file(&env, &id).exists());

    // Nobody read the file: it goes with the terminal.
    bridge.send(Some(&id), Message::Terminate { force: true });
    wait_while(&mut bridge, &id, "the file to go", || !at.exists());
}

#[test]
fn a_terminal_started_again_has_a_token_of_its_own() {
    let mut env = env();
    let work = place(&env, "work");
    let mut pane = Pane::new(&mut env, "token");
    pane.keep_as(shell_of(Path::new("/bin/sh")));
    let before = pane.token.clone();
    let id = pane.id.clone();
    let file = record_file(&env, &id);
    wait("the request", || file.with_file_name("request").exists());
    drop(pane);
    switch_off(&env, &id);

    let mut bridge = Bridge::start(&env);
    wake(&mut bridge, &id);
    say(
        &mut bridge,
        &id,
        "printf %s \"$OSC7577_TOKEN\" > \"$HOME/new\"; sleep 100 & echo $! > \"$HOME/pid\"; \
         printf 'af%s\\n' ter\n",
        "after",
    );
    let after = std::fs::read_to_string(env.home.join("new")).unwrap();
    assert_ne!(before, after);
    let pid: u32 = std::fs::read_to_string(env.home.join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let body = comes_back_as(pid, &[b"sleep".to_vec(), b"100".to_vec()], &work);
    for (token, kept) in [(&before, false), (&after, true)] {
        let signed = signed(&body, token);
        say(
            &mut bridge,
            &id,
            &format!("printf '\\033]7577;%s\\033\\\\' '{signed}'; printf 'do%s\\n' ne-{kept}\n"),
            &format!("done-{kept}"),
        );
        // A look at the screen has it read all of what was written.
        let _ = bridge.read_text(&id, Capture::default());
        assert_eq!(bridge.status(&id).resume.is_some(), kept);
    }
}

#[test]
fn a_program_whose_directory_is_gone_does_not_come_back() {
    let mut env = env();
    let (id, _, work) = reported(&mut env, "gone", "", shell_of(Path::new("/bin/sh")));
    switch_off(&env, &id);
    std::fs::remove_dir(&work).unwrap();
    let mut bridge = Bridge::start(&env);
    wake(&mut bridge, &id);
    say_after(&mut bridge, &id);
    assert!(ran(&env, "count").is_empty());
}

#[test]
fn a_pane_that_ends_with_its_program_comes_back_with_it() {
    let mut env = env();
    let shell = shell_of(Path::new("/bin/sh"));
    let (id, argv, work) = reported(&mut env, "closes", "exit 7", |request| {
        shell(request);
        request.argv = vec![b"/bin/sh".to_vec()];
        request.program = Some(ProgramEnd::Closes);
        request.only_resume = true;
    });
    switch_off(&env, &id);
    let mut bridge = Bridge::start(&env);
    let listed = bridge.list();
    assert_eq!(
        listed[0].resume.as_deref(),
        Some(&b"sleep"[..]),
        "{listed:?}"
    );
    wake(&mut bridge, &id);
    wait_while(&mut bridge, &id, "the end", || {
        !ran(&env, "count").is_empty()
    });
    bridge.until("the end of the terminal", |b| {
        b.sessions.get(&id).is_some_and(|s| s.ended.is_some())
    });
    assert_eq!(ran(&env, "args"), joined(&argv, 0));
    assert_eq!(
        ran(&env, "dir"),
        [work.as_os_str().as_bytes(), b"\n"].concat()
    );
}

#[test]
fn a_pane_that_ends_with_its_program_is_not_started_without_a_record() {
    let mut env = env();
    let mut pane = Pane::new(&mut env, "none");
    pane.keep_as(|request| {
        request.argv = vec![b"/bin/sh".to_vec()];
        request.program = Some(ProgramEnd::Closes);
        request.only_resume = true;
    });
    let id = pane.id.clone();
    let request = record_file(&env, &id).with_file_name("request");
    wait("the request", || request.exists());
    drop(pane);
    switch_off(&env, &id);
    let mut bridge = Bridge::start(&env);
    assert_eq!(bridge.list(), Vec::new());
    bridge.send(Some(&id), Message::Status);
    assert_eq!(bridge.next_error().1, ErrorCode::UNKNOWN_SESSION);
    bridge.send(Some(&id), reviving());
    let (session, code, _) = bridge.next_error();
    assert_eq!(
        (session.as_deref(), code),
        (Some(id.as_str()), ErrorCode::UNKNOWN_SESSION)
    );
    assert!(request.exists(), "the record of the terminal was removed");
}

/// Reads from `id`, answering what its shell asks, until `done`.
fn wait_while(bridge: &mut Bridge, id: &str, what: &str, done: impl Fn() -> bool) {
    let mut answered = [0; 2];
    let start = Instant::now();
    while !done() {
        attend(bridge, id, &mut answered);
        if start.elapsed() >= PATIENCE {
            let data = String::from_utf8_lossy(&bridge.seen(id).data).into_owned();
            panic!("timed out waiting for {what}: {:?} {data:?}", bridge.errors);
        }
    }
}
