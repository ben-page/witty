//! The tab bar's split "New" button: `+ New` opens a tab with the default
//! profile, `▾` lists the profiles, New Window (not in single window mode)
//! and the splits.
//!
//! One unit after the last tab: a framed button, as the workspace switcher
//! is, filled and bordered at rest with a divider in the border's colour
//! between the halves, the whole button a step raised while the pointer is
//! over either half or the list is open.
//!
//! Wrap style draws a square "+" and a narrow "▾" instead, each a framed
//! button raised under the pointer ([`pinned_new_buttons`]); they do the
//! same. They follow the last tab, and wait at the tab bar's right end while
//! a tab is dragged or the bottom row is scrolled out of view (see
//! `tabs::wrap_rows`).

use egui::{
    Align2, CornerRadius, Id, Painter, Rect, Sense, Stroke, StrokeKind, TextStyle, Ui, pos2, vec2,
};
use jetty_config::{Action, Chord};

use crate::chords::chord_label;
use crate::chrome::{ChromeColors, EDGE_W};
use crate::command::{Command, CommandId, WindowFacts};
use crate::profiles::ProfileLabel;
use crate::tabs::{RADIUS, TAB_H};

/// The label of the main half.
const LABEL: &str = "+ New";
/// The label of the list half.
const ARROW: &str = "▾";
/// The main half's name (tooltip and accessibility label).
const MAIN_NAME: &str = "New Tab";
/// The list half's name (tooltip and accessibility label).
const LIST_NAME: &str = "New…";
/// Horizontal padding inside the main half.
const LABEL_PAD: f32 = 10.0;
/// Horizontal padding inside the list half.
const ARROW_PAD: f32 = 7.0;
/// Space kept above and below the divider.
const DIVIDER_INSET: f32 = 8.0;
/// The pinned "+" button's name (tooltip and accessibility label).
const PLUS_NAME: &str = "New tab";
/// The pinned "▾" button's name (tooltip and accessibility label).
const PINNED_LIST_NAME: &str = "New tab from a profile";
/// The pinned "▾" button's width.
const PINNED_LIST_W: f32 = 20.0;
/// The width the pinned "+" and "▾" buttons take together.
pub const PINNED_W: f32 = TAB_H + PINNED_LIST_W;
/// Length and width of each stroke of the pinned "+".
const PLUS_ARM: f32 = 10.0;
const PLUS_STROKE: f32 = 1.6;

/// The table commands of the "▾" list, after the profiles, in order.
const COMMANDS: [CommandId; 3] = [
    CommandId::NewWindow,
    CommandId::SplitRight,
    CommandId::SplitDown,
];

/// A row of the "▾" list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewItem {
    /// A tab with the profile at this index.
    Profile(usize),
    /// A line between the profiles and the rest.
    Separator,
    /// A table command (New Window, the splits): its spec's label.
    Command(CommandId),
}

/// The list's rows for `profiles` profiles in the window `facts`
/// describes: each profile in order, a separator, then New Window and the
/// splits, each that the window offers (single window mode leaves out New
/// Window).
#[must_use]
pub fn new_menu_items(profiles: usize, facts: &WindowFacts<'_>) -> Vec<NewItem> {
    let mut v: Vec<NewItem> = (0..profiles).map(NewItem::Profile).collect();
    v.push(NewItem::Separator);
    v.extend(
        COMMANDS
            .into_iter()
            .filter(|id| id.offer(facts).is_some())
            .map(NewItem::Command),
    );
    v
}

/// What choosing `item` does in the window `facts` describes. `None` for
/// the separator and for a command that cannot act (a split with no focused
/// pane): that row is drawn disabled, so a split is never sent for a
/// terminal that is not there.
#[must_use]
pub fn item_command(item: &NewItem, facts: &WindowFacts<'_>) -> Option<Command> {
    match *item {
        NewItem::Profile(i) => Some(Command::NewTabWith(i)),
        NewItem::Separator => None,
        NewItem::Command(id) => id.offer(facts).and_then(|o| o.command),
    }
}

/// The shortcut text of the list's table commands, as the menu bar shows
/// it. Built when the settings load, not every frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewShortcuts {
    /// One per [`COMMANDS`] entry, in its order.
    texts: [Option<String>; COMMANDS.len()],
}

impl NewShortcuts {
    /// The shortcuts `bindings` give the list's table commands.
    #[must_use]
    pub fn new(bindings: &[(Chord, Action)]) -> Self {
        Self {
            texts: COMMANDS.map(|id| chord_label(bindings, id.spec().action)),
        }
    }

    /// The shortcut text of `id`, if it has one (and is in the list).
    fn of(&self, id: CommandId) -> Option<&str> {
        let i = COMMANDS.iter().position(|c| *c == id)?;
        self.texts.get(i)?.as_deref()
    }
}

/// Widths of the two halves.
#[derive(Clone, Copy, PartialEq)]
struct Halves {
    main: f32,
    list: f32,
}

/// The two halves' widths. Measured once per font and pixel density and
/// kept in the context, so a frame allocates nothing for it, and the same
/// whatever the pointer does (the bar never reflows on hover).
fn halves(ui: &Ui) -> Halves {
    let font = TextStyle::Button.resolve(ui.style());
    let key = (font.size.to_bits(), ui.ctx().pixels_per_point().to_bits());
    let id = Id::unique("jetty-new-button-width");
    if let Some((k, h)) = ui.data(|d| d.get_temp::<((u32, u32), Halves)>(id))
        && k == key
    {
        return h;
    }
    let width = |text: &'static str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE)
            .size()
            .x
    };
    let h = Halves {
        main: width(LABEL) + 2.0 * LABEL_PAD,
        list: width(ARROW) + 2.0 * ARROW_PAD,
    };
    ui.data_mut(|d| d.insert_temp(id, (key, h)));
    h
}

/// The width the button takes in the tab bar.
#[must_use]
pub fn button_width(ui: &Ui) -> f32 {
    let h = halves(ui);
    h.main + h.list
}

/// Draws the button; returns the command the user chose, if any. `facts`
/// are the window's (the splits act on its focused pane).
pub fn new_button(
    ui: &mut Ui,
    profiles: &[ProfileLabel],
    shortcuts: &NewShortcuts,
    facts: &WindowFacts<'_>,
    colors: &ChromeColors,
) -> Option<Command> {
    let h = halves(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(h.main + h.list, TAB_H), Sense::hover());
    let split = rect.left() + h.main;
    let main_rect = Rect::from_min_max(rect.min, pos2(split, rect.bottom()));
    let list_rect = Rect::from_min_max(pos2(split, rect.top()), rect.max);
    let id = ui.scope_id().with("jetty-new-button");
    let main = ui
        .interact(main_rect, id.with("main"), Sense::click())
        .on_hover_ui(|ui| {
            ui.label(MAIN_NAME);
        });
    let list = ui
        .interact(list_rect, id.with("list"), Sense::click())
        .on_hover_ui(|ui| {
            ui.label(LIST_NAME);
        });
    // Painted by hand, so named for assistive technology here. The tooltips
    // are built only when shown: no string per frame.
    for (half, name) in [(&main, MAIN_NAME), (&list, LIST_NAME)] {
        half.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    }
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&list));
    let hot = main.hovered() || list.hovered() || open;

    let painter = ui.painter();
    framed(painter, rect, hot, colors);
    let x = split.round();
    painter.line_segment(
        [
            pos2(x, rect.top() + DIVIDER_INSET),
            pos2(x, rect.bottom() - DIVIDER_INSET),
        ],
        Stroke::new(EDGE_W, colors.button_edge),
    );
    let font = TextStyle::Button.resolve(ui.style());
    // `text` and `strong` read on both fills. The rule: while the button is
    // hot (a half hovered, or the list open) a half is `strong` unless the
    // pointer is on the other half, which is then the one that is `strong`.
    // So while the list is open with the pointer away from the button, both
    // halves are `strong`; at rest both are `text`.
    let ink = |on: bool| if on { colors.strong } else { colors.text };
    painter.text(
        main_rect.center(),
        Align2::CENTER_CENTER,
        LABEL,
        font.clone(),
        ink(hot && !list.hovered()),
    );
    painter.text(
        list_rect.center(),
        Align2::CENTER_CENTER,
        ARROW,
        font,
        ink(hot && !main.hovered()),
    );

    let picked = main.clicked().then_some(Command::NewTab);
    list_menu(&list, profiles, shortcuts, facts, colors).or(picked)
}

/// Wrap style's pinned buttons, side by side: a square "+" that opens a tab
/// with the default profile, and a narrow "▾" that lists the profiles (see
/// [`new_button`]). Returns the command the user chose, if any.
pub fn pinned_new_buttons(
    ui: &mut Ui,
    profiles: &[ProfileLabel],
    shortcuts: &NewShortcuts,
    facts: &WindowFacts<'_>,
    colors: &ChromeColors,
) -> Option<Command> {
    let (rect, _) = ui.allocate_exact_size(vec2(PINNED_W, TAB_H), Sense::hover());
    let plus_rect = Rect::from_min_size(rect.min, vec2(TAB_H, TAB_H));
    let list_rect = Rect::from_min_max(pos2(plus_rect.right(), rect.top()), rect.max);
    let id = ui.scope_id().with("jetty-pinned-new");
    let plus = ui
        .interact(plus_rect, id.with("plus"), Sense::click())
        .on_hover_ui(|ui| {
            ui.label(PLUS_NAME);
        });
    let list = ui
        .interact(list_rect, id.with("list"), Sense::click())
        .on_hover_ui(|ui| {
            ui.label(PINNED_LIST_NAME);
        });
    // Painted by hand, so named for assistive technology here.
    for (button, name) in [(&plus, PLUS_NAME), (&list, PINNED_LIST_NAME)] {
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    }
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&list));

    let painter = ui.painter();
    // Each rests framed and is raised a step under the pointer (the "▾"
    // while its list is open too), its mark `strong` then.
    let ink = |hot: bool| if hot { colors.strong } else { colors.text };
    framed(painter, plus_rect, plus.hovered(), colors);
    let (c, arm) = (plus_rect.center(), PLUS_ARM / 2.0);
    let stroke = Stroke::new(PLUS_STROKE, ink(plus.hovered()));
    painter.line_segment([c - vec2(arm, 0.0), c + vec2(arm, 0.0)], stroke);
    painter.line_segment([c - vec2(0.0, arm), c + vec2(0.0, arm)], stroke);
    let hot = list.hovered() || open;
    framed(painter, list_rect, hot, colors);
    let ink = ink(hot);
    let font = TextStyle::Button.resolve(ui.style());
    painter.text(list_rect.center(), Align2::CENTER_CENTER, ARROW, font, ink);

    let picked = plus.clicked().then_some(Command::NewTab);
    list_menu(&list, profiles, shortcuts, facts, colors).or(picked)
}

/// A framed button's fill and border over `rect`: the button fill at rest,
/// a step raised while `hot`.
fn framed(painter: &Painter, rect: Rect, hot: bool, colors: &ChromeColors) {
    let fill = if hot {
        colors.button_hover
    } else {
        colors.button
    };
    painter.rect(
        rect,
        CornerRadius::same(RADIUS),
        fill,
        Stroke::new(EDGE_W, colors.button_edge),
        StrokeKind::Inside,
    );
}

/// The "▾" list, opened by a click on `list`: the profiles, New Window and
/// the splits. Returns the command chosen, if any.
fn list_menu(
    list: &egui::Response,
    profiles: &[ProfileLabel],
    shortcuts: &NewShortcuts,
    facts: &WindowFacts<'_>,
    colors: &ChromeColors,
) -> Option<Command> {
    let mut picked = None;
    let popup = crate::chrome::menu_styles(&list.ctx, colors).popup;
    egui::Popup::menu(list).style(popup).show(|ui| {
        for item in new_menu_items(profiles.len(), facts) {
            let row = match item {
                NewItem::Separator => {
                    ui.separator();
                    continue;
                }
                NewItem::Profile(i) => profiles
                    .get(i)
                    .map(|p| (p.text.as_str(), p.shortcut.as_deref())),
                NewItem::Command(id) => Some((id.spec().label, shortcuts.of(id))),
            };
            let Some((text, shortcut)) = row else {
                continue;
            };
            let command = item_command(&item, facts);
            let button = egui::Button::new(text).shortcut_text(shortcut.unwrap_or_default());
            if ui.add_enabled(command.is_some(), button).clicked() {
                picked = command;
            }
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frame::HeadlessUi;
    use jetty_config::WindowMode;
    use jetty_protocol::{SplitDir, TerminalId};

    /// Runs `new_button` in headless frames, clicks at the point `click`
    /// picks in the button's rect, and returns the labels of the widgets
    /// reported clicked.
    fn clicked_labels(click: impl Fn(Rect) -> egui::Pos2) -> Vec<String> {
        let mut h = HeadlessUi::new(vec2(1440.0, 900.0));
        let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
        let area = std::cell::Cell::new(Rect::NOTHING);
        let mut frame = |events: Vec<egui::Event>| {
            h.frame(events, |ui| {
                ui.horizontal(|ui| {
                    let start = ui.cursor().min;
                    let _ = new_button(
                        ui,
                        &[],
                        &NewShortcuts::default(),
                        &WindowFacts::empty(),
                        &colors,
                    );
                    area.set(Rect::from_min_size(start, vec2(button_width(ui), TAB_H)));
                });
            })
        };
        let _ = frame(vec![]);
        let _ = frame(vec![]);
        let at = click(area.get());
        let _ = frame(vec![egui::Event::PointerMoved(at)]);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![button(true), button(false)]).clicked_labels()
    }

    #[test]
    fn both_halves_name_themselves() {
        assert_eq!(
            clicked_labels(|r| pos2(r.left() + 4.0, r.center().y)),
            vec!["New Tab".to_owned()]
        );
        assert_eq!(
            clicked_labels(|r| pos2(r.right() - 4.0, r.center().y)),
            vec!["New…".to_owned()]
        );
    }

    #[test]
    fn single_mode_lists_no_new_window() {
        let mode = |window_mode| WindowFacts {
            window_mode,
            ..WindowFacts::empty()
        };
        assert_eq!(
            new_menu_items(1, &mode(WindowMode::Single)),
            vec![
                NewItem::Profile(0),
                NewItem::Separator,
                NewItem::Command(CommandId::SplitRight),
                NewItem::Command(CommandId::SplitDown)
            ]
        );
        assert!(
            new_menu_items(1, &mode(WindowMode::Switcher))
                .contains(&NewItem::Command(CommandId::NewWindow))
        );
    }

    #[test]
    fn the_list_is_profiles_then_window_and_splits() {
        let facts = WindowFacts {
            window_mode: WindowMode::Window,
            ..WindowFacts::empty()
        };
        assert_eq!(
            new_menu_items(2, &facts),
            vec![
                NewItem::Profile(0),
                NewItem::Profile(1),
                NewItem::Separator,
                NewItem::Command(CommandId::NewWindow),
                NewItem::Command(CommandId::SplitRight),
                NewItem::Command(CommandId::SplitDown)
            ]
        );
    }

    /// A window showing a workspace, its focused pane `focused`.
    fn showing(focused: Option<TerminalId>) -> WindowFacts<'static> {
        WindowFacts {
            focused,
            key_target: focused,
            has_workspace: true,
            ..WindowFacts::empty()
        }
    }

    #[test]
    fn splits_need_a_focused_terminal() {
        let t = TerminalId::from(7);
        assert_eq!(
            item_command(&NewItem::Command(CommandId::SplitRight), &showing(None)),
            None
        );
        assert_eq!(
            item_command(&NewItem::Command(CommandId::SplitDown), &showing(Some(t))),
            Some(Command::Split(t, SplitDir::Down))
        );
        assert_eq!(
            item_command(&NewItem::Profile(1), &showing(None)),
            Some(Command::NewTabWith(1))
        );
        assert_eq!(
            item_command(&NewItem::Command(CommandId::NewWindow), &showing(None)),
            Some(Command::NewWindow)
        );
    }

    #[test]
    fn the_shortcuts_match_the_menu_bars() {
        let mut bindings = jetty_config::default_bindings();
        let shortcuts = NewShortcuts::new(&bindings);
        let label =
            |bindings: &[(Chord, Action)], id: CommandId| chord_label(bindings, id.spec().action);
        for id in COMMANDS {
            let got = shortcuts.of(id).map(str::to_owned);
            assert!(got.is_some(), "{id:?} has a default chord");
            assert_eq!(got, label(&bindings, id), "{id:?}");
        }
        // A settings reload rebuilds them from the new bindings.
        let moved = jetty_config::parse_chord("Ctrl+Alt+J").unwrap();
        for (chord, action) in &mut bindings {
            if *action == Action::SplitDown {
                *chord = moved.clone();
            }
        }
        let reloaded = NewShortcuts::new(&bindings);
        let down = CommandId::SplitDown;
        assert_eq!(reloaded.of(down).map(str::to_owned), label(&bindings, down));
        assert_ne!(reloaded.of(down), shortcuts.of(down));
        let right = CommandId::SplitRight;
        assert_eq!(reloaded.of(right), shortcuts.of(right));
    }

    /// Opens the "▾" list of a button in the window `facts` describes and
    /// clicks its row `label`: the command the click picked.
    fn pick_from_list(facts: &WindowFacts<'_>, label: &str) -> Option<Command> {
        let mut h = HeadlessUi::new(vec2(1440.0, 900.0));
        let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
        let area = std::cell::Cell::new(Rect::NOTHING);
        let mut frame = |events: Vec<egui::Event>| {
            let mut picked = None;
            let drawn = h.frame(events, |ui| {
                ui.horizontal(|ui| {
                    let start = ui.cursor().min;
                    picked = new_button(ui, &[], &NewShortcuts::default(), facts, &colors);
                    area.set(Rect::from_min_size(start, vec2(button_width(ui), TAB_H)));
                });
            });
            (picked, drawn)
        };
        let _ = frame(vec![]);
        let _ = frame(vec![]);
        let list = pos2(area.get().right() - 4.0, area.get().center().y);
        let _ = frame(vec![egui::Event::PointerMoved(list)]);
        let _ = frame(crate::test_events::click_at(list));
        let at = frame(vec![]).1.text_rect(label).center();
        let _ = frame(vec![egui::Event::PointerMoved(at)]);
        frame(crate::test_events::click_at(at)).0
    }

    #[test]
    fn the_new_button_s_splits_are_disabled_without_a_focused_pane() {
        let t = TerminalId::from(7);
        for label in ["Split Right", "Split Down"] {
            assert_eq!(pick_from_list(&showing(None), label), None, "{label}");
        }
        assert_eq!(
            pick_from_list(&showing(Some(t)), "Split Right"),
            Some(Command::Split(t, SplitDir::Right))
        );
        assert_eq!(
            pick_from_list(&showing(Some(t)), "Split Down"),
            Some(Command::Split(t, SplitDir::Down))
        );
        // New Window needs no pane.
        assert_eq!(
            pick_from_list(&showing(None), "New Window"),
            Some(Command::NewWindow)
        );
    }

    /// What one frame of the button drew.
    struct Drawn {
        /// The width the button took.
        width: f32,
        /// `button_width` for the same frame.
        reserved: f32,
        /// Every filled rect's fill and border, in paint order.
        fills: Vec<(egui::Color32, Stroke)>,
        /// The `+ New` and `▾` text colours.
        inks: (egui::Color32, egui::Color32),
    }

    /// A headless window with the button, driven frame by frame.
    struct Rig {
        headless: std::cell::RefCell<HeadlessUi>,
        colors: ChromeColors,
        area: std::cell::Cell<Rect>,
    }

    impl Rig {
        fn new() -> Self {
            let rig = Self {
                headless: std::cell::RefCell::new(HeadlessUi::new(vec2(1440.0, 900.0))),
                colors: crate::chrome::chrome_colors(&jetty_config::ColorScheme::default()),
                area: std::cell::Cell::new(Rect::NOTHING),
            };
            let _ = rig.frame(vec![]); // installs the fonts
            rig
        }

        fn frame(&self, events: Vec<egui::Event>) -> Drawn {
            let mut width = 0.0;
            let mut reserved = 0.0;
            let out = self.headless.borrow_mut().frame(events, |ui| {
                let r = ui.horizontal(|ui| {
                    let start = ui.cursor().min;
                    let _ = new_button(
                        ui,
                        &[],
                        &NewShortcuts::default(),
                        &WindowFacts::empty(),
                        &self.colors,
                    );
                    reserved = button_width(ui);
                    self.area
                        .set(Rect::from_min_size(start, vec2(reserved, TAB_H)));
                });
                width = r.response.rect.width();
            });
            let mut fills = Vec::new();
            let mut texts = Vec::new();
            for s in &out.shapes {
                match &s.shape {
                    egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => {
                        fills.push((r.fill, r.stroke));
                    }
                    egui::Shape::Text(t) => {
                        if let Some(sec) = t.galley.job.sections.first() {
                            texts.push((t.galley.text().to_owned(), sec.format.color));
                        }
                    }
                    _ => {}
                }
            }
            let ink = |what: &str| {
                texts
                    .iter()
                    .find(|(t, _)| t == what)
                    .map_or(egui::Color32::TRANSPARENT, |(_, c)| *c)
            };
            Drawn {
                width,
                reserved,
                fills,
                inks: (ink(LABEL), ink(ARROW)),
            }
        }

        fn left(&self) -> egui::Pos2 {
            let r = self.area.get();
            pos2(r.left() + 4.0, r.center().y)
        }

        fn right(&self) -> egui::Pos2 {
            let r = self.area.get();
            pos2(r.right() - 4.0, r.center().y)
        }

        /// Moves the pointer to `at` and draws.
        fn hover(&self, at: egui::Pos2) -> Drawn {
            self.frame(vec![egui::Event::PointerMoved(at)])
        }

        /// Clicks the list half and moves the pointer away: the list is open.
        fn open_list_and_leave(&self) -> Drawn {
            let at = self.right();
            let _ = self.hover(at);
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = self.frame(vec![button(true), button(false)]);
            self.hover(pos2(500.0, 500.0))
        }
    }

    #[test]
    fn the_reserved_width_is_the_same_hovered_open_or_at_rest() {
        let rig = Rig::new();
        let rest = rig.hover(pos2(500.0, 500.0));
        assert!(rest.width > 0.0);
        assert_eq!(
            rest.width, rest.reserved,
            "the button takes what it reserves"
        );
        let on_main = rig.hover(rig.left());
        let on_list = rig.hover(rig.right());
        let open = rig.open_list_and_leave();
        for (state, d) in [("main", &on_main), ("list", &on_list), ("open", &open)] {
            assert_eq!(d.width, rest.width, "drawn width, {state}");
            assert_eq!(d.reserved, rest.reserved, "reserved width, {state}");
        }
    }

    #[test]
    fn the_button_rests_filled_and_bordered_and_is_raised_while_hot() {
        let rig = Rig::new();
        let c = rig.colors;
        let edge = Stroke::new(1.0, c.button_edge);
        let rest = rig.hover(pos2(500.0, 500.0));
        assert_eq!(
            rest.fills,
            vec![(c.button, edge)],
            "the framed button's look at rest"
        );
        let hot = vec![(c.button_hover, edge)];
        assert_eq!(rig.hover(rig.left()).fills, hot, "on +New");
        assert_eq!(rig.hover(rig.right()).fills, hot, "on the list");
        assert_eq!(
            rig.open_list_and_leave().fills,
            hot,
            "the open list keeps it"
        );
    }

    #[test]
    fn the_pinned_buttons_rest_filled_and_bordered() {
        let mut h = HeadlessUi::new(vec2(400.0, 200.0));
        let c = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
        let mut fills = Vec::new();
        for _ in 0..2 {
            let out = h.frame(vec![egui::Event::PointerMoved(pos2(390.0, 190.0))], |ui| {
                let _ = pinned_new_buttons(
                    ui,
                    &[],
                    &NewShortcuts::default(),
                    &WindowFacts::empty(),
                    &c,
                );
            });
            fills = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => {
                        Some((r.fill, r.stroke))
                    }
                    _ => None,
                })
                .collect();
        }
        let edge = Stroke::new(1.0, c.button_edge);
        assert_eq!(fills, vec![(c.button, edge); 2], "\"+\" and \"▾\" at rest");
    }

    #[test]
    fn text_is_strong_on_the_hot_half_and_both_while_the_list_is_open() {
        let rig = Rig::new();
        let (text, strong) = (rig.colors.text, rig.colors.strong);
        assert_eq!(rig.hover(pos2(500.0, 500.0)).inks, (text, text), "rest");
        assert_eq!(rig.hover(rig.left()).inks, (strong, text), "on +New");
        assert_eq!(rig.hover(rig.right()).inks, (text, strong), "on the list");
        assert_eq!(rig.open_list_and_leave().inks, (strong, strong), "open");
    }
}
