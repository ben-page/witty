//! The Profiles page: the list in the draft's order with each profile's icon,
//! name, command and shortcut, its ↑ ↓ `Duplicate` × and `+ Add profile`, a
//! profile's page and the ways back to the list, the read-only state while
//! `[keys]`, `[[profiles]]` or `[menus]` has an error (the Default profile
//! row's too), a reload under the page, the search's link, and a Save of the
//! built-ins. A profile's page: its fields, each checked as the loader checks
//! it, Save held back while one has an error, and a Save that edits the profile
//! in place. Its tests are split by topic into the child modules `list`,
//! `reload`, `page`, `recheck`, `shortcut` and `frames` (what a settled frame
//! costs); the helpers they share stay here.

use egui::{Event, Key, Modifiers};
use jetty_config::{Action, Profile, ProfileCwd, ProfileSplit, ShortcutOwner};

use super::editors::{TO_END, button_on_row, drawn, replace_with, scroll, wheel_at};
use super::*;
use crate::settings_dialog::locked::LockedBy;
use crate::settings_dialog::shortcuts::owner_name;
use crate::test_events::{press, press_with, release};

/// The line above the list while `[[profiles]]` has an error.
const PROFILES_ERROR: &str =
    "[[profiles]] has an error in config.toml. Fix it there; this page is read-only until then.";
/// The line above the list while `[keys]` has an error.
const KEYS_ERROR: &str =
    "[keys] has an error in config.toml. Fix it there; this page is read-only until then.";
/// The line above the list while both have errors.
const BOTH_ERROR: &str = "[keys] and [[profiles]] have errors in config.toml. Fix them there; this page is read-only until then.";
/// The line above the list while `[menus]` has an error.
const MENUS_ERROR: &str =
    "[menus] has an error in config.toml. Fix it there; this page is read-only until then.";
/// A locked row's hint.
const LOCKED_HINT: &str = "Not editable while [keys], [[profiles]] or [menus] has an error";
/// The heading of a profile's page, back to the list.
const BACK: &str = "‹ Profiles";
/// The add control under the list.
const ADD: &str = "+ Add profile";

/// A profile named `name`, every other key at its default.
fn named(name: &str) -> Profile {
    let mut p = Profile::default();
    p.name = name.to_owned();
    p
}

/// `Shell` (no command), `Notes` (`nvim notes.md` on its own
/// `ctrl+shift+k`) and `Box` (`ssh "my box"`).
fn base_profiles() -> Vec<Profile> {
    let mut notes = named("Notes");
    notes.command = Some(vec!["nvim".into(), "notes.md".into()]);
    notes.shortcut = Some("ctrl+shift+k".into());
    let mut b = named("Box");
    b.command = Some(vec!["ssh".into(), "my box".into()]);
    vec![named("Shell"), notes, b]
}

/// The default settings with [`base_profiles`].
fn base() -> Settings {
    let mut s = Settings::default();
    s.profiles = base_profiles();
    s
}

/// An app showing `settings`, with the dialog open over them on the
/// Profiles page.
fn profiles_app(settings: Settings) -> ClientApp {
    let mut app = ClientApp::for_test();
    app.settings_path = PathBuf::from("/x/config.toml");
    app.on_settings_loaded(settings.clone(), &[]);
    assert!(app.open_dialog(dialog_with(settings, |d| d.category = Category::Profiles)));
    app
}

/// The draft's profile names, in order.
fn names(app: &mut ClientApp) -> Vec<String> {
    the_dialog(app)
        .draft
        .profiles()
        .list()
        .iter()
        .map(|p| p.name.clone())
        .collect()
}

/// A frame of the dialog as it settles.
fn frame(app: &mut ClientApp) -> egui::FullOutput {
    app.show_dialog(big(), 4, Vec::new())
}

/// Clicks `glyph` on `name`'s row.
fn click_on_row(app: &mut ClientApp, name: &str, glyph: &str) {
    let out = frame(app);
    let at = button_on_row(&out, name, glyph).center();
    click(app, big(), at);
}

/// Clicks the text `label`.
fn click_text(app: &mut ClientApp, label: &str) {
    let out = frame(app);
    let at = text(&out, label).1.center();
    click(app, big(), at);
}

/// Whether `t` is drawn on `name`'s line, right of the name's start.
fn on_line(out: &egui::FullOutput, name: &str, t: &str) -> bool {
    let (_, row) = text(out, name);
    texts(out).into_iter().any(|(s, r)| {
        s == t && r.left() >= row.left() && r.center().y > row.top() && r.center().y < row.bottom()
    })
}

/// Whether a changed dot is drawn on `label`'s line, within `reach` points
/// left of it.
fn dotted(out: &egui::FullOutput, label: &str, reach: f32) -> bool {
    let (_, l) = text(out, label);
    shapes(out).into_iter().any(|s| match s {
        Shape::Circle(c) => {
            c.center.x < l.left()
                && c.center.x > l.left() - reach
                && c.center.y > l.top()
                && c.center.y < l.bottom()
        }
        _ => false,
    })
}

/// How far left of a list row's name its dot is: the dot column, the row's
/// margin and the icon.
const ROW_DOT_REACH: f32 = 90.0;

/// Whether `label` is drawn in the right pane.
fn in_pane(app: &ClientApp, out: &egui::FullOutput, label: &str) -> bool {
    let left = pane_left(app);
    texts(out)
        .iter()
        .any(|(t, r)| t == label && r.left() >= left)
}

/// The tops of `names`' texts, in that order.
fn tops(out: &egui::FullOutput, names: &[&str]) -> Vec<f32> {
    names.iter().map(|n| text(out, n).1.top()).collect()
}

fn ascending(v: &[f32]) -> bool {
    v.windows(2).all(|w| w[0] < w[1])
}

/// What hovering `at` draws, once the hover text shows.
fn hover(app: &mut ClientApp, at: egui::Pos2) -> egui::FullOutput {
    app.show_dialog(big(), 1, vec![Event::PointerMoved(at)]);
    app.show_dialog(big(), 2, Vec::new())
}

/// The opacity of the `glyph` button's text on `name`'s row: below 1 for a
/// disabled button, whose text colour is faded.
fn glyph_opacity(out: &egui::FullOutput, name: &str, glyph: &str) -> f32 {
    let at = button_on_row(out, name, glyph);
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.rect.translate(t.pos.to_vec2()) == at => {
                Some(t.opacity_factor * f32::from(t.fallback_color.a()) / 255.0)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{glyph:?} on {name:?}'s row"))
}

/// Notes' page's state: [`base`], with Notes' `icon = "N"`, `cwd =
/// "~/notes"` and `env = { EDITOR = "nvim", "A B" = "x y" }`.
fn notes_settings() -> Settings {
    let mut s = base();
    let notes = &mut s.profiles[1];
    notes.icon = Some("N".into());
    notes.cwd = ProfileCwd::Fixed("~/notes".into());
    notes.env.insert("EDITOR".into(), "nvim".into());
    notes.env.insert("A B".into(), "x y".into());
    s
}

/// An app with the dialog open on the page of `settings`' profile `name`.
fn page_app(settings: Settings, name: &str) -> ClientApp {
    let mut app = profiles_app(settings);
    open_page(&mut app, name);
    app
}

/// Opens the page of the draft's profile `name`.
fn open_page(app: &mut ClientApp, name: &str) {
    let d = the_dialog(app);
    let profiles = d.draft.profiles();
    let i = profiles.list().iter().position(|p| p.name == name);
    d.profile_page = i.and_then(|i| profiles.id_at(i));
    assert!(d.profile_page.is_some(), "{name}'s row");
}

/// The draft's profile at `i`.
fn profile(app: &mut ClientApp, i: usize) -> Profile {
    the_dialog(app).draft.profiles().list()[i].clone()
}

/// Clicks at `at`, then gives the frame after it `events`; that frame's
/// output, once settled.
fn type_at(app: &mut ClientApp, at: egui::Pos2, events: Vec<Event>) -> egui::FullOutput {
    click(app, big(), at);
    app.show_dialog(big(), 2, events);
    frame(app)
}

/// Clicks into the field on the row labelled `label`, then gives it
/// `events`.
fn type_into(app: &mut ClientApp, label: &str, events: Vec<Event>) -> egui::FullOutput {
    let out = frame(app);
    let at = control(&out, label).center();
    type_at(app, at, events)
}

/// Clicks into the field showing `shown`, then gives it `events`.
fn type_over(app: &mut ClientApp, shown: &str, events: Vec<Event>) -> egui::FullOutput {
    let out = frame(app);
    let at = text(&out, shown).1.center();
    type_at(app, at, events)
}

/// The path field's placeholder.
const FOLDER_HINT: &str = "~, ~/… or an absolute path";
/// The control under the environment's rows.
const ADD_VARIABLE: &str = "+ Add variable";

/// Whether the smallest rect drawn around `label` is filled in the
/// accent: a selected segment.
fn selected(app: &ClientApp, out: &egui::FullOutput, label: &str) -> bool {
    let at = button(out, label);
    shapes(out).into_iter().any(|s| match s {
        Shape::Rect(r) => r.rect == at && r.fill == app.chrome.accent,
        _ => false,
    })
}

/// Opens the Agent drop-down, at the page's end, and clicks `entry` in it.
fn pick_agent(app: &mut ClientApp, entry: &str) {
    scroll(app, TO_END);
    let out = frame(app);
    click(app, big(), control(&out, "Agent").center());
    let out = frame(app);
    let at = texts(&out)
        .into_iter()
        .filter(|(t, _)| t == entry)
        .map(|(_, r)| r)
        .max_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap_or_else(|| panic!("{entry:?} in the drop-down"));
    click(app, big(), at.center());
}

/// The profile writer tests' two hand-written profiles (`jetty-config`'s
/// `schema/profiles/write/tests.rs`): `Shell`, then `Notes` with a
/// command, a shortcut and a `[profiles.env]` sub-table; then `[font]`.
const TWO: &str = "# profiles\n[[profiles]]\nname = \"Shell\" # shell\n\n[[profiles]]\nname = \"Notes\"\ncommand = [\"notes\"]\nshortcut = \"ctrl+shift+k\" # k\n\n[profiles.env]\nA = \"1\" # a\n\n[font]\nsize_px = 15.0\n";

/// What a recording chord button says.
const PRESS_A_KEY: &str = "Press a key…";

/// `ctrl`, `alt` and `shift` held, as egui reports them on Linux (Ctrl is
/// also `command`).
fn held(ctrl: bool, alt: bool, shift: bool) -> Modifiers {
    Modifiers {
        ctrl,
        alt,
        shift,
        command: ctrl,
        mac_cmd: false,
    }
}

/// Scrolls the page to its end, where the Shortcut row is in view, and
/// clicks the chord button showing `shown`; recording after it.
fn record(app: &mut ClientApp, shown: &str) {
    scroll(app, TO_END);
    click_text(app, shown);
    assert!(
        the_dialog(app).is_recording(),
        "recording after a click on {shown}"
    );
}

/// A frame with a press and release of `key` with `m` held; its output.
fn press_chord(app: &mut ClientApp, key: Key, m: Modifiers) -> egui::FullOutput {
    let events = vec![
        crate::test_events::press_with(key, m),
        crate::test_events::release(key, m),
    ];
    app.show_dialog(big(), 1, events)
}

/// Clicks the button `label` on the line of the question `q` (not the
/// footer's).
fn answer(app: &mut ClientApp, q: &str, label: &str) {
    let out = frame(app);
    let (_, line) = text(&out, q);
    let at = texts(&out)
        .into_iter()
        .find(|(t, r)| t == label && r.top() < line.bottom() && r.bottom() > line.top() - 8.0)
        .unwrap_or_else(|| panic!("{label:?} beside {q:?}"))
        .1;
    click(app, big(), at.center());
}

/// The width `t` takes in one line of the dialog's body font.
fn body_width(app: &ClientApp, t: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(&app.ctx.global_style());
    app.ctx
        .fonts_mut(|f| f.layout_no_wrap(t.to_owned(), font, egui::Color32::WHITE))
        .size()
        .x
}

/// On Notes' page over `settings`, in a window of `screen`, the `Agent`
/// label's rect stays through recording, a refusal, the question `press`
/// brings (`q`, on at least `rows` lines) and its Cancel.
fn agent_stays(settings: Settings, screen: Rect, (key, m): (Key, Modifiers), q: &str, rows: usize) {
    let mut app = page_app(settings, "Notes");
    let show = |app: &mut ClientApp, events: Vec<Event>| app.show_dialog(screen, 2, events);
    // To the page's end, where Shortcut and Agent are in view.
    show(&mut app, Vec::new());
    let d = dialog_rect(&app);
    let at = Pos2::new(pane_left(&app) + 100.0, d.center().y);
    show(&mut app, wheel_at(at, TO_END));
    let out = show(&mut app, Vec::new());
    let agent = text(&out, "Agent").1;
    click(&mut app, screen, text(&out, "Ctrl+Shift+K").1.center());
    assert!(the_dialog(&mut app).is_recording(), "recording");
    let out = show(&mut app, Vec::new());
    assert!(drawn(&out, PRESS_A_KEY));
    assert_eq!(text(&out, "Agent").1, agent, "recording");
    let alt_t = held(false, true, false);
    let press = |k, m| vec![press_with(k, m), release(k, m)];
    let out = app.show_dialog(screen, 1, press(Key::T, alt_t));
    assert!(drawn(&out, "alt+t opens the Tab menu"), "refused");
    let out = show(&mut app, Vec::new());
    assert_eq!(text(&out, "Agent").1, agent, "a refusal");
    app.show_dialog(screen, 1, press(key, m));
    let out = show(&mut app, Vec::new());
    let (galley, line) = text(&out, q);
    assert!(galley.rows.len() >= rows, "{q:?} on {rows} lines");
    assert_eq!(text(&out, "Agent").1, agent, "the question {q:?}");
    let cancel = texts(&out)
        .into_iter()
        .find(|(t, r)| t == "Cancel" && r.top() < line.bottom() && r.bottom() > line.top() - 8.0)
        .expect("the question's Cancel")
        .1;
    click(&mut app, screen, cancel.center());
    let out = show(&mut app, Vec::new());
    assert!(!drawn(&out, q), "answered");
    assert_eq!(text(&out, "Agent").1, agent, "Cancel");
    assert!(!the_dialog(&mut app).draft.is_dirty());
}

mod frames;
mod list;
mod page;
mod recheck;
mod reload;
mod shortcut;
