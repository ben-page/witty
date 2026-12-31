//! The settings dialog: applying settings, and drawing the dialog.
//!
//! The module `save_after_close` tests a Save whose reply comes after the
//! dialog that saved has gone; `drop_down` tests that the names drop-down,
//! which lays out only the rows in its view, draws and picks as the whole
//! list does; `editors` tests the Shell, Open files in and Fallback fonts
//! rows; `look` tests the dialog's fills, borders and accent in the
//! chrome's style; `shortcuts` tests the Shortcuts page; `profiles` tests the
//! Profiles page; `keys` tests Escape in a text field and beside a recording
//! row, an open question and an open drop-down; `search` tests the search,
//! and rows as they show their values; `shortcuts_reset` tests ↺ of an action
//! with no default and of one whose default a profile holds.

use witty_config::{Loaded, SettingValue, TabStyle, entry};
use witty_protocol::ClientMsg;

use super::*;
use crate::settings_state::{SettingsFileError, has_error_in};
use crate::workspaces::prefs_of;

fn open(app: &mut ClientApp) {
    let d = Dialog::Settings(Box::new(SettingsDialog::new(
        app.settings.get().clone(),
        app.settings.font_px(),
    )));
    assert!(app.open_dialog(d), "the settings dialog opens");
}

/// The config file at `path` as a window loads it; it must have no error.
fn read_back(path: &Path) -> Settings {
    let loaded = witty_config::load(path, &Settings::default());
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    loaded.settings
}

fn set(app: &mut ClientApp, key: &str, v: SettingValue) {
    let Some(Dialog::Settings(d)) = app.dialog.as_mut() else {
        panic!("no settings dialog");
    };
    d.draft.set(entry(key).expect("entry"), v);
}

#[test]
fn on_settings_loaded_applies_like_a_reload() {
    let mut app = ClientApp::for_test();
    let mut new = app.settings.get().clone();
    new.colors = witty_config::scheme("solarized-light").expect("scheme");
    new.font.size_px += 2.0;
    new.tabs.style = TabStyle::Scroll;
    new.window.opacity = 0.8;
    new.panes.unfocused_dim = 0.4;
    app.on_settings_loaded(new.clone(), &[]);
    assert_eq!(*app.settings.get(), new);
    assert!(app.render_changes.colors);
    assert!(app.render_changes.font);
    assert!(app.render_changes.opacity);
    assert!(app.render_changes.dim);
    assert_eq!(app.settings.font_px().to_bits(), new.font.size_px.to_bits());
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
    assert!(app.notice.is_some(), "opacity needs a new window");
}

#[test]
fn a_reload_keeps_a_zoomed_windows_size() {
    let mut app = ClientApp::for_test();
    app.set_font_px(20.0);
    let mut new = app.settings.get().clone();
    new.font.size_px = 16.0;
    app.on_settings_loaded(new, &[]);
    assert_eq!(app.settings.font_px().to_bits(), 20.0f32.to_bits());
    assert_eq!(app.settings.get().font.size_px.to_bits(), 16.0f32.to_bits());
}

#[test]
fn a_reload_that_turns_ligatures_on_or_off_marks_only_them() {
    let mut app = ClientApp::for_test();
    for _ in 0..2 {
        app.render_changes = crate::app::RenderChanges::default();
        let mut new = app.settings.get().clone();
        new.font.ligatures = !new.font.ligatures;
        app.on_settings_loaded(new, &[]);
        assert!(app.render_changes.ligatures);
        assert!(!app.render_changes.font, "the font is not set again");
    }
}

#[test]
fn agent_branches_are_opt_in_even_without_a_session_title() {
    use crate::app::test_support::{tabs, term};
    use witty_protocol::{AgentView, BranchView, ContextView, TerminalView, WireName};

    let mut app = ClientApp::for_test();
    let mut ws = tabs(&[(1, 1), (2, 2)], 0);
    ws.tabs[0].title = WireName::cut("Fix the build | project");
    let terminal = |id| TerminalView {
        id: term(id),
        context: Some(ContextView {
            branch: BranchView::Named(WireName::cut("main")),
            ..Default::default()
        }),
        ..Default::default()
    };
    ws.terminals = [terminal(1), terminal(2)].into();
    ws.terminals[0].agent = Some(AgentView {
        name: WireName::cut("Codex"),
        ..Default::default()
    });
    app.show(ws);
    assert_eq!(app.mirror.tab_decos()[0].branch, None);
    assert_eq!(app.mirror.tab_decos()[1].branch.as_deref(), Some("main"));

    open(&mut app);
    set(
        &mut app,
        "tabs.show_agent_branches",
        SettingValue::Bool(true),
    );
    app.preview_settings();
    assert_eq!(app.mirror.tab_decos()[0].branch.as_deref(), Some("main"));
    app.restore_settings();
    assert_eq!(app.mirror.tab_decos()[0].branch, None);
}

#[test]
fn preview_changes_colours_and_cancel_restores() {
    let mut app = ClientApp::for_test();
    assert_eq!(app.settings.get().colors.name(), "crisp-dark");
    open(&mut app);
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str("solarized-light".into()),
    );
    app.preview_settings();
    assert_eq!(app.settings.get().colors.name(), "solarized-light");
    assert!(app.render_changes.colors);
    app.render_changes = crate::app::RenderChanges::default();
    app.restore_settings();
    assert_eq!(app.settings.get().colors.name(), "crisp-dark");
    assert!(app.render_changes.colors);
}

/// Closes the settings dialog one way.
type Closer = fn(&mut ClientApp);

#[test]
fn reset_restores_a_previewed_setting() {
    // Each way the dialog goes unsaved puts the window back, once: a
    // reconnect (`reset`), closing it, and closing the window.
    let closers: [(&str, Closer); 3] = [
        ("reset", |a| a.reset(crossbeam_channel::unbounded().1)),
        ("close_dialog", ClientApp::close_dialog),
        ("on_exit", |a| eframe::App::on_exit(a)),
    ];
    for (name, close) in closers {
        let mut app = ClientApp::for_test();
        open(&mut app);
        set(
            &mut app,
            "colors.scheme",
            SettingValue::Str("solarized-light".into()),
        );
        app.preview_settings();
        assert_eq!(
            app.settings.get().colors.name(),
            "solarized-light",
            "{name}"
        );
        app.render_changes = crate::app::RenderChanges::default();
        close(&mut app);
        assert!(app.dialog.as_ref().is_none(), "{name}: closed");
        assert_eq!(
            app.settings.get().colors.name(),
            "crisp-dark",
            "{name}: restored"
        );
        assert!(app.render_changes.colors, "{name}");
    }
}

#[test]
fn preview_sends_no_prefs() {
    let mut app = ClientApp::for_test();
    let before = prefs_of(app.settings.get());
    open(&mut app);
    // A value other than the file's, for a setting that reaches the prefs.
    let other = if app.settings.get().workspaces.window_mode == witty_config::WindowMode::Switcher {
        "window"
    } else {
        "switcher"
    };
    set(
        &mut app,
        "workspaces.window_mode",
        SettingValue::Str(other.into()),
    );
    app.preview_settings();
    assert_eq!(prefs_of(app.settings.get()), before, "prefs apply at Save");
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::SetPrefs(_)))
    );
}

#[test]
fn cancel_restores_a_zoomed_window() {
    let mut app = ClientApp::for_test();
    let mut file = app.settings.get().clone();
    file.font.size_px = 14.0;
    app.on_settings_loaded(file, &[]);
    app.set_font_px(20.0);
    open(&mut app);
    set(&mut app, "font.size_px", SettingValue::Float(16.0));
    app.preview_settings();
    assert_eq!(app.settings.font_px().to_bits(), 16.0f32.to_bits());
    app.restore_settings();
    assert_eq!(app.settings.font_px().to_bits(), 20.0f32.to_bits());
    assert_eq!(app.settings.get().font.size_px.to_bits(), 14.0f32.to_bits());
}

#[test]
fn a_rebase_then_cancel_follows_the_file_in_an_unzoomed_window() {
    let mut app = ClientApp::for_test();
    let mut file = app.settings.get().clone();
    file.font.size_px = 14.0;
    app.on_settings_loaded(file.clone(), &[]);
    assert_eq!(app.settings.font_px().to_bits(), 14.0f32.to_bits());
    open(&mut app);
    file.font.size_px = 16.0;
    app.on_settings_loaded(file.clone(), &[]);
    assert_eq!(app.settings.font_px().to_bits(), 16.0f32.to_bits());
    app.restore_settings();
    assert_eq!(app.settings.font_px().to_bits(), 16.0f32.to_bits());
    // Still following the file: not read as a zoom.
    app.close_dialog();
    file.font.size_px = 17.0;
    app.on_settings_loaded(file, &[]);
    assert_eq!(app.settings.font_px().to_bits(), 17.0f32.to_bits());
}

#[test]
fn a_reverted_font_edit_shows_the_zoomed_size_again() {
    let mut app = ClientApp::for_test();
    let mut file = app.settings.get().clone();
    file.font.size_px = 14.0;
    app.on_settings_loaded(file, &[]);
    app.set_font_px(20.0);
    open(&mut app);
    set(&mut app, "font.size_px", SettingValue::Float(16.0));
    app.preview_settings();
    assert_eq!(app.settings.font_px().to_bits(), 16.0f32.to_bits());
    set(&mut app, "font.size_px", SettingValue::Float(14.0));
    app.preview_settings();
    assert_eq!(app.settings.font_px().to_bits(), 20.0f32.to_bits());
    assert!(app.render_changes.font);
}

#[test]
fn a_reload_while_open_keeps_previewing_the_draft() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str("gruvbox-dark".into()),
    );
    app.preview_settings();
    let mut new = app.settings.get().clone();
    new.colors = witty_config::scheme("crisp-dark").expect("scheme");
    new.tabs.style = TabStyle::Scroll;
    app.on_settings_loaded(new, &[]);
    assert_eq!(app.settings.get().colors.name(), "gruvbox-dark");
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
}

#[test]
fn a_dialog_opened_while_a_tab_choice_is_pending_shows_that_choice() {
    let mut app = ClientApp::for_test();
    app.test_port().hold_saves();
    app.set_tab_style(TabStyle::Scroll);
    open(&mut app);
    let tabs = entry("tabs.style").expect("entry");
    assert_eq!(
        the_dialog(&mut app).draft.value(tabs),
        SettingValue::Str("scroll".into())
    );
    // An edit of another entry previews, and the tab bar stays.
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str("gruvbox-dark".into()),
    );
    app.preview_settings();
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
    // A reload of the older file keeps the draft's base.
    app.on_settings_loaded(Settings::default(), &[]);
    assert_eq!(
        the_dialog(&mut app).draft.base().tabs.style,
        TabStyle::Scroll
    );
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
    // Cancel leaves the choice.
    app.restore_settings();
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
}

#[test]
fn a_save_with_no_tab_edit_sends_no_tab_style_edit() {
    let mut app = ClientApp::for_test();
    app.test_port().hold_saves();
    app.set_tab_style(TabStyle::Scroll);
    let _ = app.test_port().take_saved();
    open(&mut app);
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str("gruvbox-dark".into()),
    );
    app.preview_settings();
    app.save_settings();
    let sent: Vec<_> = app.test_port().take_batches().concat();
    assert!(!sent.is_empty(), "the colour edit is sent");
    assert!(
        sent.iter().all(|e| e.key != "tabs.style"),
        "no tab style edit: {sent:?}"
    );
}

#[test]
fn a_written_tab_choice_is_not_kept_over_an_older_file() {
    let mut app = ClientApp::for_test();
    app.test_port().hold_saves();
    app.set_tab_style(TabStyle::Scroll);
    app.test_port().write_saves();
    app.on_settings_loaded(Settings::default(), &[]);
    assert_eq!(app.settings.tab_style(), TabStyle::Wrap);
}

// Drawing the dialog.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, Shape};
use witty_config::{Category, Kind, entries};

use super::draw::{SIDEBAR_GAP, SIDEBAR_W};
use super::numbers::{snap_float, snap_int};
use crate::app::dialog_frame::PAD;
use crate::app::test_support::{FrameIn, button, dialog_rect, shapes, shown, text, window};
use crate::settings_dialog::search::search;

/// The window most tests show the dialog in: room for its full size.
fn big() -> Rect {
    window(1600.0, 1000.0)
}

/// A dialog over `settings` with `edit` applied to it first.
fn dialog_with(settings: Settings, edit: impl FnOnce(&mut SettingsDialog)) -> Dialog {
    let mut d = SettingsDialog::new(settings, 14.0);
    edit(&mut d);
    Dialog::Settings(Box::new(d))
}

/// The open settings dialog.
fn the_dialog(app: &mut ClientApp) -> &mut SettingsDialog {
    match app.dialog.as_mut() {
        Some(Dialog::Settings(d)) => d,
        _ => panic!("the settings dialog is open"),
    }
}

/// Every text drawn in `out` with its rect on screen.
fn texts(out: &egui::FullOutput) -> Vec<(String, Rect)> {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect()
}

/// The left edge of the right pane (right of the sidebar).
fn pane_left(app: &ClientApp) -> f32 {
    dialog_rect(app).left() + PAD + SIDEBAR_W
}

/// Every text drawn in the right pane while it is scrolled from top to
/// bottom, in a window of `screen`.
fn pane_texts(app: &mut ClientApp, screen: Rect) -> Vec<String> {
    let out = app.show_dialog(screen, 4, Vec::new());
    let d = dialog_rect(app);
    let left = pane_left(app);
    let at = Pos2::new(left + 100.0, d.center().y);
    let mut seen: Vec<String> = Vec::new();
    let mut keep = |out: &egui::FullOutput| {
        for (t, r) in texts(out) {
            if r.left() >= left && d.contains_rect(r) && !seen.contains(&t) {
                seen.push(t);
            }
        }
    };
    keep(&out);
    // Until a scroll moves nothing: the bottom (the Shortcuts page is long).
    let mut last = Vec::new();
    for _ in 0..64 {
        let wheel = vec![
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -120.0),
                phase: egui::TouchPhase::Move,
                source: MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ];
        let out = app.show_dialog(screen, 1, wheel);
        keep(&out);
        let out = app.show_dialog(screen, 1, Vec::new());
        keep(&out);
        let now = texts(&out);
        if now == last {
            break;
        }
        last = now;
    }
    seen
}

/// A primary click at `pos`: the pointer moves there, then a press and a
/// release a tenth of a second apart (`show_dialog`'s second between frames
/// is too long for a click), then a frame to settle.
fn click(app: &mut ClientApp, screen: Rect, pos: Pos2) {
    app.show_dialog(screen, 1, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        let events = vec![crate::test_events::primary(pos, pressed)];
        app.frame(FrameIn::new(events).after(0.1).screen(screen));
    }
    app.show_dialog(screen, 1, Vec::new());
}

/// The control on the row labelled `label`: the right-most drawn rect on
/// the label's line, well right of it, no taller than a line or two (not
/// the scroll bar).
fn control(out: &egui::FullOutput, label: &str) -> Rect {
    let (_, l) = text(out, label);
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r)
                if r.rect.left() > l.right() + 40.0
                    && r.rect.height() < 2.0 * l.height()
                    && r.rect.top() < l.bottom()
                    && r.rect.bottom() > l.top() =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .max_by(|a, b| a.right().total_cmp(&b.right()))
        .unwrap_or_else(|| panic!("{label:?} has a control"))
}

#[test]
fn settings_fits_its_cap_and_nine_tenths_of_the_window() {
    for ((w, h), (most_w, most_h)) in [
        ((1600.0, 1000.0), (760.0, 520.0)),
        ((600.0, 400.0), (540.0, 360.0)),
    ] {
        let (app, _) = shown(dialog_with(Settings::default(), |_| {}), window(w, h));
        let d = dialog_rect(&app);
        assert!(d.width() <= most_w + 0.5, "{w}×{h}: {d:?}");
        assert!(d.height() <= most_h + 0.5, "{w}×{h}: {d:?}");
        // Its size is the cap, not its content's.
        assert!(d.width() >= most_w - 1.0, "{w}×{h}: {d:?}");
        assert!(d.height() >= most_h - 1.0, "{w}×{h}: {d:?}");
    }
}

#[test]
fn the_pane_keeps_one_clearance_from_its_scroll_bar() {
    // In the chrome's style, in a window too small for the page: the
    // shared scroll style keeps the rows clear of the bar, and the pane
    // adds no room of its own.
    let mut app = ClientApp::for_test();
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    let room = app.ctx.global_style().spacing.scroll.allocated_width();
    let first = the_first_entry_of(Settings::default());
    assert!(app.open_dialog(dialog_with(Settings::default(), |_| {})));
    let out = app.show_dialog(window(1600.0, 400.0), 8, Vec::new());
    // The pane's bar is the rightmost: the sidebar's own bar, when its
    // pills overflow too, sits left of the well.
    let track = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.fill == app.chrome.scroll_track => Some(r.rect),
            _ => None,
        })
        .max_by(|a, b| a.right().total_cmp(&b.right()))
        .expect("the pane overflows and shows its bar");
    let control = control(&out, first);
    assert!(
        control.right() <= track.left(),
        "{control:?} clear of {track:?}"
    );
    assert!(
        track.right() - control.right() <= room + 0.5,
        "one clearance of {room}: {control:?} {track:?}"
    );
}

/// The label of the first entry of the page a new dialog over `settings`
/// opens on.
fn the_first_entry_of(settings: Settings) -> &'static str {
    let d = SettingsDialog::new(settings, 14.0);
    entries()
        .iter()
        .find(|e| e.category == d.category)
        .expect("the page has entries")
        .label
}

#[test]
fn the_buttons_are_open_config_left_and_cancel_save_right() {
    let (app, out) = shown(dialog_with(Settings::default(), |_| {}), big());
    let centre = dialog_rect(&app).center().x;
    let open = button(&out, "Open config.toml");
    let cancel = button(&out, "Cancel");
    let save = button(&out, "Save");
    assert!(open.right() < centre, "{open:?}");
    assert!(cancel.right() < save.left(), "{cancel:?} {save:?}");
    assert!(cancel.left() > centre, "{cancel:?}");
}

/// Whether `label` is the name of a profile the Profiles or Shortcuts page
/// lists (the built-in profile is called "Shell", as the Shell entry is).
fn is_listed_profile(c: Category, label: &str) -> bool {
    matches!(c, Category::Profiles | Category::Shortcuts)
        && Settings::default().profiles.iter().any(|p| p.name == label)
}

#[test]
fn each_category_shows_its_entries() {
    for &c in Category::ALL {
        let mut app = ClientApp::for_test();
        assert!(app.open_dialog(dialog_with(Settings::default(), |d| d.category = c)));
        let seen = pane_texts(&mut app, big());
        for e in entries() {
            let shown = seen.iter().any(|t| t == e.label);
            if e.category == c {
                assert!(shown, "{c:?}: {:?} is shown in {seen:?}", e.label);
            } else if e.label != c.label() && !is_listed_profile(c, e.label) {
                assert!(!shown, "{c:?}: {:?} is not shown", e.label);
            }
        }
        assert!(!the_dialog(&mut app).draft.is_dirty(), "{c:?}: no edit");
    }
}

#[test]
fn a_new_terminals_entry_shows_its_pill() {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.category = Category::Terminal;
    })));
    let out = app.show_dialog(big(), 8, Vec::new());
    let (_, label) = text(&out, "Scrollback");
    // Shell's row has a pill too: take the one on Scrollback's row.
    let pill = texts(&out)
        .into_iter()
        .find(|(t, r)| {
            t == "new terminals" && label.top() < r.center().y && r.center().y < label.bottom()
        })
        .expect("a pill on Scrollback's row")
        .1;
    assert!(pill.left() > label.right(), "{label:?} {pill:?}");
    assert!(pill.left() - label.right() < 40.0, "{label:?} {pill:?}");
    let mid = pill.center().y;
    assert!(
        label.top() < mid && mid < label.bottom(),
        "{label:?} {pill:?}"
    );
}

#[test]
fn a_new_windows_entry_shows_its_pill() {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.category = Category::TabsAndWindows;
    })));
    app.show_dialog(big(), 8, Vec::new());
    // GPU is the category's last row: scroll the pane to its end.
    let at = Pos2::new(pane_left(&app) + 100.0, dialog_rect(&app).center().y);
    let wheel = vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            phase: egui::TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        },
    ];
    app.show_dialog(big(), 1, wheel);
    let out = app.show_dialog(big(), 8, Vec::new());
    let (_, label) = text(&out, "GPU");
    let (_, pill) = text(&out, "new windows");
    assert!(pill.left() > label.right(), "{label:?} {pill:?}");
    assert!(pill.left() - label.right() < 40.0, "{label:?} {pill:?}");
    let mid = pill.center().y;
    assert!(
        label.top() < mid && mid < label.bottom(),
        "{label:?} {pill:?}"
    );
}

#[test]
fn a_text_entry_edits_its_draft() {
    let word_chars = entry("selection.word_chars").expect("entry");
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.category = Category::Terminal;
    })));
    let out = app.show_dialog(big(), 8, Vec::new());
    let field = control(&out, "Word characters");
    click(&mut app, big(), field.center());
    let mut typed = vec![crate::test_events::press(egui::Key::End)];
    typed.push(Event::Text("!".to_owned()));
    app.show_dialog(big(), 2, typed);
    let want = format!("{}!", witty_config::DEFAULT_WORD_CHARS);
    assert_eq!(
        the_dialog(&mut app).draft.value(word_chars),
        SettingValue::Str(want)
    );
}

#[test]
fn a_changed_entry_shows_its_dot() {
    let ligatures = entry("font.ligatures").expect("entry");
    let on = Settings::default().font.ligatures;
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.draft.set(ligatures, SettingValue::Bool(!on));
    })));
    let out = app.show_dialog(big(), 8, Vec::new());
    let dots: Vec<Pos2> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Circle(c) => Some(c.center),
            _ => None,
        })
        .collect();
    let has_dot = |label: &str| {
        let (_, l) = text(&out, label);
        dots.iter()
            .any(|p| p.x < l.left() && p.x > l.left() - 16.0 && p.y > l.top() && p.y < l.bottom())
    };
    assert!(has_dot("Ligatures"));
    for label in ["Colour scheme", "Minimum contrast", "Font", "Font size"] {
        assert!(!has_dot(label), "{label}");
    }
}

#[test]
fn typing_a_query_lists_matches_from_every_category() {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| d.query = "tab".into())));
    let seen = pane_texts(&mut app, big());
    let found = search("tab");
    assert!(found.len() >= 2, "matches in more than one category");
    for (c, es) in &found {
        assert!(
            seen.iter().any(|t| t == c.label()),
            "{c:?} heading in {seen:?}"
        );
        for e in es {
            assert!(
                seen.iter().any(|t| t == e.label),
                "{:?} in {seen:?}",
                e.label
            );
        }
    }
    let tabs = found.iter().find(|(c, _)| *c == Category::TabsAndWindows);
    assert!(tabs.is_some_and(|(_, es)| es.len() >= 2), "{found:?}");
    for label in ["Font size", "Ligatures", "Notifications"] {
        assert!(!seen.iter().any(|t| t == label), "{label} does not match");
    }
}

#[test]
fn an_uninstalled_font_is_shown_and_kept() {
    let mut settings = Settings::default();
    settings.font.family = Some("Nope Mono".into());
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(settings, |d| {
        d.fonts = FontFamilies {
            monospace: vec!["DejaVu Sans Mono".into()],
            all: vec!["DejaVu Sans Mono".into(), "Noto Sans".into()],
        };
    })));
    let out = app.show_dialog(big(), 8, Vec::new());
    let (_, family) = text(&out, "Nope Mono");
    assert!(family.left() > pane_left(&app), "{family:?}");
    assert!(!the_dialog(&mut app).draft.is_dirty());
    assert_eq!(app.settings.get().font.family, None, "nothing previewed");
}

#[test]
fn an_edit_previews_and_discard_restores() {
    let mut app = ClientApp::for_test();
    let on = app.settings.get().font.ligatures;
    assert!(app.open_dialog(dialog_with(app.settings.get().clone(), |_| {})));
    let out = app.show_dialog(big(), 8, Vec::new());
    let toggle = control(&out, "Ligatures");
    click(&mut app, big(), toggle.center());
    assert!(the_dialog(&mut app).draft.is_dirty());
    assert_eq!(app.settings.get().font.ligatures, !on, "previewed");
    app.show_dialog(big(), 4, vec![crate::test_events::press(egui::Key::Escape)]);
    assert!(app.dialog.is_open(), "Escape asks first");
    click_button(&mut app, "Discard");
    assert!(!app.dialog.is_open(), "Discard closes");
    assert_eq!(app.settings.get().font.ligatures, on, "restored");
}

/// The left-most drawn rect on the row labelled `label`, well right of the
/// label: a slider's rail, left of its value box.
fn rail(out: &egui::FullOutput, label: &str) -> Rect {
    let (_, l) = text(out, label);
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r)
                if r.rect.left() > l.right() + 40.0
                    && r.rect.height() < 2.0 * l.height()
                    && r.rect.top() < l.bottom()
                    && r.rect.bottom() > l.top() =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("{label:?} has a control"))
}

#[test]
fn the_longest_tab_slider_previews_and_cancel_restores() {
    let mut app = ClientApp::for_test();
    let before = app.settings.get().tabs.max_width_px;
    assert_eq!(before, 525.0);
    let open = dialog_with(app.settings.get().clone(), |d| {
        d.category = Category::TabsAndWindows;
    });
    assert!(app.open_dialog(open));
    let out = app.show_dialog(big(), 8, Vec::new());
    let rail = rail(&out, "Longest tab");
    // The rail is left of the value box, both in the control column.
    assert!(
        rail.right() < control(&out, "Longest tab").left(),
        "{rail:?}"
    );
    click(
        &mut app,
        big(),
        Pos2::new(rail.left() + 1.0, rail.center().y),
    );
    assert!(the_dialog(&mut app).draft.is_dirty());
    assert_eq!(app.settings.get().tabs.max_width_px, 119.0, "previewed");
    app.show_dialog(big(), 4, vec![crate::test_events::press(egui::Key::Escape)]);
    assert!(app.dialog.is_open(), "Escape asks first");
    click_button(&mut app, "Discard");
    assert!(!app.dialog.is_open(), "Discard closes");
    assert_eq!(app.settings.get().tabs.max_width_px, before, "restored");
}

/// The text `choice` drawn on the row labelled `label`, right of it.
fn choice_on_row(out: &egui::FullOutput, label: &str, choice: &str) -> Rect {
    let (_, l) = text(out, label);
    texts(out)
        .into_iter()
        .find(|(t, r)| {
            t == choice
                && r.left() > l.right()
                && r.center().y > l.top()
                && r.center().y < l.bottom()
        })
        .map_or_else(|| panic!("{choice:?} on the row {label:?}"), |(_, r)| r)
}

#[test]
fn the_menu_bar_position_previews_and_cancel_restores() {
    use witty_config::MenuPosition;
    let mut app = ClientApp::for_test();
    app.show(crate::app::test_support::split(
        witty_protocol::SplitDir::Right,
        crate::app::test_support::term(1),
        crate::app::test_support::term(2),
    ));
    let open = dialog_with(app.settings.get().clone(), |d| {
        d.category = Category::TabsAndWindows;
    });
    assert!(app.open_dialog(open));
    // The tab settings can put Menu bar position below the fold.
    editors::scroll(&mut app, -180.0);
    let out = app.show_dialog(big(), 8, Vec::new());
    assert!(
        text(&out, "File").1.bottom() <= app.mirror.area().top(),
        "the menu bar starts at the top"
    );
    let bottom = choice_on_row(&out, "Menu bar position", "Bottom");
    click(&mut app, big(), bottom.center());
    assert!(the_dialog(&mut app).draft.is_dirty());
    assert_eq!(
        app.settings.get().menus.position,
        MenuPosition::Bottom,
        "previewed"
    );
    let out = app.show_dialog(big(), 2, Vec::new());
    let (file, area) = (text(&out, "File").1, app.mirror.area());
    assert!(
        file.top() >= area.bottom(),
        "File {file:?} is below the panes {area:?}"
    );
    app.show_dialog(big(), 4, vec![crate::test_events::press(egui::Key::Escape)]);
    assert!(app.dialog.is_open(), "Escape asks first");
    click_button(&mut app, "Discard");
    assert!(!app.dialog.is_open(), "Discard closes");
    assert_eq!(
        app.settings.get().menus.position,
        MenuPosition::Top,
        "restored"
    );
    let out = app.show_dialog(big(), 2, Vec::new());
    let (file, area) = (text(&out, "File").1, app.mirror.area());
    assert!(
        file.bottom() <= area.top(),
        "File {file:?} is back above the panes {area:?}"
    );
}

#[test]
fn the_longest_tab_slider_ends_where_the_other_controls_end() {
    for width in [525.0, 119.0, 1200.0] {
        let mut s = Settings::default();
        s.tabs.max_width_px = width;
        let open = dialog_with(s, |d| d.category = Category::TabsAndWindows);
        let (_, out) = shown(open, big());
        let (value, other) = (control(&out, "Longest tab"), control(&out, "Tab position"));
        assert!(
            (value.right() - other.right()).abs() <= 0.5,
            "{width}: the value box ends at {}, Tab position at {}",
            value.right(),
            other.right()
        );
        assert!(rail(&out, "Longest tab").right() < value.left(), "{width}");
    }
}

#[test]
fn the_longest_tab_slider_fills_quietly() {
    let open = dialog_with(Settings::default(), |d| {
        d.category = Category::TabsAndWindows;
    });
    let (app, out) = shown(open, big());
    let chrome = app.chrome;
    let (rail, value) = (rail(&out, "Longest tab"), control(&out, "Longest tab"));
    let fills: Vec<egui::Color32> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r)
                if r.rect.left() >= rail.left()
                    && r.rect.right() < value.left()
                    && r.rect.top() >= rail.top() - 0.5
                    && r.rect.bottom() <= rail.bottom() + 0.5 =>
            {
                Some(r.fill)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        fills,
        vec![chrome.field, chrome.active],
        "the rail, then its fill up to the handle"
    );
}

#[test]
fn the_longest_tab_slider_s_fill_shows_on_its_rail_and_text_reads_on_it() {
    // The fill is also the value box's text selection.
    for name in witty_config::SCHEME_NAMES {
        let c =
            crate::chrome::chrome_colors(&witty_config::scheme(name).expect("a bundled scheme"));
        // As visible as a hovered title on the bar.
        let step = crate::chrome::contrast32(c.hover, c.menu_bar) - 0.005;
        let shows = crate::chrome::contrast32(c.active, c.field);
        assert!(shows >= step, "{name}: fill on rail {shows:.3} < {step:.3}");
        for (what, text) in [("text", c.text), ("strong", c.strong)] {
            let r = crate::chrome::contrast32(text, c.active);
            assert!(r >= 4.5, "{name}: {what} on the fill is {r:.2}");
        }
    }
}

#[test]
fn numbers_snap_to_the_step_and_range() {
    // Dragging back to the file's value leaves no float noise behind.
    assert_eq!(snap_float(0.900_000_000_000_000_1, 0.1, 1.0, 0.05), 0.9);
    assert_eq!(snap_float(16.000_002, 4.0, 200.0, 0.5), 16.0);
    assert_eq!(snap_float(16.3, 4.0, 200.0, 0.5), 16.5);
    assert_eq!(snap_float(1.4, 0.1, 1.0, 0.05), 1.0);
    assert_eq!(snap_float(0.0, 0.1, 1.0, 0.05), 0.1);
    assert_eq!(snap_float(333.0, 200.0, 800.0, 10.0), 330.0);
    assert_eq!(snap_int(12_345, 0, 1_000_000, 1000), 12_000);
    assert_eq!(snap_int(2_000_000, 0, 1_000_000, 1000), 1_000_000);
    assert_eq!(snap_int(0, 1, 3600, 1), 1);
    // Every Float entry's own default survives a snap.
    let base = Settings::default();
    for e in entries() {
        if let (Kind::Float { min, max, step, .. }, SettingValue::Float(v)) =
            (e.kind, e.read(&base))
        {
            assert_eq!(snap_float(v, min, max, step), v, "{}", e.key);
        }
    }
}

// Save, Cancel and the discard prompt.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use witty_config::{FileRead, SaveOutcome};

use crate::settings_port::fake::TestPort;

mod drop_down;
mod editors;
mod keys;
mod look;
mod profiles;
mod save_after_close;
mod search;
mod shortcuts;
mod shortcuts_reset;

/// An app with the dialog open over a real writer on `dir`'s config file,
/// holding `file` if any.
fn saving_app(dir: &Path, file: Option<&str>) -> (ClientApp, PathBuf) {
    let path = dir.join("config.toml");
    if let Some(text) = file {
        std::fs::write(&path, text).expect("write the file");
    }
    let mut app = ClientApp::for_test();
    // The window takes the writer's reads after the test's own (`reload_file`).
    let wake = app.ctx.clone();
    app.test_port().attach_file(
        &path,
        app.settings.get().clone(),
        Box::new(move || wake.request_repaint()),
    );
    open(&mut app);
    (app, path)
}

/// Clicks the button labelled `label`, drawn in the last frame.
fn click_button(app: &mut ClientApp, label: &str) {
    let out = app.show_dialog(big(), 4, Vec::new());
    let at = button(&out, label).center();
    click(app, big(), at);
}

/// Waits until the writer has done everything queued before now.
fn settle(app: &ClientApp) {
    app.test_port().settle();
}

/// Shows frames until the dialog closes; false after ten seconds.
fn closes(app: &mut ClientApp) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while app.dialog.is_open() {
        if Instant::now() > end {
            return false;
        }
        settle(app);
        app.show_dialog(big(), 1, Vec::new());
    }
    true
}

/// Shows frames until the dialog holds an error; its text.
fn error_after_save(app: &mut ClientApp) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        settle(app);
        app.show_dialog(big(), 1, Vec::new());
        if let Some(e) = the_dialog(app).error.clone() {
            return e;
        }
        assert!(Instant::now() < end, "the save never answered");
    }
}

#[test]
fn save_with_no_changes_closes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    click_button(&mut app, "Save");
    assert!(!app.dialog.is_open(), "closed at once");
    settle(&app);
    assert!(!path.exists(), "nothing written");
}

#[test]
fn save_writes_the_draft_and_closes_on_ok() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    app.preview_settings();
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let text = std::fs::read_to_string(&path).expect("written");
    assert!(text.contains("style = \"scroll\""), "{text}");
    assert_eq!(
        app.settings.tab_style(),
        TabStyle::Scroll,
        "keeps the preview"
    );
}

/// Waits (at most ten seconds) for the writer's answer to the Save in
/// progress, and hands it to the app for its next frame to read.
fn await_reply(app: &mut ClientApp) {
    let held = hold_reply(app);
    release(app, &held);
}

/// The port the writer's answer is held back on: it carries the test's own
/// reloads (`reload_file`) at once and the writer's answer only at
/// [`release`]: the app keeps a Save pending until then.
type HeldReply = TestPort;

/// Holds the writer's answer to the Save in progress back from the app.
fn hold_reply(app: &mut ClientApp) -> HeldReply {
    assert!(app.settings.is_saving(), "a Save in progress");
    app.test_port().hold_file();
    app.test_port()
}

/// Waits for the held answer and passes it on, after whatever the app was
/// fed already, for the app's next frame to read.
fn release(_app: &mut ClientApp, held: &HeldReply) {
    held.release_file();
}

/// A Save of the dialog's draft pending, as `save_settings` leaves one with
/// a writer; returns the port the test sends the answer on (the app's file
/// reads).
fn pending_save(app: &mut ClientApp) -> TestPort {
    let d = the_dialog(app);
    d.saving = true;
    let (edits, base, opened) = (d.draft.edits(), d.draft.base().clone(), d.opened_font_px);
    app.settings.hold_save(edits, base, opened);
    app.test_port()
}

/// The writer thread going away: the port stops.
fn hang_up(app: &mut ClientApp) {
    app.test_port().stop();
}

/// A Save's answer after a good write: `file`, as read back.
fn written(file: Loaded) -> FileRead {
    FileRead::Saved(SaveOutcome::Written(file))
}

/// A Save's answer after a failed write: `error`, and the file read again
/// after it, `file` with no error.
fn failed(error: witty_config::ConfigError, file: Settings) -> FileRead {
    FileRead::Saved(SaveOutcome::Failed {
        error,
        file: Loaded::new(file, Vec::new()),
    })
}

/// One window frame with the dialog open (its `logic` applies the
/// watcher's reloads, its `ui` the dialog's Save reply), then the next
/// frame's `logic` alone (a hidden pass: the prefs a change sends), which
/// comes only as soon as the first frame's repaint delay says. Returns that
/// delay.
fn settings_frame(app: &mut ClientApp) -> Duration {
    let out = app.show_dialog(big(), 1, Vec::new());
    app.frame(FrameIn::idle().hidden());
    out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

/// A window mode other than `s`'s, as the file spells it.
fn other_window_mode(s: &Settings) -> &'static str {
    if s.workspaces.window_mode == witty_config::WindowMode::Switcher {
        "window"
    } else {
        "switcher"
    }
}

/// Whether the renderer has nothing to redo.
fn no_render_changes(r: &crate::app::RenderChanges) -> bool {
    !(r.colors || r.font || r.emoji || r.cursor || r.opacity || r.ligatures)
}

#[test]
fn save_applies_the_written_settings_without_a_watcher() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    app.sync_prefs();
    app.take_sent();
    let new_terminal = entry("new_terminal").expect("entry");
    let window_mode = entry("workspaces.window_mode").expect("entry");
    assert!(!new_terminal.previews && !window_mode.previews);
    let mode = other_window_mode(app.settings.get());
    // Two settings that do not preview, and one that does.
    set(&mut app, "new_terminal", SettingValue::Str("window".into()));
    set(
        &mut app,
        "workspaces.window_mode",
        SettingValue::Str(mode.into()),
    );
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    app.preview_settings();
    assert_ne!(
        new_terminal.read(app.settings.get()),
        SettingValue::Str("window".into())
    );
    // Save as its button does, with no frame after it that could take the
    // reply before the test holds it.
    app.save_settings();
    await_reply(&mut app);
    // The reply's frame asks for the next at once: its effects (the prefs,
    // the renderer's changes) are carried out there, not at the next input.
    let delay = settings_frame(&mut app);
    assert!(!app.dialog.is_open(), "closes on the writer's reply");
    assert_eq!(delay, Duration::ZERO, "a repaint at once");
    let file = read_back(&path);
    assert_eq!(
        new_terminal.read(app.settings.get()),
        SettingValue::Str("window".into())
    );
    assert_eq!(
        window_mode.read(app.settings.get()),
        SettingValue::Str(mode.into())
    );
    assert_eq!(
        *app.settings.get(),
        file,
        "the window shows what was written"
    );
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
    let prefs: Vec<_> = app
        .take_sent()
        .into_iter()
        .filter(|m| matches!(m, ClientMsg::SetPrefs(_)))
        .collect();
    assert_eq!(
        prefs,
        [ClientMsg::SetPrefs(prefs_of(&file))],
        "the saved prefs, once"
    );
    // The watcher's reload of the same file, after the reply, changes
    // nothing that matters: no redraw work, no second SetPrefs.
    app.render_changes = crate::app::RenderChanges::default();
    app.reload_file(file.clone());
    settings_frame(&mut app);
    assert_eq!(*app.settings.get(), file);
    assert!(no_render_changes(&app.render_changes));
    assert_eq!(app.take_sent(), [] as [ClientMsg; 0], "no second SetPrefs");
    // Reopening the dialog shows the saved values.
    open(&mut app);
    assert_eq!(
        new_terminal.read(the_dialog(&mut app).draft.base()),
        SettingValue::Str("window".into())
    );
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

#[test]
fn an_older_reload_around_a_save_ends_on_the_saved_settings() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    let before = app.settings.get().clone();
    let new_terminal = entry("new_terminal").expect("entry");
    set(&mut app, "new_terminal", SettingValue::Str("window".into()));
    // Save as its button does, with no frame after it that could take the
    // answer before the test holds it.
    app.save_settings();
    let held = hold_reply(&mut app);
    // The file was read before the Save wrote it: that read is sent before
    // the Save's answer, and both arrive in one frame, in that order, so
    // the answer wins.
    app.reload_file(before.clone());
    release(&mut app, &held);
    settings_frame(&mut app);
    assert!(!app.dialog.is_open());
    let file = read_back(&path);
    assert_eq!(*app.settings.get(), file);
    // Arriving in a later frame it is applied, as any reload is; the
    // watcher's reload of the Save's own write follows it and wins.
    app.reload_file(before.clone());
    settings_frame(&mut app);
    assert_eq!(*app.settings.get(), before);
    app.reload_file(file.clone());
    settings_frame(&mut app);
    assert_eq!(
        new_terminal.read(app.settings.get()),
        SettingValue::Str("window".into())
    );
}

#[test]
fn a_newer_reload_after_a_saves_read_back_wins() {
    // #337: the Save's read-back, then a reload of a newer outside edit,
    // both taken in one frame: the window ends on the newer file.
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    set(&mut app, "new_terminal", SettingValue::Str("window".into()));
    app.save_settings();
    await_reply(&mut app);
    let mut newer = read_back(&path);
    newer.tabs.style = TabStyle::Scroll;
    app.reload_file(newer.clone());
    settings_frame(&mut app);
    assert!(!app.dialog.is_open(), "the Save closed its dialog");
    assert!(!app.settings.is_saving());
    assert_eq!(*app.settings.get(), newer, "the newer file wins");
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
}

#[test]
fn a_pending_save_keeps_the_dialog_open_and_disables_save() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    let tx = pending_save(&mut app);
    // Save is disabled: a click on it starts nothing.
    let out = app.show_dialog(big(), 4, Vec::new());
    let at = button(&out, "Save").center();
    click(&mut app, big(), at);
    assert!(app.dialog.is_open());
    assert!(the_dialog(&mut app).saving);
    assert!(app.settings.is_saving());
    assert!(the_dialog(&mut app).error.is_none());
    let mut saved = app.settings.get().clone();
    saved.tabs.style = TabStyle::Scroll;
    tx.send(written(Loaded::new(saved, Vec::new())));
    app.show_dialog(big(), 1, Vec::new());
    assert!(!app.dialog.is_open(), "closes on Ok");
    assert_eq!(
        app.settings.tab_style(),
        TabStyle::Scroll,
        "the file read back applies"
    );
}

#[test]
fn a_save_reply_asks_for_the_next_frame_at_once() {
    // A reply with no wake from a writer: the app itself must ask for the
    // frame that carries out what the reply changed (`logic`'s prefs, the
    // renderer's changes), not wait for the next input.
    let delay = |out: &egui::FullOutput| out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    let tx = pending_save(&mut app);
    // Frames until the dialog is settled and asks for nothing but the
    // pending Save's backstop.
    let out = app.show_dialog(big(), 6, Vec::new());
    assert!(delay(&out) > Duration::ZERO, "{:?}", delay(&out));
    let mut saved = app.settings.get().clone();
    saved.tabs.style = TabStyle::Scroll;
    tx.send(written(Loaded::new(saved, Vec::new())));
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(!app.dialog.is_open());
    assert_eq!(delay(&out), Duration::ZERO);
}

#[test]
fn a_saved_file_that_reads_back_with_errors_shows_them() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    let tx = pending_save(&mut app);
    let mut saved = app.settings.get().clone();
    saved.tabs.style = TabStyle::Scroll;
    let error = load_error(3, "font", "font.size_px 999 is out of range");
    let text = SettingsFileError::from(&error);
    tx.send(written(Loaded::new(saved, vec![error])));
    app.show_dialog(big(), 1, Vec::new());
    // The write succeeded, so the dialog closes and the file applies; the
    // read back has an error as a reload can, so it is shown as one.
    assert!(!app.dialog.is_open());
    assert_eq!(
        app.settings.tab_style(),
        TabStyle::Scroll,
        "the rest applies"
    );
    assert_eq!(app.settings.errors(), std::slice::from_ref(&text));
    let notice = app.notice.as_ref().map(|(n, _)| n.clone());
    assert_eq!(notice, Some(super::super::notice::settings_errors(&[text])));
}

#[test]
fn a_stopped_writer_is_an_error() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    let port = app.test_port();
    // No writer at all.
    assert!(app.settings.drop_port());
    click_button(&mut app, "Save");
    app.show_dialog(big(), 1, Vec::new());
    let e = the_dialog(&mut app).error.clone().expect("an error");
    assert!(e.contains("writer stopped"), "{e}");
    assert!(!the_dialog(&mut app).saving);
    assert!(!app.settings.is_saving());
    // A writer that goes away before it answers.
    app.settings.set_port(Box::new(port));
    the_dialog(&mut app).error = None;
    pending_save(&mut app);
    hang_up(&mut app);
    app.show_dialog(big(), 1, Vec::new());
    assert!(!app.settings.is_saving());
    let d = the_dialog(&mut app);
    assert!(!d.saving);
    assert!(
        d.error
            .as_deref()
            .is_some_and(|e| e.contains("writer stopped"))
    );
}

#[test]
fn a_writer_found_gone_is_let_go_once() {
    // The port stops with no Save pending (its thread ended): the window
    // lets go of it, so the warning is logged once and a later Save is
    // refused at once.
    let mut app = ClientApp::for_test();
    hang_up(&mut app);
    settings_frame(&mut app);
    assert!(app.settings.port().is_none(), "let go");
    settings_frame(&mut app);
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    click_button(&mut app, "Save");
    assert!(!app.settings.is_saving());
    let e = the_dialog(&mut app).error.clone().expect("an error");
    assert!(e.contains("writer stopped"), "{e}");
}

#[test]
fn a_save_error_keeps_the_dialog_and_the_draft() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, _) = saving_app(dir.path(), Some("[font\n"));
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    click_button(&mut app, "Save");
    let e = error_after_save(&mut app);
    assert!(e.contains("config.toml:"), "{e}");
    assert!(
        e.split("config.toml:")
            .nth(1)
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())),
        "a line number: {e}"
    );
    assert!(app.dialog.is_open());
    assert!(the_dialog(&mut app).draft.is_dirty());
    assert!(
        !the_dialog(&mut app).saving && !app.settings.is_saving(),
        "Save is enabled again"
    );
    let out = app.show_dialog(big(), 2, Vec::new());
    text(&out, &e);
}

#[test]
fn save_succeeds_beside_an_error_elsewhere() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bad = "[keys]\n# mine\nnew_tab = \"ctrl+\" # broken\n";
    let (mut app, path) = saving_app(dir.path(), Some(bad));
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let text = std::fs::read_to_string(&path).expect("written");
    assert!(text.starts_with(bad), "the bad table is untouched: {text}");
    assert!(text.contains("style = \"scroll\""), "{text}");
}

#[test]
fn save_into_a_table_that_stays_broken_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bad = "[tabs]\nstyle = \"nope\"\nposition = \"nope\"\n";
    let (mut app, path) = saving_app(dir.path(), Some(bad));
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    click_button(&mut app, "Save");
    let e = error_after_save(&mut app);
    assert!(e.contains("config.toml:"), "{e}");
    assert!(app.dialog.is_open());
    assert_eq!(std::fs::read_to_string(&path).expect("read"), bad);
}

#[test]
fn escape_with_changes_asks_and_keep_editing_returns() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    app.show_dialog(big(), 4, vec![crate::test_events::press(egui::Key::Escape)]);
    assert!(app.dialog.is_open());
    let out = app.show_dialog(big(), 2, Vec::new());
    text(&out, "Discard changes?");
    button(&out, "Discard");
    click(&mut app, big(), button(&out, "Keep editing").center());
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(app.dialog.is_open());
    assert!(!the_dialog(&mut app).confirm_discard);
    assert!(the_dialog(&mut app).draft.is_dirty());
    assert!(!texts(&out).iter().any(|(t, _)| t == "Discard changes?"));
}

#[test]
fn escape_on_the_prompt_keeps_editing() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    app.show_dialog(big(), 4, vec![crate::test_events::press(egui::Key::Escape)]);
    assert!(the_dialog(&mut app).confirm_discard);
    app.show_dialog(big(), 2, vec![crate::test_events::press(egui::Key::Escape)]);
    assert!(app.dialog.is_open());
    assert!(!the_dialog(&mut app).confirm_discard);
    assert!(the_dialog(&mut app).draft.is_dirty());
}

#[test]
fn discard_restores_this_window() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(
        &mut app,
        "colors.scheme",
        SettingValue::Str("gruvbox-dark".into()),
    );
    app.preview_settings();
    assert_eq!(app.settings.get().colors.name(), "gruvbox-dark");
    app.show_dialog(big(), 4, vec![crate::test_events::press(egui::Key::Escape)]);
    click_button(&mut app, "Discard");
    assert!(!app.dialog.is_open());
    assert_eq!(app.settings.get().colors.name(), "crisp-dark");
}

#[test]
fn cancel_with_changes_asks_too() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    click_button(&mut app, "Cancel");
    assert!(the_dialog(&mut app).confirm_discard);
}

#[test]
fn escape_without_changes_closes() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    app.show_dialog(big(), 4, vec![crate::test_events::press(egui::Key::Escape)]);
    assert!(!app.dialog.is_open());
}

#[test]
fn enter_commits_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    app.show_dialog(big(), 4, vec![crate::test_events::press(egui::Key::Enter)]);
    settle(&app);
    assert!(app.dialog.is_open());
    assert!(!app.settings.is_saving(), "no batch queued");
    assert!(the_dialog(&mut app).draft.is_dirty());
    assert!(!path.exists(), "nothing written");
}

#[test]
fn an_invalid_file_shows_a_banner_and_keeps_the_draft() {
    let mut app = ClientApp::for_test();
    app.settings
        .set_errors(vec!["config.toml:3:1: expected a value".into()]);
    open(&mut app);
    set(&mut app, "tabs.style", SettingValue::Str("scroll".into()));
    let out = app.show_dialog(big(), 4, Vec::new());
    text(
        &out,
        "config.toml has an error; a change elsewhere in the file still saves, a change to a table or setting listed here is refused:",
    );
    let (_, banner) = text(&out, "config.toml:3:1: expected a value");
    assert!(
        banner.left() > pane_left(&app),
        "above the pages: {banner:?}"
    );
    assert!(the_dialog(&mut app).draft.is_dirty());
    // A failed Save's error goes with the next good reload too.
    the_dialog(&mut app).error = Some("config.toml:9:9: other".into());
    let out = app.show_dialog(big(), 2, Vec::new());
    text(&out, "Not saved:");
    // A good reload clears both.
    let new = app.settings.get().clone();
    app.on_settings_loaded(new, &[]);
    assert_eq!(app.settings.errors(), Vec::<SettingsFileError>::new());
    assert!(the_dialog(&mut app).error.is_none());
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(
        !texts(&out)
            .iter()
            .any(|(t, _)| t.contains("expected a value")
                || t.contains("other")
                || t == "Not saved:")
    );
}

/// A load error at `line` in `config.toml`, costing `key`.
fn load_error(line: usize, key: &str, message: &str) -> witty_config::ConfigError {
    witty_config::ConfigError::Invalid {
        path: "config.toml".into(),
        line,
        col: 1,
        key: Some(key.to_owned()),
        message: message.to_owned(),
    }
}

#[test]
fn a_reload_with_errors_applies_the_rest_and_keeps_the_banner() {
    let mut app = ClientApp::for_test();
    let feed = app.feed_settings();
    let mut new = app.settings.get().clone();
    new.tabs.style = TabStyle::Scroll;
    let errors = vec![
        load_error(3, "font", "font.size_px 999 is out of range"),
        load_error(9, "window", "window.opacity 7 is out of range"),
    ];
    feed.send(FileRead::Reload(Loaded::new(new, errors)));
    app.reload_settings();
    // The rest applies; applying clears the banner, so the errors come after.
    assert_eq!(app.settings.get().tabs.style, TabStyle::Scroll);
    assert_eq!(app.settings.tab_style(), TabStyle::Scroll);
    let kept: Vec<&str> = app
        .settings
        .errors()
        .iter()
        .map(SettingsFileError::text)
        .collect();
    assert_eq!(
        kept,
        [
            "config.toml:3:1: font.size_px 999 is out of range",
            "config.toml:9:1: window.opacity 7 is out of range",
        ]
    );
    let (notice, _) = app.notice.clone().expect("a notice");
    assert_eq!(
        notice,
        "The settings file has 2 errors; the first: config.toml:3:1: font.size_px 999 is out of range"
    );
    // The banner lists both.
    open(&mut app);
    let out = app.show_dialog(big(), 4, Vec::new());
    text(
        &out,
        "config.toml has 2 errors; a change elsewhere in the file still saves, a change to a table or setting listed here is refused:",
    );
    text(&out, "config.toml:3:1: font.size_px 999 is out of range");
    text(&out, "config.toml:9:1: window.opacity 7 is out of range");
    // A reload with none clears it.
    let same = app.settings.get().clone();
    feed.send(FileRead::Reload(Loaded::new(same, Vec::new())));
    app.reload_settings();
    assert_eq!(app.settings.errors(), Vec::<SettingsFileError>::new());
    let out = app.show_dialog(big(), 2, Vec::new());
    // The banner's lines are gone (the window's notice of the first reload
    // still names one error, inside its own sentence).
    assert!(!texts(&out).iter().any(|(t, _)| t
        == "config.toml:3:1: font.size_px 999 is out of range"
        || t == "config.toml:9:1: window.opacity 7 is out of range"
        || t.starts_with("config.toml has")));
}

#[test]
fn a_refused_save_says_why_beside_the_banner() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bad = "[font]\nsize_px = 999\n";
    let (mut app, path) = saving_app(dir.path(), Some(bad));
    // The banner holds the very error the refused Save returns.
    let e = witty_config::edit_text(
        &path,
        bad,
        &[witty_config::entry("font.family")
            .expect("entry")
            .edit(&SettingValue::Str("X".into()))],
    )
    .expect_err("refused")
    .to_string();
    app.settings
        .set_errors(vec![SettingsFileError::from(e.as_str())]);
    set(&mut app, "font.family", SettingValue::Str("X".into()));
    click_button(&mut app, "Save");
    let got = error_after_save(&mut app);
    assert!(got.contains("font.size_px"), "{got}");
    let out = app.show_dialog(big(), 2, Vec::new());
    text(&out, "Not saved:");
}

#[test]
fn the_sidebar_stops_a_gap_short_of_the_page() {
    let mut app = ClientApp::for_test();
    open(&mut app);
    let out = app.show_dialog(big(), 4, Vec::new());
    let pane = pane_left(&app);
    let right = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r) => Some(r.rect),
            _ => None,
        })
        .filter(|r| r.right() <= pane + 2.0 && r.width() > 100.0)
        .map(|r| r.right())
        .fold(f32::MIN, f32::max);
    assert!(right > f32::MIN, "the search box is drawn");
    assert!(
        right <= pane - SIDEBAR_GAP + 2.0,
        "sidebar right {right} vs page {pane}"
    );
}

#[test]
fn a_reload_with_errors_keeps_each_error_s_key() {
    let mut app = ClientApp::for_test();
    let feed = app.feed_settings();
    let mut new = app.settings.get().clone();
    new.tabs.style = TabStyle::Scroll;
    let errors = vec![
        load_error(3, "font", "font.size_px 999 is out of range"),
        load_error(9, "window", "window.opacity 7 is out of range"),
    ];
    feed.send(FileRead::Reload(Loaded::new(new, errors)));
    app.reload_settings();
    let kept = app.settings.errors();
    let keys: Vec<Option<&str>> = kept.iter().map(SettingsFileError::key).collect();
    assert_eq!(keys, [Some("font"), Some("window")]);
    assert!(has_error_in(kept, "font"));
    assert!(!has_error_in(kept, "keys"));
}

#[test]
fn an_error_at_start_keeps_its_key() {
    let mut app = ClientApp::for_test();
    let error = load_error(3, "keys", "keys.copy is not a chord");
    app.take_startup_errors(vec![SettingsFileError::from(&error)]);
    assert!(has_error_in(app.settings.errors(), "keys"));
    open(&mut app);
    let out = app.show_dialog(big(), 4, Vec::new());
    text(&out, "config.toml:3:1: keys.copy is not a chord");
}

#[test]
fn a_file_invalid_at_start_shows_the_banner() {
    let mut app = ClientApp::for_test();
    app.take_startup_errors(vec!["config.toml:3:1: expected a value".into()]);
    open(&mut app);
    let out = app.show_dialog(big(), 4, Vec::new());
    text(
        &out,
        "config.toml has an error; a change elsewhere in the file still saves, a change to a table or setting listed here is refused:",
    );
    let (_, banner) = text(&out, "config.toml:3:1: expected a value");
    assert!(
        banner.left() > pane_left(&app),
        "above the pages: {banner:?}"
    );
}

#[test]
fn open_config_sends_a_new_tab_launch() {
    let mut app = ClientApp::for_test();
    app.settings_path = std::path::PathBuf::from("/x/config.toml");
    open(&mut app);
    app.take_sent();
    click_button(&mut app, "Open config.toml");
    let launches: Vec<_> = app
        .take_sent()
        .into_iter()
        .filter(|m| matches!(m, ClientMsg::Launch { .. }))
        .collect();
    assert_eq!(launches.len(), 1, "{launches:?}");
    let ClientMsg::Launch { spec, place } = &launches[0] else {
        unreachable!()
    };
    assert_eq!(*place, witty_protocol::LaunchPlace::NewTab);
    assert_eq!(
        *spec,
        crate::settings_dialog::open_config::open_config_launch(std::path::Path::new(
            "/x/config.toml"
        ))
        .expect("within the caps")
    );
    assert!(
        matches!(app.dialog.as_ref(), Some(Dialog::Settings(_))),
        "stays open"
    );
}

#[test]
fn open_config_with_no_live_connection_shows_a_notice() {
    // No connection: the launch would be dropped.
    let mut app = ClientApp::for_test_offline();
    open(&mut app);
    click_button(&mut app, "Open config.toml");
    let notice = app.notice.as_ref().map(|(text, _)| text.as_str());
    assert_eq!(notice, Some(NOT_CONNECTED_FOR_CONFIG));
    assert!(
        matches!(app.dialog.as_ref(), Some(Dialog::Settings(_))),
        "stays open"
    );
}

/// How many banner lines are config errors, and the "and N more" line if any.
fn banner_lines(n: usize) -> (usize, Vec<String>) {
    let mut app = ClientApp::for_test();
    app.settings.set_errors(
        (1..=n)
            .map(|i| {
                SettingsFileError::from(format!("config.toml:{i}:1: error number {i}").as_str())
            })
            .collect(),
    );
    open(&mut app);
    let out = app.show_dialog(big(), 4, Vec::new());
    let all = texts(&out);
    let listed = all
        .iter()
        .filter(|(t, _)| t.starts_with("config.toml:") && t.contains("error number"))
        .count();
    let more = all
        .iter()
        .filter(|(t, _)| t.starts_with("and ") && t.ends_with(" more"))
        .map(|(t, _)| t.clone())
        .collect();
    (listed, more)
}

#[test]
fn the_banner_shows_ten_errors_then_a_count() {
    let (listed, more) = banner_lines(12);
    assert_eq!((listed, more), (10, vec!["and 2 more".to_owned()]));
}

#[test]
fn the_banner_with_ten_errors_has_no_count_line() {
    let (listed, more) = banner_lines(10);
    assert_eq!((listed, more), (10, Vec::new()));
}

#[test]
fn login_start_is_explicit_and_independent_of_config_edits() {
    let mut app = ClientApp::for_test();
    let port = crate::settings_port::fake::TestPort::default();
    port.offer_login_start();
    app.settings.set_port(Box::new(port.clone()));
    app.open_settings();
    the_dialog(&mut app).category = Category::Workspaces;
    assert!(!port.login_enabled());
    for expected in [true, false] {
        let out = app.show_dialog(big(), 8, Vec::new());
        let (_, label) = text(&out, "Start Witty server at login");
        click(&mut app, big(), label.center());
        assert_eq!(port.login_enabled(), expected);
        assert!(!the_dialog(&mut app).draft.is_dirty());
    }
}
