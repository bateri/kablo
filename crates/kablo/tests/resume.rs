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

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::*;
use kablo_proto::program_status::base64_encode;
use kablo_proto::sha256;
use kablo_proto::v1::{Capture, Message, NewSession, Status};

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
        let mut request = NewSession::default();
        request.argv = vec![b"/bin/sh".to_vec()];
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
        let from = self.conn.data.len();
        // No `!` before another character: an interactive bash reads it as history.
        self.conn
            .type_in("sleep 100 & echo pid$((0))=$! end$((0))\n");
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
