//! A profile field the loader refused is checked again when another edit
//! changes the draft, and passes to the draft once it is valid.

use super::*;
use crate::settings_dialog::profile_fields::ProfileText;

/// The id of the draft's profile row `name`.
fn row_of(app: &mut ClientApp, name: &str) -> RowId {
    let profiles = the_dialog(app).draft.profiles();
    let i = profiles.list().iter().position(|p| p.name == name);
    i.and_then(|i| profiles.id_at(i)).expect("the row")
}

/// Shell's page with `Notes` typed as its name, which the loader refuses.
fn shell_named_notes() -> ClientApp {
    let mut app = page_app(notes_settings(), "Shell");
    let out = type_into(&mut app, "Name", replace_with("Notes"));
    assert!(drawn(&out, "duplicate profile name \"Notes\""), "refused");
    assert!(the_dialog(&mut app).field_problem().is_some());
    app
}

/// Renames the draft's Notes to Work, as another edit would.
fn rename_notes(app: &mut ClientApp) {
    let id = row_of(app, "Notes");
    let mut p = profile(app, 1);
    p.name = "Work".into();
    assert!(the_dialog(app).draft.set_profile(id, p));
}

#[test]
fn another_edit_clears_the_message_and_the_text_reaches_the_draft() {
    let mut app = shell_named_notes();
    rename_notes(&mut app);
    let out = frame(&mut app);
    assert!(
        !drawn(&out, "duplicate profile name \"Notes\""),
        "no message"
    );
    assert_eq!(profile(&mut app, 0).name, "Notes");
    assert_eq!(names(&mut app), ["Notes", "Work", "Box"]);
    assert_eq!(the_dialog(&mut app).field_problem(), None);
    // It settles: more frames change nothing.
    let revision = the_dialog(&mut app).draft.revision();
    frame(&mut app);
    frame(&mut app);
    assert_eq!(the_dialog(&mut app).draft.revision(), revision);
    assert_eq!(names(&mut app), ["Notes", "Work", "Box"]);
}

#[test]
fn nothing_is_applied_while_the_tables_are_locked() {
    let mut app = profiles_app(notes_settings());
    let feed = app.feed_settings();
    let error = load_error(3, "profiles", "profiles is broken");
    feed.send(FileRead::Reload(Loaded::new(notes_settings(), vec![error])));
    app.reload_settings();
    // The reload rebuilt the rows, and the page is read-only, so the refused
    // text is set up through the fields.
    let d = the_dialog(&mut app);
    assert!(d.draft.lock().is_some(), "locked");
    let id = d.draft.profiles().id_at(0).expect("row");
    let candidate = d.draft.candidate();
    let text = ProfileText::Name;
    assert_eq!(
        d.profile_fields
            .edit(id, text, "Notes".into(), &candidate, 0),
        None
    );
    rename_notes(&mut app);
    frame(&mut app);
    frame(&mut app);
    assert_eq!(
        profile(&mut app, 0).name,
        "Shell",
        "not applied under a lock"
    );
    assert!(the_dialog(&mut app).field_problem().is_some());
}
