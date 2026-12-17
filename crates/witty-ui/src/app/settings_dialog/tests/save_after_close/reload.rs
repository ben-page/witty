//! A reload, or a newer dialog, that came while a Save was pending and the dialog
//! that saved has gone.

use super::*;

/// The file after an outside edit: the default settings with scrolling tabs.
pub(super) fn edited_file() -> Settings {
    let mut s = Settings::default();
    s.tabs.style = TabStyle::Scroll;
    s
}

#[test]
fn a_failed_save_after_the_dialog_closed_keeps_a_reload_applied_meanwhile() {
    // #337: a reload applies while the Save is pending with its dialog
    // gone; the Save then fails. The window stays on the file as it is
    // now, not the settings from before the Save.
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str(SAVED_SCHEME.into()),
    );
    app.preview_settings();
    let tx = pending_save(&mut app);
    cancel_saving(&mut app);
    app.reload_file(edited_file());
    settings_frame(&mut app);
    assert_eq!(
        app.settings.tab_style(),
        TabStyle::Scroll,
        "the reload applied"
    );
    tx.send(failed(write_error(), edited_file()));
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert_eq!(
        notice_text(&app),
        Some(format!("Settings not saved: {}", write_error()))
    );
    assert_eq!(*app.settings.get(), edited_file(), "the file as it is now");
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
}

#[test]
fn a_stopped_writer_keeps_a_reload_applied_while_its_save_was_pending() {
    // #451: a writer that stops before answering leaves no file read to
    // apply, but a reload applied while the Save was pending already shows
    // the file: nothing is put back over it.
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str(SAVED_SCHEME.into()),
    );
    app.preview_settings();
    let _tx = pending_save(&mut app);
    cancel_saving(&mut app);
    app.reload_file(edited_file());
    settings_frame(&mut app);
    assert_eq!(
        app.settings.tab_style(),
        TabStyle::Scroll,
        "the reload applied"
    );
    hang_up(&mut app);
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert_eq!(
        notice_text(&app).as_deref(),
        Some(super::super::save::WRITER_STOPPED)
    );
    assert_eq!(*app.settings.get(), edited_file(), "the file as it is now");
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll, "the reload's");
}

/// A Save of [`SAVED_SCHEME`] pending with its dialog gone, then a menu's
/// tab choice: returns the settings from before the Save.
fn save_then_choose_a_tab_style(app: &mut ClientApp) -> Settings {
    open(app);
    set(app, "colors.scheme", SettingValue::Str(SAVED_SCHEME.into()));
    app.preview_settings();
    let base = the_dialog(app).draft.base().clone();
    assert_eq!(base.tabs.style, TabStyle::Wrap);
    pending_save(app);
    cancel_saving(app);
    app.set_tab_style(TabStyle::Scroll);
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
    base
}

#[test]
fn a_stopped_writer_keeps_a_menu_choice_made_while_its_save_was_pending() {
    // #451: only the Save's own keys go back to the base's values; a menu
    // choice made since is the window's and stays.
    let mut app = ClientApp::for_test();
    let base = save_then_choose_a_tab_style(&mut app);
    hang_up(&mut app);
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert_eq!(
        notice_text(&app).as_deref(),
        Some(super::super::save::WRITER_STOPPED)
    );
    assert_eq!(
        app.settings.get().colors,
        base.colors,
        "the Save's scheme goes back"
    );
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll, "the menu's");
    let mut expected = base;
    expected.tabs.style = TabStyle::Scroll;
    assert_eq!(*app.settings.get(), expected, "nothing else changes");
}

#[test]
fn a_stopped_writer_rebases_a_newer_dialog_onto_what_it_puts_back() {
    // A newer dialog is open, with an edit of its own previewing, when the
    // writer stops: its base becomes the settings put back (the Save's key
    // at the base's value, the menu's choice kept), and its preview shows
    // over them.
    let mut app = ClientApp::for_test();
    let base = save_then_choose_a_tab_style(&mut app);
    open(&mut app);
    set(&mut app, "cursor.style", SettingValue::Str("beam".into()));
    app.preview_settings();
    hang_up(&mut app);
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert_eq!(
        notice_text(&app).as_deref(),
        Some(super::super::save::WRITER_STOPPED)
    );
    assert!(app.dialog.is_open(), "the newer dialog stays");
    let mut restored = base;
    restored.tabs.style = TabStyle::Scroll;
    let d = the_dialog(&mut app);
    assert_eq!(d.error, None, "it did not save");
    assert_eq!(d.draft.base(), &restored, "rebased onto what is put back");
    assert!(d.draft.is_dirty(), "keeps its edit");
    let mut previewed = restored;
    previewed.cursor.style = witty_config::CursorStyle::Beam;
    assert_eq!(*app.settings.get(), previewed, "its preview over them");
}

#[test]
fn a_failed_save_after_the_dialog_closed_keeps_a_zoom_made_since() {
    // The dialog opened over a window zoomed to 20 and previewed 16; Save
    // was pressed at 16.
    let start = |app: &mut ClientApp| {
        app.set_font_px(20.0);
        open(app);
        set(app, "font.size_px", SettingValue::Float(16.0));
        app.preview_settings();
        assert_eq!(app.settings.font_px().to_bits(), 16.0f32.to_bits());
        let tx = pending_save(app);
        cancel_saving(app);
        tx
    };
    // Zoomed since Save: the zoom is kept.
    let mut app = ClientApp::for_test();
    let tx = start(&mut app);
    app.set_font_px(18.0);
    tx.send(failed(write_error(), Settings::default()));
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert_eq!(
        app.settings.font_px().to_bits(),
        18.0f32.to_bits(),
        "the later zoom"
    );
    assert_eq!(*app.settings.get(), Settings::default());
    // Not zoomed since: the size the dialog opened over comes back.
    let mut app = ClientApp::for_test();
    let tx = start(&mut app);
    tx.send(failed(write_error(), Settings::default()));
    settings_frame(&mut app);
    assert_eq!(
        app.settings.font_px().to_bits(),
        20.0f32.to_bits(),
        "the zoom at open"
    );
    assert_eq!(*app.settings.get(), Settings::default());
}

/// A Save of [`SAVED_SCHEME`] pending with its dialog gone, then a reload of
/// `file` read before the Save's write: returns the port the answer comes on.
fn save_then_reload(app: &mut ClientApp, file: Settings) -> TestPort {
    open(app);
    set(app, "colors.scheme", SettingValue::Str(SAVED_SCHEME.into()));
    app.preview_settings();
    let tx = pending_save(app);
    cancel_saving(app);
    app.reload_file(file);
    settings_frame(app);
    tx
}

#[test]
fn a_reload_read_before_the_save_shows_the_saved_values() {
    // #462: the reload was read before the Save's write, so the file has
    // the scheme from before it; the window keeps the Save's scheme and
    // takes the reload's other values.
    let mut app = ClientApp::for_test();
    let tx = save_then_reload(&mut app, edited_file());
    assert!(app.settings.is_saving());
    assert_eq!(app.settings.get().colors.name(), SAVED_SCHEME);
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll, "the reload's");
    // The Save is written: the window shows the file as read back.
    let mut file = edited_file();
    file.colors = witty_config::scheme(SAVED_SCHEME).expect("scheme");
    file.scrollback_lines = 4321;
    tx.send(written(Loaded::new(file.clone(), Vec::new())));
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert_eq!(*app.settings.get(), file, "the written file");
}

/// The file after an outside edit of the Save's own key: scrolling tabs and
/// a scheme neither the Save's nor the one from before it.
fn edited_scheme_file() -> Settings {
    let mut s = edited_file();
    s.colors = witty_config::scheme("gruvbox-dark").expect("scheme");
    s
}

#[test]
fn a_stopped_writer_after_a_held_reload_shows_the_last_read() {
    // The reload held the Save's scheme; the writer stops with no read
    // after it. The Save's key goes back to the last read's value, not
    // the value from before the Save.
    let mut app = ClientApp::for_test();
    let _tx = save_then_reload(&mut app, edited_scheme_file());
    assert_eq!(app.settings.get().colors.name(), SAVED_SCHEME, "held");
    hang_up(&mut app);
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert_eq!(
        notice_text(&app).as_deref(),
        Some(super::super::save::WRITER_STOPPED)
    );
    assert_eq!(*app.settings.get(), edited_scheme_file(), "the last read");
}

#[test]
fn a_failed_save_after_a_held_reload_shows_the_file_read_after_it() {
    // The reload held the Save's scheme; the write fails, and the file as
    // read after it applies over the held values.
    let mut app = ClientApp::for_test();
    let tx = save_then_reload(&mut app, edited_scheme_file());
    assert_eq!(app.settings.get().colors.name(), SAVED_SCHEME, "held");
    let mut after = edited_scheme_file();
    after.scrollback_lines = 4321;
    tx.send(failed(write_error(), after.clone()));
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert_eq!(*app.settings.get(), after, "the file as read after it");
}

#[test]
fn a_reload_with_the_saving_dialog_open_rebases_its_draft() {
    // The dialog that saved is still open: nothing is held. The draft's
    // base takes the reload's values, its preview shows over them, and
    // once it closes a stopped writer leaves the last read.
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str(SAVED_SCHEME.into()),
    );
    app.preview_settings();
    let _tx = pending_save(&mut app);
    app.reload_file(edited_scheme_file());
    settings_frame(&mut app);
    assert!(app.settings.is_saving());
    assert_eq!(
        the_dialog(&mut app).draft.base(),
        &edited_scheme_file(),
        "the reload's values"
    );
    assert_eq!(app.settings.get().colors.name(), SAVED_SCHEME, "previewed");
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
    cancel_saving(&mut app);
    hang_up(&mut app);
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert_eq!(*app.settings.get(), edited_scheme_file(), "the last read");
}
