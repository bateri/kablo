//! The examples and the "Invalid reports" table of the protocol (rev 0.6): their token, their
//! time and their macs are what an implementation is told to test with.

use super::*;

const TOKEN: &str = "dummy-token-replace-me";
const NOW: u64 = 1_795_543_200;

fn token() -> Token {
    Token::from_bytes(TOKEN.as_bytes()).unwrap()
}

/// `body` with the `mac` the token gives it.
fn signed(body: &str) -> Vec<u8> {
    let mac = sha256::hex(&sha256::sum(format!("{body}:{TOKEN}").as_bytes()));
    format!("{body}:mac={mac}").into_bytes()
}

fn at(body: &str) -> Verdict {
    read(&signed(body), &token(), NOW)
}

fn set(pid: u32, argv: &[&str], cwd: Option<&str>) -> Verdict {
    Verdict::Accepted(Report {
        pid,
        time: NOW,
        ask: Ask::Set {
            argv: argv.iter().map(|arg| arg.as_bytes().to_vec()).collect(),
            cwd: cwd.map(|cwd| cwd.as_bytes().to_vec()),
        },
    })
}

#[test]
fn the_protocols_valid_reports_say_what_it_says_they_say() {
    let cases: [(&str, Verdict); 4] = [
        (
            "pid=74877:time=1795543200:argv=bnZpbQ==,LVM=,L2hvbWUvdXNlci8ubG9jYWwvc3RhdGUvbnZpbS9zZXNzaW9ucy84ZjJjMWQudmlt:mac=9dbb99bfb856749a87563839d7ce9062818d78cf25909db93f309e0cd3b1909b",
            set(
                74877,
                &[
                    "nvim",
                    "-S",
                    "/home/user/.local/state/nvim/sessions/8f2c1d.vim",
                ],
                None,
            ),
        ),
        (
            "pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93",
            Verdict::Accepted(Report {
                pid: 74877,
                time: NOW,
                ask: Ask::Clear,
            }),
        ),
        (
            "pid=74877:time=1795543200:argv=bGF6eWdpdA==:cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA==:mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1",
            set(74877, &["lazygit"], Some("/home/user/src/project")),
        ),
        (
            "pid=90412:time=1795543200:argv=cmVzdW1lLXdyYXA=,c3No,ZGV2Ym94:mac=e76149d0ba54a83570ffab0583867dacdfa23928ba9d18604f0badea88b62b65",
            set(90412, &["resume-wrap", "ssh", "devbox"], None),
        ),
    ];
    for (body, verdict) in cases {
        assert_eq!(read(body.as_bytes(), &token(), NOW), verdict, "{body}");
    }
}

#[test]
fn every_row_of_the_protocols_invalid_reports_does_what_the_row_says() {
    let zeros = "0".repeat(64);
    let good = "pid=74877:time=1795543200:argv=bnZpbQ==";
    let mac_first = {
        let whole = String::from_utf8(signed(good)).unwrap();
        let (body, mac) = whole.rsplit_once(":mac=").unwrap();
        format!("mac={mac}:{body}")
    };
    // Ignored: no effect at all.
    for body in [format!("{good}:mac={zeros}"), good.to_owned(), mac_first] {
        assert_eq!(
            read(body.as_bytes(), &token(), NOW),
            Verdict::Ignored,
            "{body}"
        );
    }
    for body in [
        "pid=74877:time=1000000000:argv=bnZpbQ==",
        "pid=74877:argv=bnZpbQ==",
    ] {
        assert_eq!(at(body), Verdict::Ignored, "{body}");
    }
    // Rejected: the owner's record goes.
    for body in [
        "pid=74877:time=1795543200:argv=Li9ydW4uc2g=",
        "pid=74877:time=1795543200:argv=bnZpbQ==:clear=1",
        "pid=74877:time=1795543200:argv=bnZpbQ==:cwd=cHJvamVjdA==",
        "pid=74877:time=1795543200:argv=bnZpbQ==:need=later",
    ] {
        assert_eq!(
            at(body),
            Verdict::Rejected(Some(74877), 1_795_543_200),
            "{body}"
        );
    }
}

#[test]
fn the_time_has_a_window_on_both_sides() {
    let report = |time: u64| at(&format!("pid=7:time={time}:clear=1"));
    for near in [NOW - 60, NOW, NOW + 60] {
        assert_eq!(
            report(near),
            Verdict::Accepted(Report {
                pid: 7,
                time: near,
                ask: Ask::Clear
            })
        );
    }
    for far in [NOW - 61, NOW + 61, u64::MAX] {
        assert_eq!(report(far), Verdict::Ignored, "{far}");
    }
    for time in [
        "0",
        "01795543200",
        "1795543200a",
        "-1",
        "99999999999999999999999",
    ] {
        assert_eq!(
            at(&format!("pid=7:time={time}:clear=1")),
            Verdict::Ignored,
            "{time}"
        );
    }
}

#[test]
fn the_body_is_read_strictly_once_it_is_verified() {
    let rejected = |body: &str, owner: Option<u32>| {
        assert_eq!(at(body), Verdict::Rejected(owner, 1_795_543_200), "{body}");
    };
    let head = "pid=7:time=1795543200";
    // A pair that is malformed, a key that repeats, a value that does not fit.
    for rest in [
        ":clear",
        ":=x",
        ":Clear=1",
        ":clear=1:clear=1",
        ":clear=1:time=1795543200",
        ":clear=1:mac=00",
        ":clear=2",
        ":clear=1:note=a b",
        ":argv=bnZpbQ==:cwd=",
        ":argv=",
        ":argv=,bnZpbQ==",
        // Padding that is not right, bytes that are not base64 and are not text.
        ":argv=bnZpbQ=",
        ":argv=bnZpbQ===",
        ":argv=bnZpbQ==,A",
        ":argv=//8=",
        // A control character: a newline, and one of the second block (U+0085).
        ":argv=bnZpbQ==,Cg==",
        ":argv=bnZpbQ==,woU=",
        // A bare name cannot start with `-`; a name with a slash must be absolute.
        ":argv=LXg=",
        ":argv=YS9i",
        ":argv=bnZpbQ==:need=",
        ":argv=bnZpbQ==:need=argv,later",
        "",
    ] {
        rejected(&format!("{head}{rest}"), Some(7));
    }
    // A report with no usable pid has no owner.
    for body in [
        "time=1795543200:clear=1",
        "pid=0:time=1795543200:clear=1",
        "pid=07:time=1795543200:clear=1",
        "pid=4294967296:time=1795543200:clear=1",
    ] {
        rejected(body, None);
    }
    // What is allowed: an unknown key, a key named in `need`, an element with no padding, an
    // empty element after the first, an absolute program.
    assert_eq!(
        at(&format!("{head}:later=1:argv=bnZpbQ,,LVM=:need=argv,cwd")),
        set(7, &["nvim", "", "-S"], None)
    );
    assert_eq!(
        at(&format!("{head}:argv=L2Jpbi9zaA==")),
        set(7, &["/bin/sh"], None)
    );
}

#[test]
fn a_command_of_the_most_arguments_is_taken_and_one_more_is_not() {
    let element = "eA==";
    let report = |n: usize| {
        at(&format!(
            "pid=7:time=1795543200:argv={}",
            vec![element; n].join(",")
        ))
    };
    assert!(matches!(report(64), Verdict::Accepted(_)));
    assert!(matches!(report(256), Verdict::Accepted(_)));
    assert_eq!(report(257), Verdict::Rejected(Some(7), 1_795_543_200));
}

#[test]
fn what_cannot_be_checked_is_ignored() {
    // A question, a short body, a mac that is not lowercase hex, another token's mac.
    for body in ["?", "", "pid=7:time=1795543200:clear=1:mac=ab"] {
        assert_eq!(read(body.as_bytes(), &token(), NOW), Verdict::Ignored);
    }
    let shouted = String::from_utf8(signed("pid=7:time=1795543200:clear=1"))
        .unwrap()
        .to_uppercase()
        .replace("PID=", "pid=")
        .replace("TIME=", "time=")
        .replace("CLEAR=", "clear=")
        .replace("MAC=", "mac=");
    assert_eq!(read(shouted.as_bytes(), &token(), NOW), Verdict::Ignored);
    let other = Token::from_bytes(b"another-token-of-22-chars").unwrap();
    assert_eq!(
        read(&signed("pid=7:time=1795543200:clear=1"), &other, NOW),
        Verdict::Ignored
    );
}

#[test]
fn a_new_token_is_43_url_safe_characters_and_is_never_printed() {
    let (a, b) = (Token::new().unwrap(), Token::new().unwrap());
    assert_eq!(a.as_str().len(), 43);
    assert_ne!(a, b);
    assert_eq!(Token::from_bytes(a.as_str().as_bytes()), Some(a.clone()));
    assert!(!format!("{a:?}").contains(a.as_str()));
    assert_eq!(Token::from_bytes(b"too-short"), None);
    assert_eq!(Token::from_bytes(&[b'a'; 65]), None);
    assert_eq!(Token::from_bytes(b"spaces are not allowed!!"), None);
}

#[test]
fn a_record_is_read_as_it_was_written_and_a_newer_one_is_told_apart() {
    let record = Record {
        pid: 7,
        started: 1_795_000_000,
        name: b"nvim".to_vec(),
        argv: vec![b"nvim".to_vec(), Vec::new(), b"a b".to_vec()],
        cwd: Some(b"/tmp".to_vec()),
        cwd_said: true,
        time: NOW,
    };
    let bytes = record.to_bytes();
    assert_eq!(Record::from_bytes(&bytes), Ok(record.clone()));
    let without = Record {
        cwd: None,
        cwd_said: false,
        ..record
    };
    assert_eq!(Record::from_bytes(&without.to_bytes()), Ok(without));

    let mut newer = bytes.clone();
    newer[4] = 2;
    assert_eq!(Record::from_bytes(&newer), Err(true));
    assert_eq!(Record::from_bytes(b"KBKS\x01"), Err(false));
    assert_eq!(Record::from_bytes(&bytes[..bytes.len() - 1]), Err(false));
    assert_eq!(Record::from_bytes(b"KBKP\x01"), Err(false));
}

#[test]
fn start_times_a_second_apart_are_one_process() {
    assert!(same_start(100, 101) && same_start(101, 100) && same_start(100, 102));
    assert!(!same_start(100, 103));
}
