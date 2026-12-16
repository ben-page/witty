//! The profile draft: ids, was and now, names, dots, the Save edit, and the
//! shortcut texts.

use jetty_config::{ProfileWrite, SettingValue, Settings};

use super::test_support::{base_list, named};
use super::*;
use crate::settings_dialog::list_op::ListOp;

fn draft() -> ProfilesDraft {
    ProfilesDraft::new(&base_list())
}

fn names(d: &ProfilesDraft) -> Vec<&str> {
    d.list().iter().map(|p| p.name.as_str()).collect()
}

/// The id of the row at `i`; it must exist.
fn id(d: &ProfilesDraft, i: usize) -> RowId {
    d.id_at(i).expect("a row")
}

/// The row at `i` with `edit` applied, set in the draft.
fn change(d: &mut ProfilesDraft, i: usize, edit: impl FnOnce(&mut Profile)) -> bool {
    let mut p = d.list()[i].clone();
    edit(&mut p);
    d.set(id(d, i), p)
}

#[test]
fn a_new_draft_is_clean_and_writes_nothing() {
    let d = draft();
    assert_eq!(d.list(), base_list().as_slice());
    assert!(!d.is_dirty());
    assert_eq!(d.edit(), None);
    assert!((0..3).all(|i| !d.is_marked(i)));
    assert_eq!(d.notes(), [] as [String; 0]);
    for i in 0..3 {
        assert_eq!(d.index_of(id(&d, i)), Some(i));
        assert_eq!(d.was(id(&d, i)), Some(&base_list()[i]));
    }
    assert_eq!(d.id_at(3), None);
}

#[test]
fn editing_then_reverting_is_clean() {
    let mut d = draft();
    assert!(change(&mut d, 1, |p| p.name = "Work".into()));
    assert!(d.is_dirty());
    assert!(change(&mut d, 1, |p| p.name = "Notes".into()));
    assert!(!change(&mut d, 1, |_| {}), "no change");
    assert!(d.move_row(ListOp::Up(2)));
    assert!(d.is_dirty());
    assert!(d.move_row(ListOp::Down(1)));
    assert!(!d.is_dirty());
    assert_eq!(d.edit(), None);
}

#[test]
fn edit_carries_was_and_now() {
    let mut d = draft();
    let b = base_list();
    assert!(change(&mut d, 1, |p| p.icon = Some("N".into())));
    let notes = d.list()[1].clone();
    let box_id = id(&d, 2);
    assert!(d.move_row(ListOp::Remove(2)));
    assert_eq!(d.index_of(box_id), None, "the removed row's id is gone");
    let edit = d.edit().expect("an edit");
    assert_eq!(edit.key, "profiles");
    assert_eq!(
        edit.value,
        Some(SettingValue::Profiles(vec![
            ProfileWrite::new(Some(b[0].clone()), b[0].clone()),
            ProfileWrite::new(Some(b[1].clone()), notes),
        ]))
    );
}

#[test]
fn add_and_duplicate_names() {
    let mut d = draft();
    let first = d.add();
    let second = d.add();
    assert_eq!(names(&d)[3..], ["New profile", "New profile 2"]);
    assert_eq!(d.index_of(first), Some(3));
    assert_eq!(d.index_of(second), Some(4));
    assert_eq!(d.was(first), None, "a new row was never in the file");
    let notes = id(&d, 1);
    let copy = d.duplicate(notes).expect("a copy");
    assert_eq!(d.index_of(copy), Some(2), "below the original");
    let p = &d.list()[2];
    assert_eq!(p.name, "Notes copy");
    assert_eq!(p.command, base_list()[1].command);
    assert_eq!(p.shortcut, None, "two profiles cannot share one");
    assert_eq!(d.was(copy), None);
    let again = d.duplicate(notes).expect("a second copy");
    assert_eq!(d.list()[d.index_of(again).unwrap()].name, "Notes copy 2");
    // A name at the longest the loader takes: the copy is cut to fit.
    let long = "n".repeat(64);
    let mut d = ProfilesDraft::new(&[named(&long)]);
    let a = d.duplicate(id(&d, 0)).unwrap();
    let b = d.duplicate(id(&d, 0)).unwrap();
    let a = &d.list()[d.index_of(a).unwrap()].name;
    let b = &d.list()[d.index_of(b).unwrap()].name;
    assert_eq!(a.chars().count(), 64);
    assert_eq!(b.chars().count(), 64);
    assert!(a != &long && b != &long && a != b, "{a} {b}");
    assert!(d.duplicate(RowId(999)).is_none(), "no such row");
}

#[test]
fn the_last_profile_cannot_be_removed() {
    let mut d = draft();
    assert!(d.move_row(ListOp::Remove(0)));
    assert!(d.move_row(ListOp::Remove(0)));
    assert_eq!(names(&d), ["Box"]);
    assert!(!d.move_row(ListOp::Remove(0)), "a list needs one profile");
    assert_eq!(names(&d), ["Box"]);
}

#[test]
fn dots_mark_new_edited_and_moved_rows() {
    let mut d = draft();
    assert!(d.move_row(ListOp::Down(0)));
    assert_eq!(names(&d), ["Notes", "Shell", "Box"]);
    assert!(d.is_marked(0) && d.is_marked(1));
    assert!(!d.is_marked(2));
    assert!(change(&mut d, 2, |p| p.icon = Some("B".into())));
    assert!(d.is_marked(2), "edited");
    d.add();
    assert!(d.is_marked(3), "new");
    assert!(!d.is_marked(4), "no row");
}

#[test]
fn a_change_to_the_list_clears_the_notes_and_a_field_edit_does_not() {
    let note = || vec!["a note".to_owned()];
    // A field's edit is a key press on a profile's page: the notes above
    // the fields stay, so nothing moves.
    let mut d = draft();
    d.notes = note();
    assert!(change(&mut d, 0, |p| p.icon = Some("S".into())));
    assert_eq!(d.notes(), note());
    let id = d.id_at(0).expect("a row");
    for list_change in [
        |d: &mut ProfilesDraft, _| assert!(d.move_row(ListOp::Down(0))),
        |d: &mut ProfilesDraft, _| {
            d.add();
        },
        |d: &mut ProfilesDraft, id| assert!(d.duplicate(id).is_some()),
    ] {
        let mut d = draft();
        d.notes = note();
        list_change(&mut d, id);
        assert_eq!(d.notes(), [] as [String; 0]);
    }
}

#[test]
fn a_profile_s_notes_are_its_own() {
    let mut d = draft();
    for i in [0, 2] {
        assert!(change(&mut d, i, |p| p.icon = Some("x".into())));
    }
    // Undo both edits: each note is about its own row.
    let shell = d.id_at(0).expect("Shell's row");
    let boxed = d.id_at(2).expect("Box's row");
    assert!(d.undo(0).is_some() && d.undo(2).is_some());
    let on = |id| d.notes_on(id).collect::<Vec<_>>();
    assert_eq!(
        on(shell),
        ["config.toml changed \"Shell\"; your changes to it were undone."]
    );
    assert_eq!(
        on(boxed),
        ["config.toml changed \"Box\"; your changes to it were undone."]
    );
    assert_eq!(d.notes().len(), 2, "the list shows both");
    // A lock's notes go to the file's rows of those names.
    assert!(change(&mut d, 0, |p| p.icon = Some("x".into())));
    d.undo_all(&base_list(), |name| format!("locked {name}"));
    let notes = d.id_at(1).expect("Notes' row");
    assert_eq!(d.notes_on(notes).count(), 0, "Notes was not the user's");
    let shell = d.id_at(0).expect("Shell's row");
    assert_eq!(d.notes_on(shell).collect::<Vec<_>>(), ["locked Shell"]);
}

/// What each profile's row in `s` shows as its shortcut.
fn shortcut_texts(s: &Settings) -> Vec<String> {
    shortcuts_shown(s).into_iter().map(|(_, t)| t).collect()
}

#[test]
fn shortcut_texts_follow_place_and_actions() {
    let mut s = Settings::default();
    s.profiles = base_list();
    assert_eq!(
        shortcut_texts(&s),
        [
            "Automatic (Ctrl+Shift+1)",
            "Ctrl+Shift+K",
            "Automatic (Ctrl+Shift+3)"
        ]
    );
    s.keys
        .0
        .insert("find".to_owned(), "ctrl+shift+1".to_owned());
    assert_eq!(shortcut_texts(&s)[0], "Automatic (none free)");
    let mut ten = Settings::default();
    ten.profiles = (1..=10).map(|n| named(&format!("P{n}"))).collect();
    let texts = shortcut_texts(&ten);
    assert_eq!(texts[8], "Automatic (Ctrl+Shift+9)");
    assert_eq!(texts[9], "Automatic (none free)");
}
