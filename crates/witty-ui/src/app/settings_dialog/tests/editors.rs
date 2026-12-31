//! The Shell and Open files in rows: text fields whose text is kept as typed,
//! a message under each, and Save held back while a text has a problem. The
//! Fallback fonts row: an ordered list with ↑ ↓ × per font and "+ Add font".

use egui::{Event, Key, Modifiers, Rect, Shape};

use super::*;
use crate::app::test_support::text;
use crate::test_events::{press, press_with};

/// The message for an unclosed quote in a command.
const UNCLOSED: &str = "An unclosed quote, or a backslash at the end";

fn list(words: &[&str]) -> SettingValue {
    SettingValue::List(words.iter().map(|w| (*w).to_owned()).collect())
}

fn shell() -> &'static witty_config::Entry {
    entry("shell").expect("entry")
}

/// An app with the dialog open on the Terminal page over `settings`, the
/// login shell being `login_shell`.
fn terminal_app(settings: Settings, login_shell: Option<&str>) -> ClientApp {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(settings, |d| {
        d.category = Category::Terminal;
        d.login_shell = login_shell.map(str::to_owned);
    })));
    app
}

/// A wheel of `dy` points (negative: down) with the pointer at `at`.
pub(super) fn wheel_at(at: Pos2, dy: f32) -> Vec<Event> {
    vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        },
    ]
}

/// A page scroll far enough to reach the page's end.
pub(super) const TO_END: f32 = -5000.0;
/// A page scroll far enough to reach the page's top.
const TO_TOP: f32 = 5000.0;

/// Scrolls the page by `dy` points (negative: down), then lets it settle.
pub(super) fn scroll(app: &mut ClientApp, dy: f32) {
    app.show_dialog(big(), 2, Vec::new());
    let d = dialog_rect(app);
    let at = Pos2::new(pane_left(app) + 100.0, d.center().y);
    app.show_dialog(big(), 1, wheel_at(at, dy));
    app.show_dialog(big(), 2, Vec::new());
}

/// The text field on the row labelled `label`, in view.
fn field(app: &mut ClientApp, label: &str) -> Rect {
    // Open files in is at the page's end, Shell near its top.
    let dy = if label == "Open files in" {
        TO_END
    } else {
        TO_TOP
    };
    scroll(app, dy);
    let out = app.show_dialog(big(), 2, Vec::new());
    control(&out, label)
}

/// Clicks into the field on the row labelled `label` and gives it `events`;
/// the frame's output.
fn type_into(app: &mut ClientApp, label: &str, events: Vec<Event>) -> egui::FullOutput {
    let at = field(app, label).center();
    click(app, big(), at);
    app.show_dialog(big(), 2, events)
}

/// Selects the whole text of the focused field, then types `t` over it
/// (nothing typed for an empty `t`: the text is deleted).
pub(super) fn replace_with(t: &str) -> Vec<Event> {
    let mut events = vec![press_with(Key::A, Modifiers::COMMAND)];
    if t.is_empty() {
        events.push(press(Key::Backspace));
    } else {
        events.push(Event::Text(t.to_owned()));
    }
    events
}

/// Whether a text holding `part` is drawn in `out`.
pub(super) fn drawn(out: &egui::FullOutput, part: &str) -> bool {
    texts(out).iter().any(|(t, _)| t.contains(part))
}

#[test]
fn the_terminal_page_shows_the_shell_and_open_files_rows() {
    let mut app = terminal_app(Settings::default(), Some("/bin/test-sh"));
    let seen = pane_texts(&mut app, big());
    for t in ["Shell", "Open files in", "Automatic"] {
        assert!(seen.iter().any(|s| s == t), "{t:?} in {seen:?}");
    }
    assert!(
        seen.iter().any(|s| s == "Your login shell (/bin/test-sh)"),
        "{seen:?}"
    );
    assert!(
        !seen
            .iter()
            .any(|s| s == "The shell command is in config.toml."),
        "{seen:?}"
    );
    let mut app = terminal_app(Settings::default(), None);
    let seen = pane_texts(&mut app, big());
    assert!(seen.iter().any(|s| s == "Your login shell"), "{seen:?}");
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

#[test]
fn typing_a_shell_command_edits_the_draft_as_words() {
    let mut app = terminal_app(Settings::default(), None);
    type_into(&mut app, "Shell", vec![Event::Text("fish -l 'a b'".into())]);
    assert_eq!(
        the_dialog(&mut app).draft.value(shell()),
        list(&["fish", "-l", "a b"])
    );
    let out = app.show_dialog(big(), 2, Vec::new());
    text(&out, "fish -l 'a b'");
    // The text stays as typed, not joined back from the words.
    type_into(&mut app, "Shell", replace_with("fish  -l \"a b\""));
    assert_eq!(
        the_dialog(&mut app).draft.value(shell()),
        list(&["fish", "-l", "a b"])
    );
    let out = app.show_dialog(big(), 2, Vec::new());
    text(&out, "fish  -l \"a b\"");
}

#[test]
fn an_invalid_text_shows_the_message_and_moves_nothing() {
    let mut app = terminal_app(Settings::default(), None);
    let out = app.show_dialog(big(), 8, Vec::new());
    let (_, before) = text(&out, "Scrollback");
    let out = type_into(&mut app, "Shell", vec![Event::Text("zsh '".into())]);
    assert!(drawn(&out, UNCLOSED), "the message is drawn");
    assert_eq!(text(&out, "Scrollback").1, before, "the row below stays");
    assert!(!the_dialog(&mut app).draft.is_dirty());
    let out = app.show_dialog(big(), 2, vec![Event::Text("'".into())]);
    assert!(!drawn(&out, UNCLOSED), "the message is gone");
    assert_eq!(text(&out, "Scrollback").1, before, "the row below stays");
    assert_eq!(
        the_dialog(&mut app).draft.value(shell()),
        list(&["zsh", ""])
    );
}

/// Runs a frame with no input; whether the frame before it asked for it
/// from the text field's code (egui's `repaint_causes` are the last
/// frame's).
fn the_field_asked_for_a_frame(app: &mut ClientApp) -> bool {
    app.show_dialog(big(), 1, Vec::new());
    app.ctx
        .repaint_causes()
        .iter()
        .any(|c| std::path::Path::new(c.file).ends_with("settings_dialog/editors.rs"))
}

#[test]
fn a_problem_that_comes_or_goes_asks_for_the_next_frame() {
    // The border is chosen before the text is parsed: the frame after a
    // keystroke draws it, so that frame must come without more input.
    let mut app = terminal_app(Settings::default(), None);
    type_into(&mut app, "Shell", vec![Event::Text("zsh".into())]);
    assert!(!the_field_asked_for_a_frame(&mut app), "no problem came");
    app.show_dialog(big(), 1, vec![Event::Text(" '".into())]);
    assert!(the_field_asked_for_a_frame(&mut app), "a problem came");
    assert!(!the_field_asked_for_a_frame(&mut app), "nothing changed");
    app.show_dialog(big(), 1, vec![Event::Text("x".into())]);
    assert!(!the_field_asked_for_a_frame(&mut app), "the problem stayed");
    app.show_dialog(big(), 1, vec![Event::Text("'".into())]);
    assert!(the_field_asked_for_a_frame(&mut app), "the problem went");
    let out = app.show_dialog(big(), 1, Vec::new());
    assert!(!drawn(&out, UNCLOSED));
    assert_eq!(
        the_dialog(&mut app).draft.value(shell()),
        list(&["zsh", "x"])
    );
}

#[test]
fn save_is_disabled_while_a_field_is_invalid() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = saving_app(dir.path(), None);
    the_dialog(&mut app).category = Category::Terminal;
    type_into(&mut app, "Shell", vec![Event::Text("zsh '".into())]);
    let out = app.show_dialog(big(), 2, Vec::new());
    let at = button(&out, "Save").center();
    app.show_dialog(big(), 1, vec![Event::PointerMoved(at)]);
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(
        drawn(&out, "Shell has an error: fix it to save"),
        "the disabled Save says why"
    );
    click_button(&mut app, "Save");
    settle(&app);
    assert!(app.dialog.is_open(), "Save is disabled");
    assert!(!path.exists(), "nothing written");
    // From another page too.
    the_dialog(&mut app).category = Category::Appearance;
    click_button(&mut app, "Save");
    settle(&app);
    assert!(app.dialog.is_open(), "Save is disabled on Appearance");
    assert!(!path.exists(), "nothing written");
    // And called directly.
    app.save_settings();
    assert!(!app.settings.is_saving(), "save_settings sends nothing");
    assert!(app.dialog.is_open());
    // The case the rule is for: a valid value already in the draft, which
    // a Save would write, under a text that no longer stands for it.
    the_dialog(&mut app).category = Category::Terminal;
    type_into(&mut app, "Shell", replace_with("fish"));
    assert_eq!(the_dialog(&mut app).draft.value(shell()), list(&["fish"]));
    app.show_dialog(big(), 2, vec![Event::Text(" '".into())]);
    let shell_problem = the_dialog(&mut app)
        .fields
        .problem(shell())
        .map(str::to_owned);
    assert_eq!(shell_problem.as_deref(), Some(UNCLOSED));
    assert_eq!(the_dialog(&mut app).draft.value(shell()), list(&["fish"]));
    app.save_settings();
    settle(&app);
    assert!(!app.settings.is_saving(), "save_settings sends nothing");
    assert!(app.dialog.is_open());
    assert!(!path.exists(), "nothing written");
    // Closing the quote lets it save.
    let at = field(&mut app, "Shell").center();
    click(&mut app, big(), at);
    app.show_dialog(big(), 2, vec![press(Key::End), Event::Text("'".into())]);
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    assert_eq!(
        read_back(&path).shell,
        Some(vec!["fish".into(), String::new()])
    );
}

#[test]
fn an_untouched_field_makes_no_edit() {
    let mut settings = Settings::default();
    settings.shell = Some(vec![
        "/opt/my tools/sh".into(),
        "it's".into(),
        String::new(),
    ]);
    settings.links.editor = "auto".into();
    let mut app = terminal_app(settings, None);
    for (label, background) in [
        ("Shell", "Scrollback"),
        ("Open files in", "Editor runs in a tab"),
    ] {
        let at = field(&mut app, label).center();
        click(&mut app, big(), at);
        let out = app.show_dialog(big(), 2, Vec::new());
        let (_, away) = text(&out, background);
        click(&mut app, big(), away.center());
        assert!(!the_dialog(&mut app).draft.is_dirty(), "{label}");
    }
}

/// An app with the dialog open on the Terminal page over a real writer on
/// `dir`'s config file holding `file`, which the window has loaded.
fn terminal_saving_app(dir: &Path, file: &str) -> (ClientApp, PathBuf) {
    let (mut app, path) = saving_app(dir, Some(file));
    app.on_settings_loaded(read_back(&path), &[]);
    the_dialog(&mut app).category = Category::Terminal;
    (app, path)
}

#[test]
fn save_writes_the_shell_and_the_editor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = "shell = [\"zsh\"] # mine\n\n[links]\neditor = \"nvim +{line} {file}\"\n";
    let (mut app, path) = terminal_saving_app(dir.path(), file);
    type_into(&mut app, "Shell", replace_with("fish -l"));
    type_into(&mut app, "Open files in", replace_with(""));
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let written = std::fs::read_to_string(&path).expect("written");
    assert!(
        written.contains("shell = [\"fish\", \"-l\"] # mine"),
        "{written}"
    );
    assert!(!written.contains("editor"), "{written}");
    let back = read_back(&path);
    assert_eq!(back.shell, Some(vec!["fish".into(), "-l".into()]));
    assert_eq!(back.links.editor, "auto");
}

#[test]
fn blank_shell_removes_the_key_on_save() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut app, path) = terminal_saving_app(dir.path(), "shell = [\"zsh\"]\n");
    type_into(&mut app, "Shell", replace_with(""));
    assert_eq!(the_dialog(&mut app).draft.value(shell()), list(&[]));
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let written = std::fs::read_to_string(&path).expect("written");
    assert!(!written.contains("shell"), "{written}");
    assert_eq!(read_back(&path).shell, None);
}

#[test]
fn a_reload_under_an_invalid_text_keeps_it() {
    let mut app = terminal_app(Settings::default(), None);
    type_into(&mut app, "Shell", vec![Event::Text("zsh '".into())]);
    let mut file = Settings::default();
    file.shell = Some(vec!["nu".into()]);
    file.links.editor = "hx {file}".into();
    app.on_settings_loaded(file, &[]);
    let seen = pane_texts(&mut app, big());
    assert!(seen.iter().any(|t| t == "zsh '"), "{seen:?}");
    assert!(seen.iter().any(|t| t == UNCLOSED), "{seen:?}");
    assert!(seen.iter().any(|t| t == "hx {file}"), "{seen:?}");
    assert!(!seen.iter().any(|t| t == "nu"), "{seen:?}");
}

#[test]
fn closing_with_an_invalid_text_asks_first() {
    for how in ["Escape", "Cancel"] {
        let mut app = terminal_app(Settings::default(), None);
        type_into(&mut app, "Shell", vec![Event::Text("zsh '".into())]);
        assert!(!the_dialog(&mut app).draft.is_dirty(), "{how}");
        if how == "Escape" {
            // The first Escape is the focused field's; the second closes.
            app.show_dialog(big(), 4, vec![press(Key::Escape)]);
            assert!(app.dialog.is_open(), "the field took Escape");
            assert!(!drawn(
                &app.show_dialog(big(), 1, Vec::new()),
                "Discard changes?"
            ));
            app.show_dialog(big(), 1, vec![press(Key::Escape)]);
        } else {
            click_button(&mut app, "Cancel");
        }
        assert!(app.dialog.is_open(), "{how} asks first");
        let out = app.show_dialog(big(), 2, Vec::new());
        assert!(drawn(&out, "Discard changes?"), "{how}");
        // Keep editing gives the text back as typed.
        click(&mut app, big(), button(&out, "Keep editing").center());
        let seen = pane_texts(&mut app, big());
        assert!(seen.iter().any(|t| t == "zsh '"), "{how}: {seen:?}");
    }
}

/// The text shapes in `out` whose whole text is `t`, as drawn: the glyphs
/// their rows hold (a cut text ends in "…"), and whether it was cut.
fn drawn_as(out: &egui::FullOutput, t: &str) -> Vec<(String, bool, Rect)> {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(x) if x.galley.text() == t => Some((
                x.galley.rows.iter().map(|r| r.text()).collect(),
                x.galley.elided,
                x.galley.rect.translate(x.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn a_long_message_is_cut_and_shown_whole_on_hover() {
    let mut app = terminal_app(Settings::default(), None);
    // The loader's message quotes the text, so a long text gives a long
    // message.
    let long = format!("vim {}", ["--an-option"; 24].join(" "));
    type_into(&mut app, "Open files in", vec![Event::Text(long)]);
    let editor = entry("links.editor").expect("entry");
    let message = the_dialog(&mut app)
        .fields
        .problem(editor)
        .expect("a problem")
        .to_owned();
    let out = app.show_dialog(big(), 2, Vec::new());
    let shown = drawn_as(&out, &message);
    assert_eq!(shown.len(), 1, "{shown:?}");
    let (glyphs, cut, area) = shown[0].clone();
    assert!(cut && glyphs.ends_with('…'), "cut: {glyphs:?}");
    app.show_dialog(big(), 1, vec![Event::PointerMoved(area.center())]);
    let out = app.show_dialog(big(), 2, Vec::new());
    let whole = drawn_as(&out, &message)
        .into_iter()
        .any(|(glyphs, cut, _)| !cut && !glyphs.contains('…'));
    assert!(whole, "the hover shows it whole");
}

#[test]
fn the_placeholder_is_named_for_each_text_kind() {
    use super::super::controls::placeholder;
    assert_eq!(
        placeholder(Kind::EditorTemplate, Some("/bin/sh")),
        "Automatic"
    );
    assert_eq!(
        placeholder(
            Kind::Command {
                max_args: 8,
                max_bytes: 8
            },
            Some("/bin/sh")
        ),
        "Your login shell (/bin/sh)"
    );
    // Any other kind has none, rather than reading "Automatic".
    assert_eq!(placeholder(Kind::Text { max_bytes: 8 }, None), "");
}

#[test]
fn open_settings_hands_the_login_shell_to_the_dialog() {
    let mut app = ClientApp::for_test();
    app.login_shell = Some("/bin/test-sh".into());
    app.open_settings();
    assert_eq!(
        the_dialog(&mut app).login_shell.as_deref(),
        Some("/bin/test-sh")
    );
}

// The Fallback fonts row: an ordered list with ↑ ↓ × per font and a
// "+ Add font" picker.

fn fallbacks() -> &'static witty_config::Entry {
    entry("font.fallbacks").expect("entry")
}

fn names(n: &[&str]) -> Vec<String> {
    n.iter().map(|s| (*s).to_owned()).collect()
}

/// An app with the dialog open on the Fallback fonts row, found by a search, over fallbacks `base`,
/// the installed families being `all`.
fn fallbacks_app(base: &[&str], all: &[&str]) -> ClientApp {
    let mut settings = Settings::default();
    settings.font.fallbacks = names(base);
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(settings, |d| {
        d.query = "fallback fonts".into();
        d.fonts = FontFamilies {
            monospace: vec!["DejaVu Sans Mono".into()],
            all: names(all),
        };
    })));
    app
}

/// A frame of the found row scrolled to its end, where a long list's last buttons are.
fn fallbacks_frame(app: &mut ClientApp) -> egui::FullOutput {
    scroll(app, TO_END);
    app.show_dialog(big(), 2, Vec::new())
}

/// The drawn `glyph` text on `name`'s line, right of the name's start.
pub(super) fn button_on_row(out: &egui::FullOutput, name: &str, glyph: &str) -> Rect {
    let (_, row) = text(out, name);
    texts(out)
        .into_iter()
        .find(|(t, r)| {
            t == glyph
                && r.left() > row.left()
                && r.center().y > row.top()
                && r.center().y < row.bottom()
        })
        .map_or_else(|| panic!("{glyph:?} on {name:?}'s line"), |(_, r)| r)
}

/// Clicks the `glyph` button on `name`'s row.
fn click_on_row(app: &mut ClientApp, name: &str, glyph: &str) {
    let out = fallbacks_frame(app);
    let at = button_on_row(&out, name, glyph).center();
    click(app, big(), at);
}

fn fallbacks_now(app: &mut ClientApp) -> SettingValue {
    the_dialog(app).draft.value(fallbacks())
}

#[test]
fn the_fallback_list_shows_each_font_with_its_buttons() {
    let base = ["Symbols Nerd Font Mono", "Noto Sans CJK JP"];
    let mut app = fallbacks_app(&base, &base);
    // The row after it is found too.
    the_dialog(&mut app).query = "font".into();
    let out = fallbacks_frame(&mut app);
    let (_, label) = text(&out, "Fallback fonts");
    let (_, first) = text(&out, base[0]);
    let (_, second) = text(&out, base[1]);
    assert!(first.left() > label.right(), "in the control column");
    assert!(second.left() > label.right(), "in the control column");
    assert!(
        first.bottom() <= second.top(),
        "in order: {first:?} {second:?}"
    );
    for name in base {
        for glyph in ["↑", "↓", "×"] {
            button_on_row(&out, name, glyph);
        }
    }
    let (_, add) = text(&out, "+ Add font");
    assert!(add.top() >= second.bottom(), "{add:?} below {second:?}");
    assert!(!drawn(&out, "Font fallbacks are in config.toml."));
    let (_, next) = text(&out, "UI font");
    assert!(next.top() > add.bottom(), "{next:?} under {add:?}");
}

#[test]
fn a_fallback_font_row_is_a_field() {
    let mut app = fallbacks_app(&["Noto Sans"], &[]);
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    let out = fallbacks_frame(&mut app);
    let c = app.chrome;
    let (_, name) = text(&out, "Noto Sans");
    let row = shapes(&out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Rect(r)
                if r.rect.contains_rect(name) && r.rect.height() < 3.0 * name.height() =>
            {
                Some(r)
            }
            _ => None,
        })
        .expect("the row's frame is drawn around its name");
    let edge = egui::Stroke::new(crate::chrome::EDGE_W, c.field_edge);
    assert_eq!((row.fill, row.stroke), (c.field, edge));
}

#[test]
fn moving_and_removing_fonts_edits_and_previews() {
    let mut app = fallbacks_app(&["A", "B", "C"], &[]);
    click_on_row(&mut app, "A", "↓");
    assert_eq!(fallbacks_now(&mut app), list(&["B", "A", "C"]));
    assert_eq!(app.settings.get().font.fallbacks, names(&["B", "A", "C"]));
    click_on_row(&mut app, "C", "×");
    assert_eq!(fallbacks_now(&mut app), list(&["B", "A"]));
    assert_eq!(app.settings.get().font.fallbacks, names(&["B", "A"]));
}

#[test]
fn moving_back_clears_the_edit() {
    let mut app = fallbacks_app(&["A", "B", "C"], &[]);
    click_on_row(&mut app, "A", "↓");
    assert!(the_dialog(&mut app).draft.is_dirty());
    click_on_row(&mut app, "A", "↑");
    assert!(!the_dialog(&mut app).draft.is_dirty());
    let out = fallbacks_frame(&mut app);
    let (_, l) = text(&out, "Fallback fonts");
    let dot = shapes(&out).into_iter().any(|s| match s {
        Shape::Circle(c) => {
            c.center.x < l.left() && c.center.y > l.top() && c.center.y < l.bottom()
        }
        _ => false,
    });
    assert!(!dot, "no changed dot");
}

#[test]
fn the_first_up_and_last_down_do_nothing() {
    let mut app = fallbacks_app(&["A", "B", "C"], &[]);
    click_on_row(&mut app, "A", "↑");
    click_on_row(&mut app, "C", "↓");
    assert!(!the_dialog(&mut app).draft.is_dirty());
    assert_eq!(fallbacks_now(&mut app), list(&["A", "B", "C"]));
}

#[test]
fn add_font_offers_unlisted_families_and_appends_the_pick() {
    let all = [
        "DejaVu Sans Mono",
        "Noto Sans CJK JP",
        "Symbols Nerd Font Mono",
    ];
    let mut app = fallbacks_app(&["Symbols Nerd Font Mono"], &all);
    let out = fallbacks_frame(&mut app);
    click(&mut app, big(), button(&out, "+ Add font").center());
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(egui::Popup::is_any_open(&app.ctx), "the picker is open");
    text(&out, "DejaVu Sans Mono");
    let (_, noto) = text(&out, "Noto Sans CJK JP");
    let listed = texts(&out)
        .iter()
        .filter(|(t, _)| t == "Symbols Nerd Font Mono")
        .count();
    assert_eq!(listed, 1, "only the list's row, not the picker's");
    click(&mut app, big(), noto.center());
    assert_eq!(
        fallbacks_now(&mut app),
        list(&["Symbols Nerd Font Mono", "Noto Sans CJK JP"])
    );
}

/// The "Family nnn" rows drawn wholly inside their clip rect (the picker's
/// view) in `out`, top down: each row's number and rect, and the view.
fn picker_rows(out: &egui::FullOutput) -> (Vec<(usize, Rect)>, Rect) {
    let mut view = Rect::NOTHING;
    let mut rows: Vec<(usize, Rect)> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            Shape::Text(t) => {
                let n = t.galley.text().strip_prefix("Family ")?.parse().ok()?;
                let r = t.galley.rect.translate(t.pos.to_vec2());
                view = c.clip_rect;
                c.clip_rect.contains_rect(r).then_some((n, r))
            }
            _ => None,
        })
        .collect();
    rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    (rows, view)
}

/// Panics unless `rows` are consecutive, evenly spaced and fill `view`:
/// no more than a row's pitch is bare at its top or bottom.
fn fill_the_view(rows: &[(usize, Rect)], view: Rect) {
    assert!(rows.len() > 3, "{rows:?}");
    let pitch = rows[1].1.top() - rows[0].1.top();
    for w in rows.windows(2) {
        assert_eq!(w[1].0, w[0].0 + 1, "consecutive: {rows:?}");
        let step = w[1].1.top() - w[0].1.top();
        assert!((step - pitch).abs() < 0.5, "even: {rows:?}");
    }
    let (first, last) = (rows[0].1, rows[rows.len() - 1].1);
    assert!(first.top() - view.top() <= pitch, "{first:?} in {view:?}");
    assert!(
        view.bottom() - last.bottom() <= pitch,
        "{last:?} in {view:?}"
    );
}

#[test]
fn add_font_scrolls_a_long_list_and_picks_from_its_end() {
    let all: Vec<String> = (0..300).map(|i| format!("Family {i:03}")).collect();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    let mut app = fallbacks_app(&[], &all);
    let out = fallbacks_frame(&mut app);
    click(&mut app, big(), button(&out, "+ Add font").center());
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(egui::Popup::is_any_open(&app.ctx), "the picker is open");
    let (rows, view) = picker_rows(&out);
    assert_eq!(rows[0].0, 0, "{rows:?}");
    fill_the_view(&rows, view);
    // The view's clip spans the window's width: the rows' middle is in it.
    let over = Pos2::new(rows[0].1.center().x, view.center().y);
    // Into the middle, then to the end.
    for (dy, end) in [(-3000.0, false), (-100_000.0, true)] {
        app.show_dialog(big(), 1, wheel_at(over, dy));
        let out = app.show_dialog(big(), 2, Vec::new());
        let (rows, view) = picker_rows(&out);
        fill_the_view(&rows, view);
        assert_eq!(rows[rows.len() - 1].0 == 299, end, "{rows:?}");
    }
    let out = app.show_dialog(big(), 1, Vec::new());
    let (_, last) = text(&out, "Family 299");
    click(&mut app, big(), last.center());
    assert_eq!(fallbacks_now(&mut app), list(&["Family 299"]));
}

#[test]
fn add_font_is_disabled_at_the_cap() {
    let full: Vec<String> = (1..=16).map(|i| format!("Font {i:02}")).collect();
    let full: Vec<&str> = full.iter().map(String::as_str).collect();
    let mut app = fallbacks_app(&full, &["DejaVu Sans Mono"]);
    let out = fallbacks_frame(&mut app);
    let add = button(&out, "+ Add font");
    click(&mut app, big(), add.center());
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(!egui::Popup::is_any_open(&app.ctx), "no picker at the cap");
    assert!(!the_dialog(&mut app).draft.is_dirty());
    assert!(!drawn(&out, "DejaVu Sans Mono"));
    app.show_dialog(big(), 1, vec![Event::PointerMoved(add.center())]);
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(drawn(&out, "At most 16 fonts"), "the cap's hover text");
}

#[test]
fn add_font_leaves_out_a_name_the_loader_refuses() {
    let longest = format!(
        "Yy{}",
        "a".repeat(witty_config::MAX_FONT_FALLBACK_BYTES - 2)
    );
    let too_long = format!(
        "Zz{}",
        "a".repeat(witty_config::MAX_FONT_FALLBACK_BYTES - 1)
    );
    let mut app = fallbacks_app(&[], &["DejaVu Sans Mono", &longest, &too_long]);
    let out = fallbacks_frame(&mut app);
    click(&mut app, big(), button(&out, "+ Add font").center());
    let out = app.show_dialog(big(), 2, Vec::new());
    assert!(egui::Popup::is_any_open(&app.ctx), "the picker is open");
    text(&out, "DejaVu Sans Mono");
    assert!(drawn(&out, "Yyaaa"), "{} bytes is offered", longest.len());
    assert!(!drawn(&out, "Zzaaa"), "{} bytes is not", too_long.len());
}

#[test]
fn the_list_buttons_say_what_they_do_on_hover() {
    let mut app = fallbacks_app(&["A", "B"], &[]);
    let out = fallbacks_frame(&mut app);
    let (_, row) = text(&out, "A");
    for (glyph, says) in [("×", "Remove"), ("↓", "Move down"), ("↑", "Move up")] {
        let at = button_on_row(&out, "A", glyph).center();
        app.show_dialog(big(), 1, vec![Event::PointerMoved(at)]);
        let hovered = app.show_dialog(big(), 2, Vec::new());
        assert!(drawn(&hovered, says), "{glyph} says {says:?}");
        assert_eq!(text(&hovered, "A").1, row, "nothing moves on hover");
        assert_eq!(button_on_row(&hovered, "A", glyph).center(), at);
    }
}

#[test]
fn the_list_buttons_are_named_for_their_font() {
    let mut app = fallbacks_app(&["A", "B"], &[]);
    app.ctx.enable_accesskit();
    let out = fallbacks_frame(&mut app);
    let named: Vec<&str> = out
        .platform_output
        .accesskit_update
        .iter()
        .flat_map(|u| &u.nodes)
        .filter_map(|(_, node)| node.label())
        .collect();
    for font in ["A", "B"] {
        for does in ["Move up", "Move down", "Remove"] {
            let name = format!("{does} {font}");
            assert!(named.contains(&name.as_str()), "{name:?} in {named:?}");
        }
    }
    for glyph in ["↑", "↓", "×"] {
        assert!(!named.contains(&glyph), "{glyph:?} in {named:?}");
    }
}

#[test]
fn an_uninstalled_fallback_is_shown_and_kept() {
    let mut app = fallbacks_app(&["Nope Fallback", "Noto Sans"], &["Noto Sans"]);
    let out = fallbacks_frame(&mut app);
    let (_, nope) = text(&out, "Nope Fallback");
    assert!(nope.left() > pane_left(&app), "{nope:?}");
    assert!(!the_dialog(&mut app).draft.is_dirty());
    click_on_row(&mut app, "Nope Fallback", "↓");
    assert_eq!(
        fallbacks_now(&mut app),
        list(&["Noto Sans", "Nope Fallback"])
    );
    let out = fallbacks_frame(&mut app);
    text(&out, "Nope Fallback");
}

#[test]
fn save_writes_the_fallbacks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = "[font]\nfallbacks = [\"A\", \"B\"] # mine\n";
    let (mut app, path) = saving_app(dir.path(), Some(file));
    app.on_settings_loaded(read_back(&path), &[]);
    the_dialog(&mut app).query = "fallback fonts".into();
    click_on_row(&mut app, "A", "↓");
    click_button(&mut app, "Save");
    assert!(closes(&mut app), "closes on the writer's reply");
    let written = std::fs::read_to_string(&path).expect("written");
    assert!(
        written.contains("fallbacks = [\"B\", \"A\"] # mine"),
        "{written}"
    );
}
