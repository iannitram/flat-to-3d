//! Pure reversal-plan tests for [`flat3d_inject::undo::undo_actions`] over [`Journal`].

use flat3d_inject::undo::{undo_actions, Journal, UndoAction};
use std::path::PathBuf;

fn journal() -> Journal {
    let mut j = Journal::steam(2651280);
    j.set_launch_options("-novid", "flat3d-run %command% -novid");
    j.record_replaced_file(PathBuf::from("/g/x.dll"), PathBuf::from("/g/x.dll.bak"));
    j.record_replaced_file(PathBuf::from("/g/y.dll"), PathBuf::from("/g/y.dll.bak"));
    j.record_created_file(PathBuf::from("/g/a.dll"));
    j.record_created_file(PathBuf::from("/g/b.ini"));
    j
}

#[test]
fn created_files_reverse_newest_first() {
    let got = undo_actions(&journal());
    assert_eq!(got[0], UndoAction::RemoveFile(PathBuf::from("/g/b.ini")));
    assert_eq!(got[1], UndoAction::RemoveFile(PathBuf::from("/g/a.dll")));
}

#[test]
fn replaced_files_are_restored_from_their_backups_newest_first() {
    let got = undo_actions(&journal());
    assert_eq!(
        got[2],
        UndoAction::RestoreFile {
            backup: PathBuf::from("/g/y.dll.bak"),
            path: PathBuf::from("/g/y.dll")
        }
    );
    assert_eq!(
        got[3],
        UndoAction::RestoreFile {
            backup: PathBuf::from("/g/x.dll.bak"),
            path: PathBuf::from("/g/x.dll")
        }
    );
}

#[test]
fn earlier_launch_options_are_reversed_last() {
    let got = undo_actions(&journal());
    assert_eq!(got.len(), 5);
    assert_eq!(got[4], UndoAction::SetLaunchOptions("-novid".to_string()));
}

#[test]
fn an_empty_journal_produces_no_actions() {
    let j = Journal::steam(1);
    assert!(undo_actions(&j).is_empty());
}

#[test]
fn the_journal_itself_is_not_changed() {
    let j = journal();
    let before = j.clone();
    let _ = undo_actions(&j);
    assert_eq!(j, before);
}
