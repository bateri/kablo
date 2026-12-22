use std::os::unix::fs::PermissionsExt;

use kablo_proto::SessionId;
use kablo_proto::v1::NewSession;

use super::*;

/// A store in a directory of this test's, removed when it goes.
struct Scratch {
    root: PathBuf,
    store: Store,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let root = std::env::temp_dir().join(format!("kk{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::at(root.join("kept"));
        Scratch { root, store }
    }

    fn screen_file(&self) -> PathBuf {
        self.store.dir(&id("p1")).unwrap().join(SCREEN)
    }

    fn bytes(&self) -> Vec<u8> {
        std::fs::read(self.screen_file()).unwrap()
    }

    fn lines(&self) -> Vec<Vec<u8>> {
        self.store.screen(&id("p1")).unwrap().unwrap().lines
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn id(id: &str) -> SessionId {
    SessionId::new(id).unwrap()
}

fn lines(numbers: std::ops::Range<u32>) -> Vec<Vec<u8>> {
    numbers
        .map(|n| format!("line {n}\r\n").into_bytes())
        .collect()
}

fn write(scratch: &Scratch, file: &mut ScreenFile, lines: Vec<Vec<u8>>) {
    file.write(&scratch.store, &id("p1"), (80, 24), lines)
        .unwrap();
}

fn record_of(pid: u32) -> Record {
    let mut request = NewSession::default();
    request.argv = vec![b"/bin/sh".to_vec()];
    request.env = vec![(b"TERM".to_vec(), b"xterm-256color".to_vec())];
    request.cwd = Some(b"/tmp".to_vec());
    request.history = Some(100);
    Record {
        sockets: PathBuf::from("/tmp/kablo-none"),
        pid,
        base: 0,
        request,
    }
}

#[test]
fn a_record_comes_back_as_it_was_and_is_open_to_its_user_alone() {
    let scratch = Scratch::new("record");
    let record = record_of(42);
    scratch.store.put_request(&id("p1"), &record).unwrap();
    assert_eq!(scratch.store.request(&id("p1")), Ok(Some(record)));
    assert_eq!(scratch.store.request(&id("p2")), Ok(None));
    let dir = scratch.store.dir(&id("p1")).unwrap();
    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&scratch.store.root), 0o700);
    assert_eq!(mode(&dir.join(REQUEST)), 0o600);
    let mut file = ScreenFile::default();
    write(&scratch, &mut file, lines(0..3));
    assert_eq!(mode(&scratch.screen_file()), 0o600);
    scratch.store.remove(&id("p1"));
    assert!(!dir.exists());
}

/// The formats as they were first written: they are read as long as kablo reads them.
#[test]
fn the_first_formats_are_read_byte_for_byte() {
    let scratch = Scratch::new("fixture");
    let dir = scratch.store.ensure(&id("p1")).unwrap();
    let request: &[u8] = include_bytes!("fixtures/request-v1");
    let screen: &[u8] = include_bytes!("fixtures/screen-v1");
    std::fs::write(dir.join(REQUEST), request).unwrap();
    std::fs::write(dir.join(SCREEN), screen).unwrap();
    assert_eq!(scratch.store.request(&id("p1")), Ok(Some(record_of(42))));
    let kept = scratch.store.screen(&id("p1")).unwrap().unwrap();
    assert_eq!((kept.columns, kept.rows), (80, 24));
    assert_eq!(kept.lines, lines(2..6));
    // What is written today of the same things is the same bytes.
    scratch.store.remove(&id("p1"));
    scratch
        .store
        .put_request(&id("p1"), &record_of(42))
        .unwrap();
    assert_eq!(std::fs::read(dir.join(REQUEST)).unwrap(), request);
    let mut file = ScreenFile::default();
    write(&scratch, &mut file, lines(0..4));
    write(&scratch, &mut file, lines(2..6));
    assert_eq!(scratch.bytes(), screen);
}

#[test]
fn a_later_kablos_record_is_left_as_it_is() {
    let scratch = Scratch::new("newer");
    let dir = scratch.store.ensure(&id("p1")).unwrap();
    let request = b"KBKR\x02whatever";
    let screen = b"KBKS\x02whatever";
    std::fs::write(dir.join(REQUEST), request).unwrap();
    std::fs::write(dir.join(SCREEN), screen).unwrap();
    assert_eq!(scratch.store.request(&id("p1")), Err(Unreadable::Newer));
    assert_eq!(scratch.store.screen(&id("p1")), Err(Unreadable::Newer));
    assert!(scratch.store.put_request(&id("p1"), &record_of(1)).is_err());
    let mut file = ScreenFile::default();
    assert!(
        file.write(&scratch.store, &id("p1"), (80, 24), lines(0..3))
            .is_err()
    );
    assert_eq!(std::fs::read(dir.join(REQUEST)).unwrap(), request);
    assert_eq!(std::fs::read(dir.join(SCREEN)).unwrap(), screen);
}

#[test]
fn only_what_changed_is_added_to_the_file() {
    let scratch = Scratch::new("diff");
    let mut file = ScreenFile::default();
    write(&scratch, &mut file, lines(0..10_000));
    let whole = scratch.bytes();
    // The history is full: a line arrives and the oldest goes, and the last line changes.
    let mut next = lines(1..10_001);
    *next.last_mut().unwrap() = b"changed\r\n".to_vec();
    write(&scratch, &mut file, next.clone());
    let after = scratch.bytes();
    assert!(after.starts_with(&whole), "appended, not written anew");
    assert!(
        after.len() - whole.len() < 100,
        "{}",
        after.len() - whole.len()
    );
    assert_eq!(scratch.lines(), next);
    // Nothing changed: nothing is written.
    write(&scratch, &mut file, next.clone());
    assert_eq!(scratch.bytes(), after);
    // The size changed: a record says so.
    file.write(&scratch.store, &id("p1"), (100, 30), next.clone())
        .unwrap();
    let kept = scratch.store.screen(&id("p1")).unwrap().unwrap();
    assert_eq!((kept.columns, kept.rows), (100, 30));
    assert_eq!(kept.lines, next);
}

#[test]
fn the_same_lines_over_and_over_are_still_told_apart_from_new_ones() {
    let scratch = Scratch::new("same");
    let mut file = ScreenFile::default();
    let yes = |n: usize| vec![b"y\r\n".to_vec(); n];
    write(&scratch, &mut file, yes(1000));
    write(&scratch, &mut file, yes(1001));
    assert_eq!(scratch.lines(), yes(1001));
    write(&scratch, &mut file, yes(5));
    assert_eq!(scratch.lines(), yes(5));
    write(&scratch, &mut file, lines(0..3));
    assert_eq!(scratch.lines(), lines(0..3));
    write(&scratch, &mut file, Vec::new());
    assert!(scratch.lines().is_empty());
}

#[test]
fn the_file_is_written_anew_when_the_dead_bytes_pass_the_live_ones() {
    let scratch = Scratch::new("compact");
    let mut file = ScreenFile::default();
    let block = |from: u32| -> Vec<Vec<u8>> {
        (from..from + 100)
            .map(|n| format!("{n:0>1000}\r\n").into_bytes())
            .collect()
    };
    for turn in 0..20 {
        write(&scratch, &mut file, block(turn * 100));
        let live: usize = block(turn * 100).iter().map(|line| line.len() + 4).sum();
        assert!(scratch.bytes().len() <= 2 * live + 1000, "turn {turn}");
        assert_eq!(scratch.lines(), block(turn * 100));
    }
}

#[test]
fn a_file_cut_at_any_byte_reads_as_the_records_before_the_cut() {
    let scratch = Scratch::new("cut");
    let mut file = ScreenFile::default();
    write(&scratch, &mut file, lines(0..3));
    let first = scratch.bytes().len();
    write(&scratch, &mut file, lines(0..5));
    let second = scratch.bytes().len();
    write(&scratch, &mut file, lines(2..7));
    let whole = scratch.bytes();
    for cut in 0..whole.len() {
        std::fs::write(scratch.screen_file(), &whole[..cut]).unwrap();
        let read = scratch.store.screen(&id("p1"));
        if cut < HEADER {
            assert_eq!(read, Err(Unreadable::Broken), "cut at {cut}");
            continue;
        }
        let expected = match cut {
            _ if cut < first => lines(0..0),
            _ if cut < second => lines(0..3),
            _ => lines(0..5),
        };
        assert_eq!(read.unwrap().unwrap().lines, expected, "cut at {cut}");
    }
    // A changed byte is as good as a cut.
    let mut torn = whole.clone();
    *torn.last_mut().unwrap() ^= 1;
    std::fs::write(scratch.screen_file(), &torn).unwrap();
    assert_eq!(scratch.lines(), lines(0..5));
}

#[test]
fn a_writer_that_finds_another_file_than_it_left_writes_it_anew() {
    let scratch = Scratch::new("other");
    let mut file = ScreenFile::default();
    write(&scratch, &mut file, lines(0..3));
    std::fs::write(scratch.screen_file(), b"KBKS\x01half a rec").unwrap();
    write(&scratch, &mut file, lines(0..4));
    assert_eq!(scratch.lines(), lines(0..4));
    std::fs::remove_file(scratch.screen_file()).unwrap();
    write(&scratch, &mut file, lines(0..4));
    assert_eq!(scratch.lines(), lines(0..4));
}

#[test]
fn a_write_that_cannot_be_made_leaves_the_old_file() {
    let scratch = Scratch::new("full");
    let mut file = ScreenFile::default();
    write(&scratch, &mut file, lines(0..3));
    let before = scratch.bytes();
    let dir = scratch.store.dir(&id("p1")).unwrap();
    // A whole write goes through another file of the directory, which cannot be made now.
    let scratch_path = dir.join(format!(".{SCREEN}.{}", std::process::id()));
    std::fs::create_dir(&scratch_path).unwrap();
    let mut fresh = ScreenFile::default();
    assert!(
        fresh
            .write(&scratch.store, &id("p1"), (80, 24), lines(0..9))
            .is_err()
    );
    assert_eq!(scratch.bytes(), before);
    assert_eq!(scratch.lines(), lines(0..3));
}

#[test]
fn one_terminal_keeps_its_newest_lines_up_to_the_limit() {
    let scratch = Scratch::new("limit");
    let mut file = ScreenFile::default();
    let line = |n: u32| format!("{n:0>1022}\r\n").into_bytes();
    let many: Vec<Vec<u8>> = (0..9000).map(line).collect();
    write(&scratch, &mut file, many);
    let kept = scratch.lines();
    assert_eq!(kept.len(), SCREEN_LIMIT / (1024 + 4));
    assert_eq!(kept.last(), Some(&line(8999)));
    assert!(scratch.bytes().len() <= SCREEN_LIMIT + 100);
}

#[test]
fn terminals_over_the_total_cut_their_own_to_an_equal_share() {
    let scratch = Scratch::new("share");
    // Eight others whose files take the whole total.
    let other = TOTAL_LIMIT / 8;
    for n in 2..10 {
        let dir = scratch.store.ensure(&id(&format!("p{n}"))).unwrap();
        let file = std::fs::File::create(dir.join(SCREEN)).unwrap();
        file.set_len(other).unwrap();
    }
    let mut file = ScreenFile::default();
    let line = |n: u32| format!("{n:0>1022}\r\n").into_bytes();
    write(&scratch, &mut file, (0..8000).map(line).collect());
    let share = usize::try_from(TOTAL_LIMIT / 9).unwrap();
    assert_eq!(scratch.lines().len(), share / (1024 + 4));
    // The others' are not touched.
    let second = scratch.store.dir(&id("p2")).unwrap().join(SCREEN);
    assert_eq!(std::fs::metadata(second).unwrap().len(), other);
}

#[test]
fn a_sweep_removes_old_records_of_terminals_that_do_not_run() {
    let scratch = Scratch::new("sweep");
    let sockets = scratch.root.join("s");
    std::fs::create_dir_all(&sockets).unwrap();
    let running = std::os::unix::net::UnixListener::bind(sockets.join("p2.sock")).unwrap();
    let mut record = record_of(1);
    record.sockets = sockets.clone();
    for name in ["p1", "p2", "p3"] {
        scratch.store.put_request(&id(name), &record).unwrap();
    }
    let now = SystemTime::now();
    scratch.store.sweep(now + STALE - Duration::from_secs(60));
    assert_eq!(scratch.store.ids().len(), 3, "not old yet");
    scratch.store.sweep(now + STALE + Duration::from_secs(60));
    // The one that runs keeps its record however old it is.
    assert_eq!(scratch.store.ids(), vec![id("p2")]);
    drop(running);
}

#[test]
fn a_name_of_dots_never_leaves_the_store() {
    let scratch = Scratch::new("dots");
    for name in [".", "..", ".hidden"] {
        assert_eq!(scratch.store.dir(&id(name)), None);
        scratch.store.remove(&id(name));
    }
}

#[test]
fn the_directory_the_shell_said_is_this_machines_newest() {
    let urls = [
        b"file://server/srv".to_vec(),
        b"file://mac.local/Users/a%20b/%C3%BC".to_vec(),
        b"file:///older".to_vec(),
    ];
    assert_eq!(
        directory_said(&urls, b"Mac.local"),
        Some("/Users/a b/ü".as_bytes().to_vec())
    );
    assert_eq!(directory_said(&urls, b"other"), Some(b"/older".to_vec()));
    assert_eq!(directory_said(&urls[..1], b"other"), None);
}

#[test]
fn the_file_and_the_screen_meet_where_the_screen_begins() {
    let lines = |all: &[&str]| -> Vec<Vec<u8>> {
        all.iter()
            .map(|line| format!("{line}\r\n").into_bytes())
            .collect()
    };
    let older = |kept: &[&str], shown: &[&str]| older_than(&lines(kept), &lines(shown));
    // The screen holds the end of what the file has, and more.
    assert_eq!(older(&["a", "b", "c", "d"], &["c", "d", "e"]), 2);
    assert_eq!(older(&["a", "b"], &["a", "b", "c"]), 0);
    // Nothing of the file is on it, or it holds nothing: all of the file is older.
    assert_eq!(older(&["a", "b"], &["x", "y"]), 2);
    assert_eq!(older(&["a", "b"], &[]), 2);
    assert_eq!(older(&["a", "b"], &["", ""]), 2);
    // A screen built from the middle of a line: that line is taken from the screen.
    assert_eq!(
        older(&["aaa", "bbb", "ccc", "ddd"], &["b", "ccc", "ddd"]),
        1
    );
    // Lines that repeat meet at the last place, so that nothing is lost.
    assert_eq!(older(&["x", "y", "x", "y"], &["x", "y", "z"]), 2);
    // A file that begins further on than the screen has nothing from before it.
    assert_eq!(older(&["c", "d"], &["a", "b", "c", "d", "e"]), 0);
    // The colours and links of a line are not what it says.
    let kept = vec![
        b"one\r\n".to_vec(),
        b"\x1b]8;;a:1\x1b\\\x1b[31mtwo\x1b[0m\x1b]8;;\x07\r\n".to_vec(),
    ];
    assert_eq!(older_than(&kept, &lines(&["two", "three"])), 1);
}

#[test]
fn a_file_brought_up_to_date_look_by_look_says_what_a_whole_one_would() {
    use kablo_screen::{Keeper, Screen};

    let scratch = Scratch::new("follow");
    let mut screen = Screen::new(40, 6, 50);
    let mut keeper = Keeper::default();
    let mut file = ScreenFile::default();
    // Writes what came since and compares the file with what every row says.
    let mut write = |screen: &Screen, step: &str| {
        let change = screen.keep(&mut keeper, SCREEN_LIMIT);
        file.update(&scratch.store, &id("p1"), screen.size(), &change, &keeper)
            .unwrap();
        let mut fresh = keeper.clone();
        fresh.read_again();
        let whole = screen.kept_lines(&mut fresh);
        assert_eq!(scratch.lines(), whole, "{step}");
        change
    };

    screen.feed(b"one\r\ntwo\r\n");
    write(&screen, "the first look");
    screen.feed(
        b"\x1b]133;A;bt_block=1\x07\x1b]8;;bateri://block/1\x07$ \x1b]133;B\x07make\
          \x1b]8;;\x07\x1b]133;C\x07\r\n",
    );
    screen.feed("out\r\n".repeat(20).as_bytes());
    write(&screen, "a command runs");
    let before = scratch.bytes();
    screen.feed(b"more\r\n");
    write(&screen, "one row");
    let after = scratch.bytes();
    assert!(after.starts_with(&before), "appended");
    assert!(after.len() - before.len() < 100, "what came and no more");

    screen.feed(b"\x1b]133;D;1;bt_block=1\x07");
    let change = write(&screen, "the command ends above the screen");
    assert_eq!(change.patched.len(), 1);
    assert!(scratch.bytes().starts_with(&after), "appended");

    screen.feed("past the limit\r\n".repeat(80).as_bytes());
    write(&screen, "a full history");
    screen.feed("wraps ".repeat(30).as_bytes());
    write(&screen, "a line that reaches the screen");
    screen.feed(b"\r\n\x1b[?1049hfull screen\r\n");
    write(&screen, "the alternate screen");
    screen.feed(b"\x1b[?1049l");
    write(&screen, "back from it");
    screen.resize(17, 9);
    write(&screen, "a new size");
    screen.feed("after\r\n".repeat(3).as_bytes());
    write(&screen, "more at the new size");
    screen.forget_history();
    write(&screen, "forgotten");
    screen.feed(b"\x1b[2J\x1b[H");
    write(&screen, "cleared");
    // Enough appends for the file to be written anew now and then.
    let (mut longest, mut shrank) = (0, false);
    for n in 0..600 {
        screen.feed(format!("{n} {}\r\n", "x".repeat(200)).as_bytes());
        write(&screen, "one of many");
        let len = scratch.bytes().len();
        shrank |= len < longest;
        longest = longest.max(len);
    }
    assert!(shrank, "never written anew");
}

#[test]
fn a_file_over_its_share_grows_again_when_there_is_room() {
    use kablo_screen::{Keeper, Screen};

    let scratch = Scratch::new("skip");
    // Eight others whose files take the whole total.
    let others = |len: u64| {
        for n in 2..10 {
            let dir = scratch.store.ensure(&id(&format!("p{n}"))).unwrap();
            let file = std::fs::File::create(dir.join(SCREEN)).unwrap();
            file.set_len(len).unwrap();
        }
    };
    others(TOTAL_LIMIT / 8);
    let share = usize::try_from(TOTAL_LIMIT / 9).unwrap();
    let mut screen = Screen::new(200, 6, 40_000);
    let mut keeper = Keeper::default();
    let mut file = ScreenFile::default();
    let mut write = |screen: &Screen| {
        let change = screen.keep(&mut keeper, SCREEN_LIMIT);
        file.update(&scratch.store, &id("p1"), screen.size(), &change, &keeper)
            .unwrap();
    };
    let row = format!("{}\r\n", "x".repeat(190));
    screen.feed(row.repeat(38_000).as_bytes());
    write(&screen);
    let taken = |lines: Vec<Vec<u8>>| lines.iter().map(|line| line.len() + 4).sum::<usize>();
    assert!(taken(scratch.lines()) <= share);
    for n in 0..50 {
        screen.feed(format!("{n}\r\n").as_bytes());
        write(&screen);
        assert!(taken(scratch.lines()) <= share);
    }
    assert_eq!(scratch.lines().last(), Some(&b"49\r\n".to_vec()));
    // The others are gone: the next whole write has all of the lines again.
    others(0);
    for _ in 0..12 {
        screen.feed(row.repeat(2_000).as_bytes());
        write(&screen);
    }
    assert!(taken(scratch.lines()) > share);
    assert!(taken(scratch.lines()) <= SCREEN_LIMIT);
}

#[test]
fn a_line_over_the_limit_does_not_take_the_file_past_it() {
    use kablo_screen::{Keeper, Screen};

    let scratch = Scratch::new("giant");
    let mut screen = Screen::new(120, 24, 100_000);
    let mut keeper = Keeper::default();
    let mut file = ScreenFile::default();
    let mut write = |screen: &Screen| {
        let change = screen.keep(&mut keeper, SCREEN_LIMIT);
        file.update(&scratch.store, &id("p1"), screen.size(), &change, &keeper)
            .unwrap();
    };
    screen.feed(b"before\r\n");
    write(&screen);
    screen.feed("y".repeat(SCREEN_LIMIT + SCREEN_LIMIT / 8).as_bytes());
    write(&screen);
    assert!(scratch.bytes().len() <= SCREEN_LIMIT + 100);
}

#[test]
fn a_program_comes_back_while_it_or_its_terminal_is_new_and_its_directory_is_there() {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let scratch = Scratch::new("comes-back");
    let p1 = id("p1");
    scratch.store.put_request(&p1, &record_of(42)).unwrap();
    let long_ago = SystemTime::now() - STALE - Duration::from_secs(60);
    let reported = |time: SystemTime, cwd: &str, cwd_said| resume::Record {
        pid: 1,
        started: 1,
        name: b"claude".to_vec(),
        argv: vec![b"claude".to_vec()],
        cwd: Some(cwd.into()),
        cwd_said,
        time: time.duration_since(UNIX_EPOCH).unwrap().as_secs(),
    };
    let age_the_terminal = |at: SystemTime| {
        let request = scratch.store.dir(&p1).unwrap().join(REQUEST);
        let file = std::fs::File::options().write(true).open(request).unwrap();
        file.set_modified(at).unwrap();
    };
    let comes_back = |record: &resume::Record| {
        scratch.store.put_resume(&p1, Some(record)).unwrap();
        scratch.store.comes_back(&p1).is_some()
    };

    // An old report of a terminal in use, and a new one of a terminal that was not written
    // for long.
    assert!(comes_back(&reported(long_ago, "/tmp", true)));
    age_the_terminal(long_ago);
    assert!(comes_back(&reported(SystemTime::now(), "/tmp", true)));
    assert!(!comes_back(&reported(long_ago, "/tmp", true)));

    // A directory the report named must be there; one the system said need not.
    age_the_terminal(SystemTime::now());
    assert!(!comes_back(&reported(
        SystemTime::now(),
        "/nowhere/at/all",
        true
    )));
    assert!(comes_back(&reported(
        SystemTime::now(),
        "/nowhere/at/all",
        false
    )));

    // Once.
    assert!(scratch.store.take_resume(&p1));
    assert!(!scratch.store.take_resume(&p1));
    assert!(scratch.store.comes_back(&p1).is_none());
}
