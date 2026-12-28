//! The window's settings: a reload's holds, the dialog's preview, a panel
//! drag, and the pending Save, on the fake port.

use witty_config::{SettingEdit, SettingValue, TabPosition, TabStyle, entry};

use super::choices::{FONT_MAX, FONT_MIN, zoom_target};
use super::*;
use crate::settings_port::fake::{FilePort, TestPort};

/// Window settings over the defaults, and the port's handle.
fn window() -> (SettingsState, TestPort) {
    let port = TestPort::default();
    (
        SettingsState::new(Settings::default(), Box::new(port.clone())),
        port,
    )
}

/// A reload of `new` with no dialog open and no drag.
fn reload(ws: &mut SettingsState, new: Settings) -> Shown {
    ws.reload(new, false, |_| None)
}

/// The settings with the font size `px`.
fn sized(px: f32) -> Settings {
    let mut s = Settings::default();
    s.font.size_px = px;
    s
}

/// The edit the catalogue makes of `key` set to `v`.
fn edit(key: &str, v: &SettingValue) -> SettingEdit {
    entry(key).expect("a catalogue key").edit(v)
}

#[test]
fn a_reload_keeps_a_value_whose_write_is_pending() {
    // The zoom is the window's own: not zoomed, it follows the file.
    let (mut ws, port) = window();
    let file = ws.get().font.size_px;
    let shown = reload(&mut ws, sized(file + 2.0));
    assert!(shown.font_px);
    assert_eq!(ws.font_px().to_bits(), (file + 2.0).to_bits());
    // Zoomed, it keeps its own size.
    assert!(ws.zoom(30.0));
    assert!(!reload(&mut ws, sized(file + 4.0)).font_px);
    assert_eq!(ws.font_px().to_bits(), 30.0f32.to_bits());
    assert_eq!(ws.get().font.size_px.to_bits(), (file + 4.0).to_bits());
    // Zoomed up and back to the loaded size, it follows again.
    assert!(ws.zoom(file + 4.0));
    let _ = reload(&mut ws, sized(file));
    assert_eq!(ws.font_px().to_bits(), file.to_bits());

    // A menu's tab style and position, not yet written: a reload of the
    // older file keeps the window's choice, in its tab bar and in the
    // file's values it holds.
    port.hold_saves();
    ws.choose_tab_style(TabStyle::Scroll);
    ws.choose_tab_position(TabPosition::Bottom);
    let older = Settings::default();
    let _ = reload(&mut ws, older.clone());
    assert_eq!(ws.tab_style(), TabStyle::Scroll);
    assert_eq!(ws.tab_position(), TabPosition::Bottom);
    assert_eq!(ws.get().tabs.style, TabStyle::Scroll);
    assert_eq!(ws.get().tabs.position, TabPosition::Bottom);
    // Saved: Save Font Size as Default and the panel's choice. Each is
    // held while its write is pending; a hand edit of another key applies.
    assert!(ws.zoom(20.0));
    ws.save_font_size();
    ws.set_panel_open(None, !older.activity_panel.open_for_agents);
    let mut edited = older.clone();
    edited.font.size_px = 22.0;
    edited.activity_panel.open_for_agents = older.activity_panel.open_for_agents;
    edited.scrollback_lines = 1234;
    let _ = reload(&mut ws, edited);
    assert_eq!(ws.get().font.size_px.to_bits(), file.to_bits());
    assert_eq!(ws.font_px().to_bits(), 20.0f32.to_bits());
    assert_eq!(
        ws.get().activity_panel.open_for_agents,
        !older.activity_panel.open_for_agents
    );
    assert_eq!(ws.get().scrollback_lines, 1234);
    // Written: the file's values apply again.
    port.write_saves();
    let _ = reload(&mut ws, older.clone());
    assert_eq!(ws.tab_style(), older.tabs.style);
    assert_eq!(ws.tab_position(), older.tabs.position);
    assert_eq!(
        ws.get().activity_panel.open_for_agents,
        older.activity_panel.open_for_agents
    );

    // A panel drag holds the width even with nothing queued; with no drag
    // and nothing queued, the file's width applies; a drag holds no other
    // key.
    let mut wide = older.clone();
    wide.activity_panel.width_px = 500.0;
    wide.scrollback_lines = 777;
    let _ = ws.reload(wide.clone(), true, |_| None);
    assert_eq!(
        ws.get().activity_panel.width_px.to_bits(),
        older.activity_panel.width_px.to_bits()
    );
    assert_eq!(ws.get().scrollback_lines, 777);
    let _ = reload(&mut ws, wide.clone());
    assert_eq!(
        ws.get().activity_panel.width_px.to_bits(),
        500.0f32.to_bits()
    );
    // Queued with no drag: held.
    port.hold_saves();
    assert!(ws.drag_panel_width(400.0));
    ws.end_panel_drag(500.0);
    let _ = reload(&mut ws, wide);
    assert_eq!(
        ws.get().activity_panel.width_px.to_bits(),
        400.0f32.to_bits()
    );
}

#[test]
fn a_reload_carrying_the_value_just_written_applies_it() {
    let (mut ws, port) = window();
    port.hold_saves();
    ws.choose_tab_style(TabStyle::Scroll);
    assert_eq!(
        port.take_saved(),
        [edit("tabs.style", &SettingValue::Str("scroll".into()))]
    );
    port.write_saves();
    // The file's own read after the write.
    let mut written = Settings::default();
    written.tabs.style = TabStyle::Scroll;
    let _ = reload(&mut ws, written.clone());
    assert_eq!(ws.tab_style(), TabStyle::Scroll);
    assert_eq!(ws.get(), &written);
    // A later hand edit back applies: nothing holds the old choice.
    let _ = reload(&mut ws, Settings::default());
    assert_eq!(ws.tab_style(), TabStyle::Wrap);
    // Choosing what the window shows saves nothing.
    ws.choose_tab_style(TabStyle::Wrap);
    ws.choose_tab_position(ws.tab_position());
    assert_eq!(port.take_saved(), []);
}

#[test]
fn closing_the_dialog_puts_the_preview_back() {
    let (mut ws, _port) = window();
    let file = ws.get().clone();
    let opened = ws.font_px();
    let mut draft = file.clone();
    draft.colors = witty_config::scheme("solarized-light").expect("scheme");
    draft.tabs.style = TabStyle::Scroll;
    let shown = ws.show_preview(Preview {
        settings: draft.clone(),
        font_px: 21.0,
    });
    assert_eq!(shown.before, file);
    assert!(shown.font_px);
    assert_eq!(ws.get(), &draft);
    assert_eq!(ws.tab_style(), TabStyle::Scroll);
    assert_eq!(ws.font_px().to_bits(), 21.0f32.to_bits());
    // Closed unsaved: the file's values and the size at opening.
    let shown = ws.close_preview(opened);
    assert_eq!(shown.before, draft);
    assert!(shown.font_px);
    assert_eq!(ws.get(), &file);
    assert_eq!(ws.tab_style(), TabStyle::Wrap);
    assert_eq!(ws.font_px().to_bits(), opened.to_bits());
    // Closed with its Save pending: the preview stays, as the file's values
    // a reload is held over, until the file is read.
    let _ = ws.show_preview(Preview {
        settings: draft.clone(),
        font_px: opened,
    });
    ws.keep_preview();
    assert_eq!(ws.get(), &draft);
    let _ = reload(&mut ws, file.clone());
    assert_eq!(ws.get(), &file);
    // A reload with the dialog open goes under the preview: the draft's
    // base is the new file, and the preview it gives is shown.
    let mut newer = file.clone();
    newer.scrollback_lines = 4321;
    let mut base = None;
    let shown = ws.reload(newer.clone(), false, |held| {
        base = Some(held.clone());
        let mut preview = held.clone();
        preview.colors = draft.colors.clone();
        Some(Preview {
            settings: preview,
            font_px: opened,
        })
    });
    assert_eq!(shown.before, file);
    assert_eq!(base.as_ref(), Some(&newer));
    assert_eq!(ws.get().colors, draft.colors);
    assert_eq!(ws.get().scrollback_lines, 4321);
    let _ = ws.close_preview(opened);
    assert_eq!(ws.get(), &newer);
}

#[test]
fn a_reload_during_a_panel_drag_keeps_the_dragged_width() {
    let (mut ws, port) = window();
    let start = ws.get().activity_panel.width_px;
    assert!(ws.drag_panel_width(start + 100.0));
    assert!(!ws.drag_panel_width(start + 100.0), "no change");
    let mut file = Settings::default();
    file.activity_panel.width_px = start + 50.0;
    let _ = ws.reload(file.clone(), true, |_| None);
    assert_eq!(
        ws.get().activity_panel.width_px.to_bits(),
        (start + 100.0).to_bits()
    );
    assert_eq!(port.take_saved(), [], "nothing is saved during the drag");
    // The drag ends: the width is saved once.
    ws.end_panel_drag(start);
    assert_eq!(
        port.take_saved(),
        [edit(
            "activity_panel.width_px",
            &SettingValue::Float(f64::from(start + 100.0))
        )]
    );
    // A drag that ends where it started saves nothing.
    ws.end_panel_drag(start + 100.0);
    assert_eq!(port.take_saved(), []);
}

#[test]
fn a_failed_save_after_a_reload_applied() {
    let (mut ws, port) = window();
    let base = ws.get().clone();
    let opened = ws.font_px();
    let scheme = edit(
        "colors.scheme",
        &SettingValue::Str("solarized-light".into()),
    );
    assert!(ws.save_now(vec![scheme.clone()], base.clone(), opened));
    assert_eq!(port.take_batches(), [vec![scheme]]);
    assert!(ws.is_saving());
    // A reload applies meanwhile and resizes the window, which follows the
    // file; the Save still waits for its answer.
    // The file read also has the Save's key at a value of an outside
    // edit's, neither the base's nor the Save's.
    let mut file = base.clone();
    file.font.size_px = opened + 3.0;
    file.colors = witty_config::scheme("gruvbox-dark").expect("scheme");
    let _ = reload(&mut ws, file.clone());
    assert!(ws.is_saving());
    assert_eq!(ws.font_px().to_bits(), (opened + 3.0).to_bits());
    // It fails: the window's size moved since Save (the reload), so the size
    // at opening is not put back over it; that size follows a later file's
    // as the window's did.
    let save = ws.take_save().expect("the pending Save");
    assert!(!ws.is_saving());
    assert!(ws.zoomed_since(&save));
    assert_eq!(
        save.opened_font_px_after(opened + 3.0).to_bits(),
        (opened + 3.0).to_bits()
    );
    // The window shows the file as read: a writer that stops now puts
    // nothing back over it, the Save's key included.
    assert_eq!(ws.without_save(&save), file);
    // With the port refusing, nothing is held.
    port.refuse_saves();
    assert!(!ws.save_now(vec![], base, opened));
    assert!(!ws.is_saving());
}

#[test]
fn a_failed_save_with_no_read_after_it_puts_back_only_its_keys() {
    // The saving dialog's preview stayed as the file's values; a menu choice
    // followed. With no read of the file since, the Save's key goes back to
    // the base's value and the menu's choice stays.
    let (mut ws, _port) = window();
    let base = ws.get().clone();
    let scheme = SettingValue::Str("solarized-light".into());
    let saved = edit("colors.scheme", &scheme);
    ws.get_mut().colors = witty_config::scheme("solarized-light").expect("scheme");
    assert!(ws.save_now(vec![saved], base.clone(), ws.font_px()));
    ws.choose_tab_style(TabStyle::Scroll);
    let save = ws.take_save().expect("the pending Save");
    let mut expected = base;
    expected.tabs.style = TabStyle::Scroll;
    assert_eq!(ws.without_save(&save), expected);
}

/// The Save edit of the profile list `was` changed to `now`, row by row.
fn profiles_edit(was: &[witty_config::Profile], now: &[witty_config::Profile]) -> SettingEdit {
    SettingEdit::profiles(
        was.iter()
            .zip(now)
            .map(|(w, n)| witty_config::ProfileWrite::new(Some(w.clone()), n.clone()))
            .collect(),
    )
}

#[test]
fn a_failed_profiles_save_with_no_read_after_it_puts_back_the_profiles() {
    // The saving dialog renamed the first profile; the window's file values
    // hold the rename, and a menu choice followed. With no read of the file
    // since, the profiles go back to the base's and the menu's choice stays.
    let (mut ws, _port) = window();
    let base = ws.get().clone();
    let mut renamed = base.profiles.clone();
    renamed[0].name = "Work".to_owned();
    let saved = profiles_edit(&base.profiles, &renamed);
    ws.get_mut().profiles = renamed;
    assert!(ws.save_now(vec![saved], base.clone(), ws.font_px()));
    ws.choose_tab_style(TabStyle::Scroll);
    let save = ws.take_save().expect("the pending Save");
    let mut expected = base;
    expected.tabs.style = TabStyle::Scroll;
    assert_eq!(ws.without_save(&save), expected);
}

#[test]
fn a_failed_shortcut_save_with_no_read_after_it_puts_back_keys_and_profiles() {
    // The file the dialog opened over: `find` overridden, Notes with its
    // own shortcut.
    let mut base = Settings::default();
    base.keys
        .0
        .insert("find".to_owned(), "ctrl+alt+f".to_owned());
    let mut notes = witty_config::Profile::default();
    notes.name = "Notes".to_owned();
    notes.shortcut = Some("ctrl+shift+k".to_owned());
    base.profiles.push(notes);
    let port = TestPort::default();
    let mut ws = SettingsState::new(base.clone(), Box::new(port));
    // The Save: `find` rebound, Notes made Automatic; the window's file
    // values hold both changes.
    let chord = witty_config::parse_chord("ctrl+alt+g").expect("a chord");
    let mut automatic = base.profiles.clone();
    let last = automatic.len() - 1;
    automatic[last].shortcut = None;
    let edits = vec![
        witty_config::key_edit(witty_config::Action::Find, Some(&chord)),
        profiles_edit(&base.profiles, &automatic),
    ];
    let file = ws.get_mut();
    file.keys
        .0
        .insert("find".to_owned(), "ctrl+alt+g".to_owned());
    let last = file.profiles.len() - 1;
    file.profiles[last].shortcut = None;
    assert!(ws.save_now(edits, base.clone(), ws.font_px()));
    ws.choose_tab_style(TabStyle::Scroll);
    let save = ws.take_save().expect("the pending Save");
    let mut expected = base;
    expected.tabs.style = TabStyle::Scroll;
    assert_eq!(ws.without_save(&save), expected);
}

#[test]
fn a_pending_save_holds_the_reloaded_value_back() {
    let old = Settings::default();
    let mut new = old.clone();
    new.font.size_px += 3.0;
    new.tabs.style = TabStyle::Scroll;
    let held = hold_pending(new.clone(), &old, |k| k == FONT_SIZE || k == TAB_STYLE);
    assert_eq!(held, old);
    // Nothing pending: a hand edit applies.
    assert_eq!(hold_pending(new.clone(), &old, |_| false), new);
    // Each setting is held on its own.
    let held = hold_pending(new.clone(), &old, |k| k == FONT_SIZE);
    assert_eq!(held.font.size_px, old.font.size_px);
    assert_eq!(held.tabs.style, TabStyle::Scroll);
}

#[test]
fn a_pending_position_save_holds_the_reloaded_value_back() {
    let old = Settings::default();
    let mut new = old.clone();
    new.tabs.position = TabPosition::Bottom;
    let held = hold_pending(new.clone(), &old, |k| k == TAB_POSITION);
    assert_eq!(held.tabs.position, TabPosition::Top);
    // The style's pending flag does not hold the position.
    let held = hold_pending(new, &old, |k| k == TAB_STYLE);
    assert_eq!(held.tabs.position, TabPosition::Bottom);
}

#[test]
fn a_pending_panel_choice_holds_the_reloaded_value_back() {
    // The user opened an agent's panel; a reload of the file from before
    // the write must not close it again.
    let mut old = Settings::default();
    old.activity_panel.open_for_agents = true;
    old.activity_panel.width_px = 360.0;
    let mut new = old.clone();
    new.activity_panel.open_for_agents = false;
    new.activity_panel.width_px = 500.0;
    let held = hold_pending(new.clone(), &old, |k| k == PANEL_OPEN);
    assert!(held.activity_panel.open_for_agents);
    assert_eq!(held.activity_panel.width_px, 500.0);
    let held = hold_pending(new.clone(), &old, |k| k == PANEL_WIDTH);
    assert!(!held.activity_panel.open_for_agents);
    assert_eq!(held.activity_panel.width_px, 360.0);
}

#[test]
fn every_held_key_is_a_catalogue_key() {
    for key in [FONT_SIZE, TAB_STYLE, TAB_POSITION, PANEL_WIDTH, PANEL_OPEN] {
        assert!(entry(key).is_some(), "{key}");
    }
}

#[test]
fn font_steps_are_clamped_and_unchanged_sizes_are_ignored() {
    assert_eq!(zoom_target(14.0, 15.0), Some(15.0));
    assert_eq!(zoom_target(14.0, 14.0), None);
    assert_eq!(zoom_target(FONT_MAX, FONT_MAX + 1.0), None);
    assert_eq!(zoom_target(FONT_MIN + 1.0, 1.0), Some(FONT_MIN));
}

/// Window settings writing a real file at `path`, whose reads nobody takes.
/// A queued save waits for the port's end, so a stalled test thread never
/// sees it written early.
fn writing(path: &std::path::Path) -> SettingsState {
    const NEVER: std::time::Duration = std::time::Duration::from_secs(3600);
    SettingsState::new(
        Settings::default(),
        Box::new(FilePort::start(
            path,
            Settings::default(),
            NEVER,
            Box::new(|| {}),
        )),
    )
}

#[test]
fn font_bigger_saves_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let mut ws = writing(&path);
    let px = ws.font_px();
    assert!(ws.zoom(px + 1.0));
    assert!(ws.zoom(px - 1.0));
    assert!(ws.zoom(px));
    assert!(!ws.port().expect("port").is_pending(FONT_SIZE));
    drop(ws); // flushes anything queued
    assert!(!path.exists(), "a zoom wrote the config file");
}

#[test]
fn save_font_size_writes_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let mut ws = writing(&path);
    assert!(ws.zoom(18.0));
    ws.save_font_size();
    assert!(ws.port().expect("port").is_pending(FONT_SIZE));
    drop(ws); // flushes the queued write
    assert!(
        std::fs::read_to_string(&path)
            .expect("written")
            .contains("18")
    );
    // No port: nothing to do, no panic.
    let (mut ws, _port) = window();
    assert!(ws.drop_port());
    ws.save_font_size();
}

#[test]
fn agent_panels_hold_only_the_pending_choice() {
    let mut old = Settings::default();
    let mut new = Settings::default();
    let codex = entry("activity_panel.codex").unwrap();
    let claude = entry("activity_panel.claude_code").unwrap();
    let open = SettingValue::Str("open".into());
    codex.write(&mut old, &open);
    claude.write(&mut new, &open);
    let held = hold_pending(new, &old, |k| k == codex.key);
    assert_eq!(codex.read(&held), open);
    assert_eq!(claude.read(&held), open);
}
