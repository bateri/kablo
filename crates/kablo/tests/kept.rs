//! What a `keep` puts on disk, and what takes it away. Every test keeps under its own home
//! (`Env::home`); the ones that need a signal send it to processes of their own session.

// Test support: a failure here is a failed test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use common::*;
use kablo::kept::{Kept, Record, Store};
use kablo_proto::SessionId;
use kablo_proto::v1::{Capture, ErrorCode, Message, NewSession, OFFSET_END, Size, State, View};

const SH: [&str; 2] = ["--", "/bin/sh"];

/// A test's environment whose kept screens are written a fraction of a second after output.
fn env() -> Env {
    let mut env = Env::new();
    env.set_var("KABLO_TEST_KEPT_AFTER_MS", "100");
    env
}

fn store(env: &Env) -> Store {
    Store::at(env.home.join(".local/share/bateri/kept"))
}

fn session(id: &str) -> SessionId {
    SessionId::new(id).unwrap()
}

fn request() -> NewSession {
    let mut request = NewSession::default();
    request.argv = vec![b"/bin/sh".to_vec()];
    request.env = vec![(b"TERM".to_vec(), b"xterm-256color".to_vec())];
    request
}

fn record(env: &Env, id: &str) -> Option<Record> {
    store(env).request(&session(id)).unwrap()
}

fn screen(env: &Env, id: &str) -> Option<Kept> {
    store(env).screen(&session(id)).unwrap()
}

fn screen_text(env: &Env, id: &str) -> String {
    let kept = screen(env, id).map(|kept| kept.lines.concat());
    String::from_utf8_lossy(&kept.unwrap_or_default()).into_owned()
}

/// Waits until `done` holds.
fn wait(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for_line(env: &Env, id: &str, line: &str) {
    wait(&format!("{line:?} in the record"), || {
        screen_text(env, id).contains(line)
    });
}

/// A terminal that runs `/bin/sh`, attached and kept.
fn kept_shell(env: &mut Env, label: &str) -> (String, Conn) {
    let id = env.start(label, &SH);
    let mut conn = env.connect(&id);
    conn.attach(0);
    conn.send(Message::Keep(request()));
    wait("the record", || record(env, &id).is_some());
    (id, conn)
}

/// Types `text` and waits for `answer` to come back.
fn run(conn: &mut Conn, text: &str, answer: &str) {
    let from = conn.data.len();
    conn.type_in(text);
    conn.wait_for(answer, from);
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// The processes of session `id`: its warden, its relay and its shell.
fn processes_of(env: &Env, conn: &mut Conn, id: &str) -> [u32; 3] {
    [
        env.find("warden", id).expect("a warden"),
        env.find("relay", id).expect("a relay"),
        conn.status().pid,
    ]
}

#[test]
fn a_terminal_no_keep_named_writes_nothing() {
    let mut env = env();
    let id = env.start("plain", &SH);
    let mut conn = env.connect(&id);
    conn.attach(0);
    run(&mut conn, "echo row-$((6*7))\n", "row-42\r\n");
    std::thread::sleep(Duration::from_millis(600));
    conn.send(Message::Detach);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!env.home.join(".local").exists());
}

#[test]
fn a_kept_terminal_writes_how_it_is_started_and_what_it_shows() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "kept");
    run(&mut conn, "echo row-$((6*7))\n", "row-42\r\n");
    wait_for_line(&env, &id, "row-42");
    let record = record(&env, &id).unwrap();
    assert_eq!(record.request.argv, request().argv);
    assert_eq!(record.request.env, request().env);
    assert_eq!(record.sockets, env.dir);
    assert_eq!(record.pid, conn.status().pid);
    assert!(record.request.cwd.is_some(), "{record:?}");
    let kept = screen(&env, &id).unwrap();
    assert!(kept.columns > 0 && kept.rows > 0);
}

#[test]
fn the_alternate_screen_and_what_is_not_text_are_never_in_the_record() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "secrets");
    // A script says them, so that no line that is typed holds them.
    let script = env.script(
        "secrets",
        "#!/bin/sh\ns=SECRET\n\
         printf '\\033]0;title-%s\\007' $s\n\
         printf '\\033]52;c;%s\\007' $s\n\
         printf '\\033_apc-%s\\033\\\\' $s\n\
         printf '\\033P+q%s\\033\\\\' $s\n\
         printf '\\033[?1049halt-%s\\033[?1049l' $s\n\
         echo shown-$((6*7))\n",
    );
    run(
        &mut conn,
        &format!("{}\n", script.display()),
        "shown-42\r\n",
    );
    wait_for_line(&env, &id, "shown-42");
    let dir = env.home.join(".local/share/bateri/kept").join(&id);
    for name in ["screen", "request"] {
        let file = std::fs::read(dir.join(name)).unwrap();
        assert!(
            !String::from_utf8_lossy(&file).contains("SECRET"),
            "{name}: {:?}",
            String::from_utf8_lossy(&file)
        );
    }
}

/// The path of `name` in `PATH`.
fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// Starts `args` as a kept terminal, waits for `ready`, types half a line and leaves: what the
/// record then holds has the line before and not the typed one.
fn half_typed_is_not_kept(env: &mut Env, label: &str, args: &[&str], ready: &str) {
    let mut all = vec!["--"];
    all.extend_from_slice(args);
    let id = env.start(label, &all);
    let mut conn = env.connect(&id);
    conn.attach(0);
    conn.send(Message::Keep(request()));
    if !ready.is_empty() {
        conn.wait_for(ready, 0);
    }
    // A line that ran, in words every one of these shells takes; what is typed does not hold
    // what it prints.
    run(&mut conn, "echo ran-4\"\"2\n", "ran-42");
    let from = conn.data.len();
    conn.type_in("echo HALF");
    conn.wait_for("HALF", from);
    std::thread::sleep(Duration::from_millis(400));
    // The last client leaves: the screen is written then.
    drop(conn);
    wait_for_line(env, &id, "ran-42");
    std::thread::sleep(Duration::from_millis(400));
    let text = screen_text(env, &id);
    assert!(!text.contains("HALF"), "{label}: {text:?}");
}

#[test]
fn a_line_typed_at_a_shell_with_no_integration_is_never_kept() {
    let mut env = env();
    env.set_var("PS1", "$ ");
    // fish waits ten seconds for answers this terminal's client does not give.
    env.set_var("fish_features", "no-query-term");
    half_typed_is_not_kept(&mut env, "plain-sh", &["/bin/sh"], "");
    if let Some(bash) = which("bash") {
        half_typed_is_not_kept(
            &mut env,
            "plain-bash",
            &[bash.to_str().unwrap(), "--norc", "--noprofile", "-i"],
            "",
        );
    }
    if let Some(zsh) = which("zsh") {
        half_typed_is_not_kept(
            &mut env,
            "plain-zsh",
            &[zsh.to_str().unwrap(), "-f", "-i"],
            "",
        );
    }
    if let Some(fish) = which("fish") {
        half_typed_is_not_kept(
            &mut env,
            "plain-fish",
            &[fish.to_str().unwrap(), "--no-config", "-i"],
            "",
        );
    }
}

/// The marks and the link bateri's integration puts around a prompt, in each shell's words.
#[test]
fn a_line_typed_at_an_integrated_shell_is_never_kept() {
    let mut env = env();
    env.set_var("fish_features", "no-query-term");
    if let Some(bash) = which("bash") {
        let rc = env.script(
            "bashrc",
            "PS1='\\[\\e]133;A;bt_block=1\\a\\e]8;;bateri://block/1\\a\\]$ \\[\\e]133;B\\a\\]'\n\
             PS0='\\[\\e]8;;\\a\\e]133;C\\a\\]'\n\
             echo ready-$((1+1))\n",
        );
        half_typed_is_not_kept(
            &mut env,
            "marked-bash",
            &[
                bash.to_str().unwrap(),
                "--noprofile",
                "--rcfile",
                rc.to_str().unwrap(),
                "-i",
            ],
            "ready-2",
        );
    }
    if let Some(zsh) = which("zsh") {
        let dir = env.dir.join("zdot");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(".zshrc"),
            "PROMPT=$'%{\\e]8;;bateri://block/1\\a%}$ %{\\e]133;B\\a%}'\n\
             precmd() { print -n '\\e]133;A;bt_block=1\\a' }\n\
             preexec() { print -n '\\e]8;;\\a\\e]133;C\\a' }\n\
             echo ready-$((1+1))\n",
        )
        .unwrap();
        env.set_var("ZDOTDIR", dir.to_str().unwrap());
        half_typed_is_not_kept(
            &mut env,
            "marked-zsh",
            &[zsh.to_str().unwrap(), "-i"],
            "ready-2",
        );
    }
    if let Some(fish) = which("fish") {
        let mark = "function fish_prompt; printf '\\e]133;A;bt_block=1\\a\\e]8;;bateri://block/1\\a$ \\e]133;B\\a'; end; \
                    function mark_run --on-event fish_preexec; printf '\\e]8;;\\a\\e]133;C\\a'; end; echo ready-(math 1+1)";
        half_typed_is_not_kept(
            &mut env,
            "marked-fish",
            &[fish.to_str().unwrap(), "--no-config", "-i", "-C", mark],
            "ready-2",
        );
    }
}

#[test]
fn a_stop_writes_what_is_shown_and_the_record_outlives_every_process() {
    stopped_with(libc::SIGTERM);
}

#[test]
fn a_hang_up_writes_as_a_stop_does() {
    stopped_with(libc::SIGHUP);
}

fn stopped_with(how: libc::c_int) {
    // Nothing is written by the clock here: only the stop can.
    let mut env = Env::new();
    let (id, mut conn) = kept_shell(&mut env, "stop");
    run(&mut conn, "echo last-$((6*7))\n", "last-42\r\n");
    let processes = processes_of(&env, &mut conn, &id);
    assert!(!screen_text(&env, &id).contains("last-42"), "written early");
    for pid in processes {
        signal(pid, how);
    }
    wait_for_line(&env, &id, "last-42");
    std::thread::sleep(Duration::from_secs(5));
    for pid in processes {
        if alive(pid) {
            signal(pid, libc::SIGKILL);
        }
    }
    wait("the processes to end", || {
        processes.iter().all(|&pid| !alive(pid))
    });
    assert!(record(&env, &id).is_some());
    assert!(screen_text(&env, &id).contains("last-42"));
}

#[test]
fn a_terminal_that_lost_its_keeper_is_written_when_its_shell_ends() {
    // As at a shutdown that takes them before the relay is told to stop.
    let mut env = Env::new();
    let (id, mut conn) = kept_shell(&mut env, "orphan");
    run(&mut conn, "echo last-$((6*7))\n", "last-42\r\n");
    let [keeper, relay, shell] = processes_of(&env, &mut conn, &id);
    assert!(!screen_text(&env, &id).contains("last-42"), "written early");
    signal(keeper, libc::SIGKILL);
    wait("the keeper to end", || !alive(keeper));
    signal(shell, libc::SIGKILL);
    wait_for_line(&env, &id, "last-42");
    wait("the relay to end", || !alive(relay));
}

#[test]
fn a_kill_loses_only_what_came_after_the_last_write() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "killed");
    run(&mut conn, "echo row-$((6*7))\n", "row-42\r\n");
    wait_for_line(&env, &id, "row-42");
    let processes = processes_of(&env, &mut conn, &id);
    for pid in processes {
        signal(pid, libc::SIGKILL);
    }
    wait("the processes to end", || {
        processes.iter().all(|&pid| !alive(pid))
    });
    assert!(record(&env, &id).is_some());
    assert!(screen_text(&env, &id).contains("row-42"));
}

#[test]
fn a_program_that_ends_takes_its_record_with_it_a_moment_later() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "exits");
    run(&mut conn, "echo row-$((6*7))\n", "row-42\r\n");
    wait_for_line(&env, &id, "row-42");
    let ended = Instant::now();
    conn.type_in("exit\n");
    conn.until("the end", |c| c.ended.is_some());
    assert!(record(&env, &id).is_some(), "not at once");
    wait("the record to go", || record(&env, &id).is_none());
    assert!(
        ended.elapsed() >= Duration::from_secs(2),
        "{:?}",
        ended.elapsed()
    );
    assert!(screen(&env, &id).is_none());
}

#[test]
fn a_program_that_ends_with_nobody_there_takes_its_record_too() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "alone");
    conn.type_in("sleep 1; exit\n");
    drop(conn);
    wait("the record to go", || record(&env, &id).is_none());
}

#[test]
fn a_terminate_takes_the_record_at_once() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "ended");
    run(&mut conn, "echo row-$((6*7))\n", "row-42\r\n");
    wait_for_line(&env, &id, "row-42");
    let asked = Instant::now();
    conn.send(Message::Terminate { force: true });
    wait("the record to go", || record(&env, &id).is_none());
    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "{:?}",
        asked.elapsed()
    );
    env.wait_gone(&id);
    assert!(record(&env, &id).is_none());
}

#[test]
fn a_warden_that_dies_leaves_the_record() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "orphan");
    run(&mut conn, "echo row-$((6*7))\n", "row-42\r\n");
    wait_for_line(&env, &id, "row-42");
    let [warden, relay, shell] = processes_of(&env, &mut conn, &id);
    signal(warden, libc::SIGKILL);
    wait("the warden to end", || !alive(warden));
    signal(shell, libc::SIGKILL);
    wait("the relay to leave", || !alive(relay));
    std::thread::sleep(Duration::from_secs(3));
    assert!(record(&env, &id).is_some());
}

#[test]
fn a_forget_empties_the_screen_file_at_once_and_a_memory_one_leaves_it() {
    // Long enough that no write by the clock comes in between.
    let mut env = Env::new();
    let (id, mut conn) = kept_shell(&mut env, "forgets");
    run(&mut conn, "echo row-$((6*7))\n", "row-42\r\n");
    // A client that comes and goes writes the screen.
    conn.send(Message::Detach);
    wait_for_line(&env, &id, "row-42");
    conn.attach(OFFSET_END);
    conn.send(Message::Forget { memory_only: true });
    conn.status();
    assert!(screen_text(&env, &id).contains("row-42"), "memory only");
    // And it stays through the writes that follow.
    run(&mut conn, "clear; echo later-$((6*7))\n", "later-42\r\n");
    conn.send(Message::Detach);
    wait_for_line(&env, &id, "later-42");
    let text = screen_text(&env, &id);
    assert!(text.contains("row-42"), "{text:?}");
    assert_eq!(text.matches("later-42").count(), 1, "{text:?}");
    conn.attach(OFFSET_END);
    conn.send(Message::Forget { memory_only: false });
    conn.status();
    assert!(screen(&env, &id).unwrap().lines.is_empty());
    assert!(record(&env, &id).is_some(), "only the screen is forgotten");
}

#[test]
fn a_kept_terminal_stays_kept_under_a_newer_relay() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "newer");
    run(&mut conn, "echo before-$((6*7))\n", "before-42\r\n");
    wait_for_line(&env, &id, "before-42");
    let relay = env.find("relay", &id).expect("a relay");
    let newer = env.newer_kablo("kept");
    conn.send(Message::Upgrade {
        path: newer.as_os_str().as_bytes().to_vec(),
    });
    conn.until_closed();
    wait("a new relay", || {
        env.find("relay", &id).is_some_and(|new| new != relay)
    });
    let mut conn = env.connect(&id);
    conn.attach(OFFSET_END);
    run(&mut conn, "echo after-$((6*7))\n", "after-42\r\n");
    wait_for_line(&env, &id, "after-42");
    assert!(screen_text(&env, &id).contains("before-42"));
}

/// The directory of the record follows the shell's.
fn follows_cd(env: &mut Env, args: &[&str]) {
    let mut all = vec!["--"];
    all.extend_from_slice(args);
    let id = env.start("moves", &all);
    let mut conn = env.connect(&id);
    conn.attach(0);
    conn.send(Message::Keep(request()));
    let target = std::fs::canonicalize(&env.dir).unwrap().join("deeper");
    std::fs::create_dir(&target).unwrap();
    run(
        &mut conn,
        &format!("cd {} && echo moved-$((6*7))\n", target.display()),
        "moved-42\r\n",
    );
    wait("the directory", || {
        record(env, &id).is_some_and(|record| {
            record.request.cwd == Some(target.as_os_str().as_bytes().to_vec())
        })
    });
}

#[test]
fn the_record_has_the_directory_the_shell_moved_to() {
    follows_cd(&mut env(), &["/bin/sh"]);
}

/// The first process of a terminal of bateri's on a Mac is `login`, which runs as root and
/// whose directory cannot be read: the shell is its child.
#[cfg(target_os = "macos")]
#[test]
fn the_record_has_the_directory_of_the_shell_under_login() {
    let mut env = env();
    let user = std::env::var("USER").expect("a user name");
    follows_cd(&mut env, &["/usr/bin/login", "-qflp", &user, "/bin/sh"]);
}

#[test]
fn a_keep_goes_through_the_bridge_to_a_terminal_nobody_is_attached_to() {
    let mut env = env();
    let id = env.start("bridged", &SH);
    let mut bridge = Bridge::start(&env);
    bridge.send(Some(&id), Message::Keep(request()));
    wait("the record", || record(&env, &id).is_some());
}

#[test]
fn a_bridge_that_starts_removes_the_records_nothing_wrote_for_a_month() {
    let env = env();
    let old = store(&env);
    let record = Record {
        sockets: env.dir.clone(),
        pid: 1,
        base: 0,
        request: request(),
    };
    for name in ["p1", "p2"] {
        old.put_request(&session(name), &record).unwrap();
    }
    let path = env.home.join(".local/share/bateri/kept/p1/request");
    let month_ago = SystemTime::now() - Duration::from_secs(31 * 24 * 60 * 60);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(month_ago)
        .unwrap();
    let mut bridge = Bridge::start(&env);
    bridge.pump(Duration::from_millis(100));
    wait("the old one to go", || {
        !Path::new(&env.home)
            .join(".local/share/bateri/kept/p1")
            .exists()
    });
    assert!(env.home.join(".local/share/bateri/kept/p2").exists());
}

#[test]
fn a_bridge_that_finds_an_old_record_of_a_terminal_that_runs_marks_it_as_in_use() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "quiet");
    run(&mut conn, "echo row-$((6*7))\n", "row-42\r\n");
    wait_for_line(&env, &id, "row-42");
    let dir = env.home.join(".local/share/bateri/kept").join(&id);
    let month_ago = SystemTime::now() - Duration::from_secs(31 * 24 * 60 * 60);
    let written = |name: &str| {
        std::fs::metadata(dir.join(name))
            .unwrap()
            .modified()
            .unwrap()
    };
    for name in ["request", "screen"] {
        std::fs::File::options()
            .write(true)
            .open(dir.join(name))
            .unwrap()
            .set_modified(month_ago)
            .unwrap();
    }
    let _bridge = Bridge::start(&env);
    wait("the record to be marked", || {
        written("request") > month_ago + Duration::from_secs(60)
    });
}

#[test]
fn a_program_that_is_killed_leaves_its_record_with_what_it_said_last() {
    // Nothing is written by the clock here: only the end of the program can.
    let mut env = Env::new();
    let (id, mut conn) = kept_shell(&mut env, "slain");
    run(&mut conn, "echo last-$((6*7))\n", "last-42\r\n");
    let shell = conn.status().pid;
    signal(shell, libc::SIGKILL);
    conn.until("the end", |c| c.ended.is_some());
    wait_for_line(&env, &id, "last-42");
    std::thread::sleep(Duration::from_secs(3));
    assert!(record(&env, &id).is_some());
}

#[test]
fn a_record_a_later_kablo_wrote_is_neither_written_nor_removed() {
    let mut env = env();
    let id = env.start("later", &SH);
    let dir = env.home.join(".local/share/bateri/kept").join(&id);
    std::fs::create_dir_all(&dir).unwrap();
    let later = b"KBKR\x02something a later kablo knows";
    std::fs::write(dir.join("request"), later).unwrap();
    let mut conn = env.connect(&id);
    conn.attach(0);
    conn.send(Message::Keep(request()));
    conn.status();
    conn.type_in("exit\n");
    conn.until("the end", |c| c.ended.is_some());
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(std::fs::read(dir.join("request")).unwrap(), later);
    assert!(!dir.join("screen").exists());
}

#[test]
fn the_record_has_the_label_the_terminal_was_given_later() {
    let mut env = env();
    let (id, mut conn) = kept_shell(&mut env, "labelled");
    let mut bridge = Bridge::start(&env);
    bridge.send(Some(&id), Message::Label("the build".to_owned()));
    bridge.status(&id);
    run(&mut conn, "echo row-$((6*7))\n", "row-42\r\n");
    wait("the label in the record", || {
        record(&env, &id).is_some_and(|record| record.request.label.as_deref() == Some("the build"))
    });
}

#[test]
fn a_bridge_says_the_keep_again_to_a_relay_it_connects_to_anew() {
    let mut env = env();
    let id = env.start("again", &SH);
    let mut bridge = Bridge::start(&env);
    bridge.attach(&id, 0);
    bridge.send(Some(&id), Message::Keep(request()));
    wait("the record", || record(&env, &id).is_some());
    // The relay that read it is gone with what it wrote: the next has nothing to go by.
    std::fs::remove_dir_all(env.home.join(".local/share/bateri/kept").join(&id)).unwrap();
    let relay = env.find("relay", &id).expect("a relay");
    signal(relay, libc::SIGKILL);
    let gone = id.clone();
    bridge.until("a new connection", move |b| {
        b.sessions
            .get(&gone)
            .is_some_and(|seen| !seen.attached.is_empty())
    });
    let start = Instant::now();
    while record(&env, &id).is_none() {
        bridge.pump(Duration::from_millis(50));
        assert!(start.elapsed() < PATIENCE, "the keep was not said again");
    }
}

// --- starting a sleeping terminal again ------------------------------------

/// A terminal's prompt in these tests: what a new shell says once when it starts.
const PROMPT: &str = "kb> ";

/// Past any offset a terminal reaches before it is started again for the first time.
const FIRST_BASE: u64 = 1 << 40;

fn prompting_request(argv: &[&str]) -> NewSession {
    let mut request = request();
    request.argv = argv.iter().map(|word| word.as_bytes().to_vec()).collect();
    request
        .env
        .push((b"PS1".to_vec(), PROMPT.as_bytes().to_vec()));
    request
}

fn window(cols: u16, rows: u16) -> Size {
    Size {
        cols,
        rows,
        xpixel: 0,
        ypixel: 0,
    }
}

/// The `attach` of a client that wants a sleeping terminal started.
fn reviving(offset: u64) -> Message {
    let mut view = View::new(window(80, 24));
    view.revive = true;
    Message::Attach {
        offset,
        view: Some(view),
    }
}

/// Ends every process of terminal `id` at once, as a machine that goes down does: nothing
/// of it gets to say anything.
fn switch_off(env: &Env, id: &str) {
    let mut processes: Vec<u32> = ["warden", "relay"]
        .iter()
        .filter_map(|role| env.find(role, id))
        .collect();
    let shells: Vec<u32> = env
        .processes()
        .into_iter()
        .filter(|(_, parent, _)| processes.contains(parent))
        .map(|(pid, _, _)| pid)
        .collect();
    processes.extend(shells);
    for &pid in &processes {
        signal(pid, libc::SIGKILL);
    }
    wait("the processes to end", || {
        processes.iter().all(|&pid| !alive(pid))
    });
}

/// A kept terminal whose shell moved to `directory` and said `marker` there, switched off
/// once that was written: its number, and where its stream stood.
fn slept(env: &mut Env, label: &str, directory: &Path, marker: &str) -> (String, u64) {
    let id = env.start(label, &SH);
    let mut conn = env.connect(&id);
    conn.attach(0);
    conn.send(Message::Keep(prompting_request(&["/bin/sh"])));
    wait("the record", || record(env, &id).is_some());
    run(
        &mut conn,
        &format!("cd {}; echo {marker}-$((6*7))\n", directory.display()),
        &format!("{marker}-42\r\n"),
    );
    wait_for_line(env, &id, &format!("{marker}-42"));
    wait("the directory in the record", || {
        record(env, &id).is_some_and(|record| {
            record.request.cwd == Some(directory.as_os_str().as_bytes().to_vec())
        })
    });
    conn.status();
    let stood = conn.status().offset;
    switch_off(env, &id);
    (id, stood)
}

/// Attaches through `bridge` asking for the terminal to be started, and returns where the
/// stream starts.
fn wake(bridge: &mut Bridge, id: &str, offset: u64) -> (u64, bool) {
    let before = bridge.seen(id).attached.len();
    bridge.send(Some(id), reviving(offset));
    bridge.until("attached", |b| {
        b.sessions
            .get(id)
            .is_some_and(|seen| seen.attached.len() > before)
    });
    *bridge.seen(id).attached.last().unwrap()
}

/// The screen and the scrollback of `id`, as text.
fn shown(bridge: &mut Bridge, id: &str) -> String {
    let mut capture = Capture::default();
    capture.history = 1000;
    bridge.read_text(id, capture).2
}

fn say(bridge: &mut Bridge, id: &str, command: &str, answer: &str) {
    let from = bridge.seen(id).data.len();
    bridge.send(Some(id), Message::Input(command.as_bytes().to_vec()));
    let (id, answer) = (id.to_owned(), answer.as_bytes().to_vec());
    bridge.until("the answer", move |b| {
        b.sessions.get(&id).is_some_and(|seen| {
            seen.data
                .get(from..)
                .is_some_and(|rest| rest.windows(answer.len()).any(|w| w == answer.as_slice()))
        })
    });
}

fn place(env: &Env, name: &str) -> PathBuf {
    let path = env.home.join(name);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::canonicalize(path).unwrap()
}

/// Waits until the prompt is at the foot of the screen, then returns the screen.
fn at_prompt(bridge: &mut Bridge, id: &str) -> String {
    let start = Instant::now();
    loop {
        let text = shown(bridge, id);
        if text.trim_end().ends_with(PROMPT.trim_end()) {
            return text;
        }
        assert!(start.elapsed() < PATIENCE, "no prompt: {text:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// What `text` has below the line that answers `marker`: one new prompt, and no other.
fn prompts_below(text: &str, marker: &str) -> usize {
    let (_, below) = text
        .split_once(&format!("{marker}-42\n"))
        .unwrap_or_else(|| panic!("no {marker} in {text:?}"));
    below.matches(PROMPT.trim_end()).count()
}

fn comes_back(socket_directory_too: bool) {
    let mut env = env();
    let directory = place(&env, "work");
    let (id, stood) = slept(&mut env, "back", &directory, "first");
    if socket_directory_too {
        // The sockets, their locks and marks; this test's home is under the same
        // directory and stays.
        for entry in std::fs::read_dir(&env.dir).unwrap() {
            let path = entry.unwrap().path();
            if path != env.home {
                std::fs::remove_file(path).unwrap();
            }
        }
    } else {
        assert!(
            env.socket(&id).exists(),
            "the socket stays when nothing tidies"
        );
    }

    let mut bridge = Bridge::start(&env);
    let (offset, truncated) = wake(&mut bridge, &id, stood);
    assert!(offset >= FIRST_BASE, "{offset}");
    assert!(truncated);
    assert_eq!(bridge.seen(&id).revived, 1);
    let text = at_prompt(&mut bridge, &id);
    // The line that was typed, its answer, the prompt it left, and below them the one of the
    // new shell.
    assert!(text.contains("first-42"), "{text:?}");
    assert_eq!(prompts_below(&text, "first"), 1, "{text:?}");
    say(
        &mut bridge,
        &id,
        "pwd -P\n",
        &format!("{}\r\n", directory.display()),
    );
    assert_eq!(bridge.status(&id).state, State::RUNNING);
    assert!(record(&env, &id).is_some());
}

#[test]
fn a_sleeping_terminal_comes_back_where_it_was_with_its_past() {
    comes_back(false);
}

#[test]
fn a_sleeping_terminal_comes_back_when_its_socket_directory_is_gone() {
    comes_back(true);
}

/// Every offset a client is told of names one byte, over two starts: a later start begins
/// past everything the one before could have said.
#[test]
fn a_bridge_that_loses_a_terminal_starts_it_again_and_never_repeats_an_offset() {
    let mut env = env();
    let directory = place(&env, "work");
    let (id, stood) = slept(&mut env, "twice", &directory, "first");
    let mut bridge = Bridge::start(&env);
    let (first, _) = wake(&mut bridge, &id, stood);
    say(&mut bridge, &id, "echo second-$((6*7))\n", "second-42\r\n");
    wait_for_line(&env, &id, "second-42");
    let stood = bridge.seen(&id).next;
    assert!(stood > first);

    // The same bridge, the same attach: its own reconnect asks again.
    switch_off(&env, &id);
    bridge.until("the terminal again", |b| {
        b.sessions.get(&id).is_some_and(|seen| seen.revived == 2)
    });
    let (second, truncated) = *bridge.seen(&id).attached.last().unwrap();
    assert!(second >= 2 * FIRST_BASE, "{second} after {stood}");
    assert!(second > stood);
    assert!(truncated);
    let text = at_prompt(&mut bridge, &id);
    assert!(
        text.contains("first-42") && text.contains("second-42"),
        "{text:?}"
    );
    assert_eq!(prompts_below(&text, "second"), 1, "{text:?}");
    say(&mut bridge, &id, "echo third-$((6*7))\n", "third-42\r\n");
    assert!(bridge.errors.is_empty(), "{:?}", bridge.errors);

    // A client that was away and asks from an offset of the first life gets the picture.
    let mut late = Bridge::start(&env);
    let (offset, truncated) = wake(&mut late, &id, first + 1);
    assert!(truncated && offset >= second, "{offset} {truncated}");
    assert_eq!(late.seen(&id).revived, 0, "it did not start this one");
}

#[test]
fn two_clients_that_wake_one_terminal_get_one_shell() {
    let mut env = env();
    let directory = place(&env, "work");
    let (id, stood) = slept(&mut env, "pair", &directory, "first");
    let mut one = Bridge::start(&env);
    let mut two = Bridge::start(&env);
    one.send(Some(&id), reviving(stood));
    two.send(Some(&id), reviving(stood));
    for bridge in [&mut one, &mut two] {
        bridge.until("attached", |b| {
            b.sessions
                .get(&id)
                .is_some_and(|seen| !seen.attached.is_empty())
        });
        assert!(bridge.errors.is_empty(), "{:?}", bridge.errors);
    }
    let revived = one.seen(&id).revived + two.seen(&id).revived;
    assert_eq!(revived, 1, "one of them started it");
    let relays = env
        .processes()
        .iter()
        .filter(|(_, _, command)| command.contains(&format!("kablo relay --id {id}")))
        .count();
    assert_eq!(relays, 1);
    say(&mut one, &id, "echo shared-$((6*7))\n", "shared-42\r\n");
    two.until("the same shell", |b| {
        b.sessions.get(&id).is_some_and(|seen| {
            seen.data
                .windows(b"shared-42".len())
                .any(|w| w == b"shared-42")
        })
    });
}

/// What the files of the record of `id` hold.
fn files(env: &Env, id: &str) -> [Vec<u8>; 2] {
    let dir = env.home.join(".local/share/bateri/kept").join(id);
    ["request", "screen"].map(|name| std::fs::read(dir.join(name)).unwrap())
}

#[test]
fn a_shell_that_cannot_be_started_leaves_the_record_as_it_was() {
    let mut env = env();
    let id = env.start("broken", &SH);
    let mut conn = env.connect(&id);
    conn.attach(0);
    let shell = env.dir.join("later-shell");
    conn.send(Message::Keep(prompting_request(&[shell.to_str().unwrap()])));
    wait("the record", || record(&env, &id).is_some());
    run(&mut conn, "echo first-$((6*7))\n", "first-42\r\n");
    wait_for_line(&env, &id, "first-42");
    switch_off(&env, &id);
    let before = files(&env, &id);

    let mut bridge = Bridge::start(&env);
    bridge.send(Some(&id), reviving(0));
    let (session, code, why) = bridge.next_error();
    assert_eq!(session.as_deref(), Some(id.as_str()));
    assert_eq!(code, ErrorCode::REVIVE_FAILED, "{why}");
    assert!(!why.is_empty());
    assert_eq!(files(&env, &id), before);
    assert!(
        !env.dir.join(format!("{id}.screen")).exists(),
        "what was left for the relay went with the start"
    );
    assert_eq!(bridge.status(&id).state, State::SLEEPING);

    let script = format!("#!/bin/sh\nPS1='{PROMPT}' exec /bin/sh -i\n");
    env.script("later-shell", &script);
    let (offset, _) = wake(&mut bridge, &id, 0);
    assert!(offset >= FIRST_BASE);
    let text = at_prompt(&mut bridge, &id);
    assert!(text.contains("first-42"), "{text:?}");
}

#[test]
fn a_sleeping_terminal_is_listed_and_only_a_client_that_asks_starts_it() {
    let mut env = env();
    let directory = place(&env, "work");
    let (id, _) = slept(&mut env, "asleep", &directory, "first");
    let mut bridge = Bridge::start(&env);

    bridge.send(Some(&id), Message::attach(0));
    let (_, code, why) = bridge.next_error();
    assert_eq!(code, ErrorCode::UNKNOWN_SESSION, "{why}");
    bridge.send(Some(&id), Message::Input(b"x".to_vec()));
    let (_, code, _) = bridge.next_error();
    assert_eq!(code, ErrorCode::NOT_ATTACHED);

    let listed = bridge.list();
    let status = listed
        .iter()
        .find(|status| status.id.as_str() == id)
        .unwrap();
    assert_eq!((status.state, status.pid), (State::SLEEPING, 0));
    assert_eq!(status.cwd, Some(directory.as_os_str().as_bytes().to_vec()));
    assert_eq!(bridge.status(&id).state, State::SLEEPING);
    let list = env.kablo().arg("list").output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout).into_owned();
    let line = list.lines().find(|line| line.starts_with(&id)).unwrap();
    assert!(line.contains("sleeping"), "{line:?}");

    // A keep that reaches it asleep is how it is started from now on; its directory stays.
    bridge.send(
        Some(&id),
        Message::Keep(prompting_request(&["/bin/sh", "-i"])),
    );
    wait("the new request", || {
        record(&env, &id).is_some_and(|record| record.request.argv.len() == 2)
    });
    let request = record(&env, &id).unwrap().request;
    assert_eq!(request.cwd, Some(directory.as_os_str().as_bytes().to_vec()));

    bridge.send(Some(&id), Message::Terminate { force: false });
    wait("the record to go", || record(&env, &id).is_none());
    assert!(!bridge.list().iter().any(|status| status.id.as_str() == id));
    bridge.send(Some(&id), reviving(0));
    let (_, code, _) = bridge.next_error();
    assert_eq!(code, ErrorCode::UNKNOWN_SESSION);
}

#[test]
fn the_end_command_takes_the_record_of_a_sleeping_terminal() {
    let mut env = env();
    let directory = place(&env, "work");
    let (id, _) = slept(&mut env, "ended", &directory, "first");
    let ended = env.kablo().args(["end", &id]).output().unwrap();
    assert!(ended.status.success(), "{ended:?}");
    assert!(record(&env, &id).is_none());
}

#[test]
fn a_shell_whose_directory_is_gone_is_started_at_home() {
    let mut env = env();
    let directory = place(&env, "work");
    let (id, stood) = slept(&mut env, "homeless", &directory, "first");
    std::fs::remove_dir_all(&directory).unwrap();
    let mut bridge = Bridge::start(&env);
    wake(&mut bridge, &id, stood);
    at_prompt(&mut bridge, &id);
    let home = std::fs::canonicalize(&env.home).unwrap();
    say(
        &mut bridge,
        &id,
        "pwd -P\n",
        &format!("{}\r\n", home.display()),
    );
}

#[test]
fn a_started_terminal_stays_kept_and_keeps_its_offsets_under_a_newer_relay() {
    let mut env = env();
    let directory = place(&env, "work");
    let (id, stood) = slept(&mut env, "upgraded", &directory, "first");
    let mut bridge = Bridge::start(&env);
    let (first, _) = wake(&mut bridge, &id, stood);
    say(&mut bridge, &id, "echo second-$((6*7))\n", "second-42\r\n");
    bridge.hang_up();
    let relay = env.find("relay", &id).expect("a relay");
    let newer = env.newer_kablo("kept");
    let mut conn = env.connect(&id);
    conn.send(Message::Upgrade {
        path: newer.as_os_str().as_bytes().to_vec(),
    });
    conn.until_closed();
    wait("a new relay", || {
        env.find("relay", &id).is_some_and(|new| new != relay)
    });
    let mut conn = env.connect(&id);
    let status = conn.status();
    assert!(status.offset > first, "{}", status.offset);
    conn.attach(OFFSET_END);
    run(&mut conn, "echo third-$((6*7))\n", "third-42\r\n");
    wait_for_line(&env, &id, "third-42");
    assert_eq!(record(&env, &id).unwrap().base, FIRST_BASE);
    assert!(screen_text(&env, &id).contains("first-42"));
}

#[test]
fn a_relay_that_dies_after_a_start_takes_none_of_the_past_with_it() {
    let mut env = env();
    let directory = place(&env, "work");
    let (id, stood) = slept(&mut env, "crashes", &directory, "first");
    let mut bridge = Bridge::start(&env);
    wake(&mut bridge, &id, stood);
    say(&mut bridge, &id, "echo second-$((6*7))\n", "second-42\r\n");
    wait_for_line(&env, &id, "second-42");
    let relay = env.find("relay", &id).expect("a relay");
    signal(relay, libc::SIGKILL);
    wait("a new relay", || {
        env.find("relay", &id).is_some_and(|new| new != relay)
    });
    let mut conn = env.connect(&id);
    conn.attach(OFFSET_END);
    run(&mut conn, "echo third-$((6*7))\n", "third-42\r\n");
    wait_for_line(&env, &id, "third-42");
    let text = screen_text(&env, &id);
    for line in ["first-42", "second-42", "third-42"] {
        assert_eq!(text.matches(line).count(), 1, "{line}: {text:?}");
    }
}

#[test]
fn a_terminal_whose_program_ends_as_soon_as_it_is_started_again_is_forgotten() {
    let mut env = env();
    let id = env.start("short", &SH);
    let mut conn = env.connect(&id);
    conn.attach(0);
    let script = env.script("over", "#!/bin/sh\nexit 0\n");
    conn.send(Message::Keep(prompting_request(&[script
        .to_str()
        .unwrap()])));
    wait("the record", || record(&env, &id).is_some());
    switch_off(&env, &id);
    let mut bridge = Bridge::start(&env);
    bridge.send(Some(&id), reviving(0));
    wait("the record to go", || record(&env, &id).is_none());
}
