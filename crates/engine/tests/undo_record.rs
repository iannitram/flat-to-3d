//! Serialization and parsing tests for the unified `flat3d-journal 1` change journal (`#435`,
//! ruling 75).

use flat3d_inject::recipes::StoreKey;
use flat3d_inject::undo::{record_path, Journal, JournalEntry};
use std::path::{Path, PathBuf};

fn sample() -> Journal {
    let mut j = Journal::steam(2651280);
    j.set_launch_options("-novid", "flat3d-run %command% -novid");
    j.record_created_file(PathBuf::from("/g/a.dll"));
    j.record_created_file(PathBuf::from("/g/b.ini"));
    j.record_replaced_file(
        PathBuf::from("/g/d3d11.dll"),
        PathBuf::from("/g/d3d11.dll.flat3d-backup"),
    );
    j
}

const SAMPLE_TEXT: &str = "flat3d-journal 1\nkey\tsteam:2651280\n\
launch-options\t-novid\tflat3d-run %command% -novid\n\
created-file\t/g/a.dll\ncreated-file\t/g/b.ini\n\
replaced-file\t/g/d3d11.dll\t/g/d3d11.dll.flat3d-backup\n";

#[test]
fn a_journal_writes_exact_wire_text() {
    assert_eq!(sample().to_text(), SAMPLE_TEXT);
}

#[test]
fn that_text_reads_back_to_the_same_journal() {
    assert_eq!(Journal::from_text(SAMPLE_TEXT), Ok(sample()));
}

#[test]
fn an_empty_journal_round_trips() {
    let j = Journal::steam(7);
    assert_eq!(j.to_text(), "flat3d-journal 1\nkey\tsteam:7\n");
    assert_eq!(Journal::from_text(&j.to_text()), Ok(j));
}

#[test]
fn tabs_newlines_carriage_returns_and_backslashes_survive() {
    let mut j = Journal::steam(2651280);
    j.set_launch_options("a\tb\nc\r\\d", "flat3d-run %command%");
    j.entries.push(JournalEntry::CreatedFile(PathBuf::from(
        "/g/we\tird\nname\\x",
    )));
    let text = j.to_text();
    assert!(text.contains("launch-options\ta\\tb\\nc\\r\\\\d\tflat3d-run %command%\n"));
    assert_eq!(Journal::from_text(&text), Ok(j));
}

#[test]
fn wrong_or_legacy_undo_headers_are_rejected() {
    assert_eq!(
        Journal::from_text("hello\n"),
        Err("not a change journal".to_string())
    );
    assert_eq!(
        Journal::from_text(""),
        Err("not a change journal".to_string())
    );
    assert_eq!(
        Journal::from_text("flat3d-undo 1\nappid\t2651280\nlaunch-options\t-novid\n"),
        Err("not a change journal".to_string())
    );
}

#[test]
fn a_missing_or_bad_store_key_is_an_error() {
    let missing = "flat3d-journal 1\ncreated-file\t/g/a.dll\n";
    assert_eq!(Journal::from_text(missing), Err("missing key".to_string()));
    let bad = "flat3d-journal 1\nkey\tsteam:abc\n";
    assert_eq!(Journal::from_text(bad), Err("bad store key".to_string()));
}

#[test]
fn unknown_lines_and_malformed_entry_lines_are_errors() {
    let unknown = "flat3d-journal 1\nkey\tsteam:1\nwhat\tx\n";
    assert_eq!(
        Journal::from_text(unknown),
        Err("unknown line: what".to_string())
    );
    let short = "flat3d-journal 1\nkey\tsteam:1\nreplaced-file\t/only-one\n";
    assert_eq!(
        Journal::from_text(short),
        Err("bad replaced-file line".to_string())
    );
}

#[test]
fn blank_lines_are_ignored() {
    let text = "flat3d-journal 1\n\nkey\tsteam:7\n\n";
    assert_eq!(Journal::from_text(text).unwrap().key, StoreKey::Steam(7));
}

#[test]
fn the_journal_lives_at_undo_slash_appid_txt() {
    let p = record_path(Path::new("/opt/user-home/.local/share/flat3d"), 2651280);
    assert_eq!(
        p,
        PathBuf::from("/opt/user-home/.local/share/flat3d/undo/2651280.txt")
    );
}
