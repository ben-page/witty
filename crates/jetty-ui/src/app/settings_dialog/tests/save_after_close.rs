//! A Save whose reply comes after the settings dialog that saved has gone:
//! closed while saving, dropped by a reconnect, or followed by a newer
//! dialog.

use egui::Key;
use jetty_config::ConfigError;

use super::*;
use crate::app::notice;
use crate::settings_state::SettingsFileError;

/// Cancel on the dialog whose own Save is pending: it closes at once, with
/// no "Discard changes?" prompt (the edits are being saved, not lost).
fn cancel_saving(app: &mut ClientApp) {
    click_button(app, "Cancel");
    assert!(!app.dialog.is_open(), "Cancel closes without asking");
}

/// Escape on the dialog whose own Save is pending: as Cancel.
fn escape_saving(app: &mut ClientApp) {
    app.show_dialog(big(), 4, vec![crate::test_events::press(Key::Escape)]);
    assert!(!app.dialog.is_open(), "Escape closes without asking");
}

/// Cancel on a dialog with unsaved edits, then Discard on the prompt.
fn cancel_and_discard(app: &mut ClientApp) {
    click_button(app, "Cancel");
    assert!(the_dialog(app).confirm_discard, "the prompt is up");
    click_button(app, "Discard");
    assert!(!app.dialog.is_open(), "Discard closes the dialog");
}

/// The notice the window shows, if any.
fn notice_text(app: &ClientApp) -> Option<String> {
    app.notice.as_ref().map(|(n, _)| n.clone())
}

/// A write error, as the writer would report one.
fn write_error() -> ConfigError {
    ConfigError::Edit {
        path: PathBuf::from("/x/config.toml"),
        message: "no space left".into(),
    }
}

/// The colour scheme the saving dialogs preview; the window's before the
/// Save is `crisp-dark`.
const SAVED_SCHEME: &str = "solarized-light";

#[test]
fn a_save_reply_after_the_dialog_closed_still_applies() {
    // Each way the dialog that saved goes before the writer's reply comes.
    let closers: [(&str, Closer); 4] = [
        ("Cancel", cancel_saving),
        ("Escape", escape_saving),
        ("a reconnect", |a| {
            a.reconnect();
        }),
        ("a second dialog", |a| {
            cancel_saving(a);
            open(a);
            // An edit of the newer dialog's own, which previews.
            set(a, "colors.scheme", SettingValue::Str("gruvbox-dark".into()));
            a.preview_settings();
            // Its Save waits for the earlier one's reply: one is held at a
            // time.
            click_button(a, "Save");
            assert!(!the_dialog(a).saving, "Save is disabled meanwhile");
        }),
    ];
    let new_terminal = entry("new_terminal").expect("entry");
    let window_mode = entry("workspaces.window_mode").expect("entry");
    // Settings that do not preview: only the reply brings them in.
    assert!(!new_terminal.previews && !window_mode.previews);
    for (name, close) in closers {
        let second = name == "a second dialog";
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut app, path) = saving_app(dir.path(), None);
        assert_eq!(app.settings.get().colors.name(), "crisp-dark");
        let mode = other_window_mode(app.settings.get());
        set(&mut app, "new_terminal", SettingValue::Str("window".into()));
        set(
            &mut app,
            "workspaces.window_mode",
            SettingValue::Str(mode.into()),
        );
        // And one that previews.
        set(
            &mut app,
            "colors.scheme",
            SettingValue::Str(SAVED_SCHEME.into()),
        );
        app.preview_settings();
        app.render_changes = crate::app::RenderChanges::default();
        // Save as its button does, with no frame after it that could take
        // the reply before the dialog goes.
        app.save_settings();
        let held = hold_reply(&mut app);
        close(&mut app);
        settings_frame(&mut app);
        assert_ne!(
            new_terminal.read(app.settings.get()),
            SettingValue::Str("window".into()),
            "{name}: not applied before the reply"
        );
        // Closing the dialog that saved puts nothing back: the window never
        // shows the settings from before the Save.
        assert_ne!(app.settings.get().colors.name(), "crisp-dark", "{name}");
        if !second {
            assert_eq!(app.settings.get().colors.name(), SAVED_SCHEME, "{name}");
        }
        app.take_sent();
        let reads = app.test_port().taken();
        release(&mut app, &held);
        settings_frame(&mut app);
        settings_frame(&mut app);
        let file = read_back(&path);
        assert_eq!(
            new_terminal.read(app.settings.get()),
            SettingValue::Str("window".into()),
            "{name}: the saved value applies"
        );
        assert_eq!(
            window_mode.read(app.settings.get()),
            SettingValue::Str(mode.into()),
            "{name}"
        );
        assert!(!app.settings.is_saving(), "{name}: the reply is taken");
        // The reply is read from the port exactly once (how often it is
        // applied is not counted: the effects above are what is checked).
        assert_eq!(
            app.test_port().taken() - reads,
            1,
            "{name}: the reply is read once"
        );
        // The saved prefs reach the server.
        let prefs: Vec<_> = app
            .take_sent()
            .into_iter()
            .filter(|m| matches!(m, ClientMsg::SetPrefs(_)))
            .collect();
        assert_eq!(prefs, [ClientMsg::SetPrefs(prefs_of(&file))], "{name}");
        if second {
            // The newer dialog stays open, over the saved file, with its
            // own edit still previewing.
            let d = the_dialog(&mut app);
            assert_eq!(d.draft.base(), &file, "{name}: rebased");
            assert!(d.draft.is_dirty(), "{name}: keeps its edit");
            assert_eq!(app.settings.get().colors.name(), "gruvbox-dark", "{name}");
            // Closing it unsaved puts back the saved file, not the older
            // settings it opened over.
            cancel_and_discard(&mut app);
        } else {
            assert!(!app.dialog.is_open(), "{name}");
            // No revert and re-apply: the colours never changed.
            assert!(!app.render_changes.colors, "{name}: no flicker");
        }
        assert_eq!(
            *app.settings.get(),
            file,
            "{name}: the window shows the file"
        );
    }
}

#[test]
// Two cases of one duty; the accessors of `SettingsState` reflowed it past
// the limit.
#[allow(clippy::too_many_lines)]
fn a_failed_save_after_the_dialog_closed_is_not_silent() {
    // A write that fails, from a real writer over a file that does not
    // parse: the window applies the file as read after the failure (which
    // changes nothing: a file that does not parse keeps the settings in
    // use), and its banner shows that file's error.
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, _) = saving_app(dir.path(), Some("[font\n"));
    app.settings.set_errors(vec!["the file's error".into()]);
    set(&mut app, "new_terminal", SettingValue::Str("window".into()));
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str(SAVED_SCHEME.into()),
    );
    app.preview_settings();
    app.save_settings();
    let held = hold_reply(&mut app);
    cancel_saving(&mut app);
    assert_eq!(notice_text(&app), None);
    assert_eq!(
        app.settings.get().colors.name(),
        SAVED_SCHEME,
        "still previewed"
    );
    release(&mut app, &held);
    settings_frame(&mut app);
    let text = notice_text(&app).expect("a notice");
    assert!(
        text.starts_with("Settings not saved: ") && text.contains("config.toml:"),
        "{text}"
    );
    assert!(!app.settings.is_saving());
    assert_eq!(
        *app.settings.get(),
        Settings::default(),
        "the file read again"
    );
    assert_eq!(
        app.settings.errors().len(),
        1,
        "{:?}",
        app.settings.errors()
    );
    assert!(
        app.settings.errors()[0].text().contains("config.toml:"),
        "the file's own error: {:?}",
        app.settings.errors()
    );

    // A writer that stopped before it answered, in a zoomed window: the
    // base and the zoom the dialog opened over come back.
    let mut app = ClientApp::for_test();
    app.set_font_px(20.0);
    open(&mut app);
    set(&mut app, "font.size_px", SettingValue::Float(16.0));
    app.preview_settings();
    assert_eq!(app.settings.font_px().to_bits(), 16.0f32.to_bits());
    app.settings.set_errors(vec!["the file's error".into()]);
    pending_save(&mut app);
    cancel_saving(&mut app);
    assert_eq!(
        app.settings.font_px().to_bits(),
        16.0f32.to_bits(),
        "still previewed"
    );
    hang_up(&mut app);
    settings_frame(&mut app);
    assert_eq!(
        notice_text(&app).as_deref(),
        Some(super::super::save::WRITER_STOPPED)
    );
    assert!(!app.settings.is_saving());
    assert_eq!(
        app.settings.font_px().to_bits(),
        20.0f32.to_bits(),
        "the zoom"
    );
    assert_eq!(
        *app.settings.get(),
        Settings::default(),
        "the base is put back"
    );
    assert_eq!(
        app.settings.errors(),
        [SettingsFileError::from("the file's error")],
        "the banner is kept"
    );

    // Written, but the file read back has an error: the rest applies, and
    // the error is shown as a reload's is, notice and banner.
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(&mut app, "new_terminal", SettingValue::Str("window".into()));
    let tx = pending_save(&mut app);
    cancel_saving(&mut app);
    let mut saved = Settings::default();
    saved.tabs.style = TabStyle::Scroll;
    let error = load_error(3, "font", "font.size_px 999 is out of range");
    let text = SettingsFileError::from(&error);
    tx.send(written(Loaded::new(saved, vec![error])));
    settings_frame(&mut app);
    assert_eq!(
        app.settings.tab_style(),
        TabStyle::Scroll,
        "the rest applies"
    );
    assert_eq!(app.settings.errors(), std::slice::from_ref(&text));
    assert_eq!(notice_text(&app), Some(notice::settings_errors(&[text])));

    // With a newer dialog open, the failure is the window's notice: the
    // newer dialog did not save, so it shows no error of its own, and it is
    // rebased onto the file as read after the failure.
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(&mut app, "new_terminal", SettingValue::Str("window".into()));
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str(SAVED_SCHEME.into()),
    );
    app.preview_settings();
    let tx = pending_save(&mut app);
    cancel_saving(&mut app);
    open(&mut app);
    tx.send(failed(write_error(), edited_file()));
    settings_frame(&mut app);
    assert_eq!(
        notice_text(&app),
        Some(format!("Settings not saved: {}", write_error()))
    );
    assert!(app.dialog.is_open(), "the newer dialog stays");
    assert_eq!(the_dialog(&mut app).error, None);
    assert_eq!(the_dialog(&mut app).draft.base(), &edited_file());
    assert_eq!(app.settings.get().colors.name(), "crisp-dark");
    assert_eq!(
        app.settings.tab_style(),
        TabStyle::Scroll,
        "the file read again"
    );
    assert!(!app.settings.is_saving());
}

#[test]
fn a_failed_save_with_its_dialog_open_applies_nothing() {
    // The contrast to a dialog that has gone: the dialog that saved stays,
    // with its draft and the error, and the file read after the failure,
    // though it differs, is not applied (the watcher's next reload brings
    // any outside change).
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str(SAVED_SCHEME.into()),
    );
    app.preview_settings();
    let tx = pending_save(&mut app);
    let before = app.settings.get().clone();
    let base = the_dialog(&mut app).draft.base().clone();
    assert_ne!(base, edited_file());
    tx.send(failed(write_error(), edited_file()));
    settings_frame(&mut app);
    assert!(!app.settings.is_saving());
    assert!(app.dialog.is_open(), "the dialog stays");
    let d = the_dialog(&mut app);
    assert!(!d.saving, "Save is enabled again");
    assert_eq!(d.error, Some(write_error().to_string()));
    assert!(d.draft.is_dirty(), "keeps its draft");
    assert_eq!(d.draft.base(), &base, "not rebased");
    assert_eq!(*app.settings.get(), before, "nothing applied");
    assert_eq!(app.settings.tab_style(), TabStyle::Wrap);
}

/// The file after an outside edit: the default settings with scrolling tabs.
fn edited_file() -> Settings {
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
    previewed.cursor.style = jetty_config::CursorStyle::Beam;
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

#[test]
fn a_port_that_cannot_write_says_so() {
    // A port that is up but refuses the Save (`save_now` is false): the
    // dialog keeps its draft and shows the error, nothing is pending, and
    // the port is not let go (it did not stop).
    let mut app = ClientApp::for_test();
    app.test_port().refuse_saves();
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    for attempt in ["first", "second"] {
        // The second Save is as refused as the first, and the error is
        // shown again, not stacked or swallowed.
        the_dialog(&mut app).error = None;
        click_button(&mut app, "Save");
        let d = the_dialog(&mut app);
        assert_eq!(
            d.error.as_deref(),
            Some(super::super::save::WRITER_STOPPED),
            "{attempt}"
        );
        assert!(!d.saving, "{attempt}: Save is enabled again");
        assert!(d.draft.is_dirty(), "{attempt}: the draft is kept");
        assert!(!app.settings.is_saving(), "{attempt}");
        assert!(app.settings.port().is_some(), "{attempt}: still held");
    }
    assert_eq!(app.test_port().take_batches(), Vec::<Vec<_>>::new());
}
