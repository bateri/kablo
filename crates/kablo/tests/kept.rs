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
use kablo_proto::v1::{Message, NewSession, OFFSET_END};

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
    // Nothing is written by the clock here: only the stop can.
    let mut env = Env::new();
    let (id, mut conn) = kept_shell(&mut env, "stop");
    run(&mut conn, "echo last-$((6*7))\n", "last-42\r\n");
    let processes = processes_of(&env, &mut conn, &id);
    assert!(!screen_text(&env, &id).contains("last-42"), "written early");
    for pid in processes {
        signal(pid, libc::SIGTERM);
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
