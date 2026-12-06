//! What `make dist` builds is what clients are told to ask for: the targets
//! and the file names in the Makefile are the ones `kablo_proto::install`
//! answers with. They are written twice (a Makefile cannot call Rust), so this
//! is the one place that notices when they stop agreeing.

// Test support: a failure here is a failed test.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use kablo_proto::install::{self, Target};

const MAKEFILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Makefile");

/// The words a Makefile variable is set to, from its single `NAME = words` line.
fn variable<'a>(makefile: &'a str, name: &str) -> &'a str {
    let mut lines = makefile
        .lines()
        .filter_map(|line| line.strip_prefix(name))
        .filter_map(|rest| rest.trim_start().strip_prefix('='));
    let value = lines.next().unwrap_or_else(|| panic!("{name} is not set"));
    assert!(lines.next().is_none(), "{name} is set twice");
    value.trim()
}

#[test]
fn dist_builds_the_targets_clients_ask_for_in_the_order_they_are_listed() {
    let makefile = std::fs::read_to_string(MAKEFILE).unwrap();
    let words = |name| -> Vec<String> {
        variable(&makefile, name)
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    };
    let mut built = words("DIST_LINUX_TARGETS");
    built.extend(words("DIST_MACOS_TARGETS"));
    let known: Vec<&str> = Target::ALL.iter().map(|t| t.triple()).collect();
    assert_eq!(built, known);
}

/// A release's binaries are built on GitHub by `.github/workflows/dist.yml`, a
/// runner for each Linux target and one for both macOS ones: its matrix names
/// the targets `make dist` builds, each once, and its Rust is the Makefile's
/// (the workflow reads `DIST_CI_RUST`, so the line has to be there).
#[test]
fn the_release_workflow_builds_the_targets_dist_builds() {
    let makefile = std::fs::read_to_string(MAKEFILE).unwrap();
    let root = std::path::Path::new(MAKEFILE).parent().unwrap();
    let workflow = std::fs::read_to_string(root.join(".github/workflows/dist.yml")).unwrap();
    let mut built: Vec<&str> = variable(&makefile, "DIST_LINUX_TARGETS")
        .split_whitespace()
        .chain(variable(&makefile, "DIST_MACOS_TARGETS").split_whitespace())
        .collect();
    let mut runners: Vec<&str> = workflow
        .lines()
        .filter_map(|line| line.trim().strip_prefix("release_targets:"))
        .flat_map(str::split_whitespace)
        .collect();
    built.sort_unstable();
    runners.sort_unstable();
    assert_eq!(runners, built);
    let rust = variable(&makefile, "DIST_CI_RUST");
    assert!(
        rust.split('.').count() == 3 && rust.split('.').all(|n| n.parse::<u32>().is_ok()),
        "DIST_CI_RUST is an exact Rust version, not {rust:?}"
    );
}

#[test]
fn dist_names_a_binary_as_the_release_does() {
    let makefile = std::fs::read_to_string(MAKEFILE).unwrap();
    let pattern = variable(&makefile, "DIST_NAME");
    assert_eq!(pattern.matches('%').count(), 1, "{pattern}");
    // A release is named by its version, a development build by that and the commit.
    for version in [
        "0.1.0",
        "0.2.0-dev+d06c0186ff39",
        "0.2.0-dev+d06c0186ff39.dirty-943bb6dd",
    ] {
        let pattern = pattern.replace("$(DIST_ID)", version);
        for target in Target::ALL {
            assert_eq!(
                pattern.replace('%', target.triple()),
                install::artifact_name(version, target).unwrap()
            );
        }
        assert!(install::install_path(version).is_ok(), "{version}");
    }
    assert_eq!(
        variable(&makefile, "DIST_ID"),
        "$(DIST_VERSION)$(DIST_SUFFIX)"
    );
    assert_eq!(variable(&makefile, "DIST_SUMS"), install::CHECKSUMS);
}

/// The name a development build is given is a version a server may keep a directory for,
/// whatever state the tree is in: the suffix the script prints is what `make dist` appends.
#[test]
fn the_suffix_of_a_development_build_is_a_version_a_server_keeps() {
    let root = std::path::Path::new(MAKEFILE).parent().unwrap();
    let output = std::process::Command::new("sh")
        .arg("tools/dev-suffix.sh")
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let suffix = text.trim_end_matches('\n');
    assert!(!text.is_empty() && text.ends_with('\n') && text.matches('\n').count() == 1);
    let rest = suffix.strip_prefix("-dev+").expect(suffix);
    let (commit, dirt) = match rest.split_once(".dirty-") {
        Some((commit, digest)) => (commit, Some(digest)),
        None => (rest, None),
    };
    let hex =
        |text: &str, len: usize| text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit());
    assert!(
        (hex(commit, 12) && dirt.is_none_or(|digest| hex(digest, 8)))
            || (commit == "unversioned" && dirt.is_none()),
        "{suffix}"
    );
    let version = format!("0.2.0{suffix}");
    assert_eq!(
        install::install_dir(&version).unwrap(),
        format!(".local/share/bateri/kablo/{version}")
    );
}

/// The licenses a release carries next to the binaries are files of the
/// repository, and the notice in it is the whole one: the Apache text of the
/// one crate with no MIT option, and musl's own COPYRIGHT for the static
/// Linux binaries. (That it is *current* is `make dist`'s check: it needs
/// cargo's graph, a test would only read the file it was handed.)
#[test]
fn dist_ships_the_licenses_and_the_notice_is_whole() {
    let makefile = std::fs::read_to_string(MAKEFILE).unwrap();
    let root = std::path::Path::new(MAKEFILE).parent().unwrap();
    let notices = variable(&makefile, "NOTICES");
    let shipped: Vec<String> = variable(&makefile, "DIST_LICENSES")
        .split_whitespace()
        .map(|name| name.replace("$(NOTICES)", notices))
        .collect();
    assert_eq!(shipped, ["LICENSE", notices]);
    for name in &shipped {
        let text = std::fs::read_to_string(root.join(name)).unwrap();
        assert!(!text.trim().is_empty(), "{name} is empty");
    }

    let notice = std::fs::read_to_string(root.join(notices)).unwrap();
    for needed in [
        "alacritty_terminal",
        "Apache License",
        "Version 2.0, January 2004",
        "Copyright (c) The Rust Project Contributors",
        "musl as a whole is licensed under the following standard MIT license",
    ] {
        assert!(notice.contains(needed), "the notice lacks '{needed}'");
    }
}

/// The script that writes the notice asks cargo about each target's graph, so
/// it names the targets itself (a script cannot read a Makefile variable
/// without a second way of passing it). The two lists are one list.
#[test]
fn the_notice_is_made_for_the_targets_dist_builds() {
    let makefile = std::fs::read_to_string(MAKEFILE).unwrap();
    let root = std::path::Path::new(MAKEFILE).parent().unwrap();
    let mut built: Vec<String> = Vec::new();
    for name in ["DIST_LINUX_TARGETS", "DIST_MACOS_TARGETS"] {
        built.extend(
            variable(&makefile, name)
                .split_whitespace()
                .map(str::to_owned),
        );
    }

    let script = std::fs::read_to_string(root.join("tools/third_party_notices.py")).unwrap();
    let list = script
        .split("TARGETS = [")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("the script has no TARGETS list");
    let named: Vec<String> = list
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    assert_eq!(named, built);
}

/// The notice carries musl's own COPYRIGHT, the file of the musl release the
/// Rust toolchain links into the Linux binaries. A new toolchain may link
/// another one, so moving the build image to another Rust version has to come
/// with a look at that file (the script's header says where to look).
#[test]
fn the_musl_copyright_is_of_the_toolchain_the_image_carries() {
    let root = std::path::Path::new(MAKEFILE).parent().unwrap();
    let dockerfile = std::fs::read_to_string(root.join("tools/linux/Dockerfile")).unwrap();
    let image = dockerfile
        .lines()
        .find_map(|line| line.strip_prefix("FROM rust:"))
        .and_then(|rest| rest.split('-').next())
        .expect("the Dockerfile has no FROM rust:<version> line");

    let script = std::fs::read_to_string(root.join("tools/third_party_notices.py")).unwrap();
    let noted = script
        .lines()
        .find_map(|line| line.strip_prefix("MUSL_FOR_RUST = \""))
        .and_then(|rest| rest.split('"').next())
        .expect("the script has no MUSL_FOR_RUST");
    assert_eq!(
        noted, image,
        "the build image moved to Rust {image}: check that tools/licenses/musl-COPYRIGHT is still \
         the file of the musl that toolchain links (see the header of tools/third_party_notices.py), \
         then set MUSL_FOR_RUST there"
    );
}
