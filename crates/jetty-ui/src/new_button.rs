//! The tab bar's split new-tab control ([`new_tab_control`]): the main half
//! opens a tab with the default profile, `▾` lists the profiles, New Window
//! (not in single window mode) and the splits.
//!
//! One unit after the last tab, dressed as a resting tab: its fill and
//! border, with a divider in the border's colour between the halves. Only
//! the half under the pointer (or the `▾` half while its list is open) takes
//! the hovered tab's fill. Scroll style labels the main half "+ New" and
//! follows the tabs; Wrap style labels it with a bare "+", and the control
//! follows the last tab, waiting at the tab bar's right end while a tab is
//! dragged or the bottom row is scrolled out of view (see `tabs::wrap_rows`).

use egui::{Align2, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, TextStyle, Ui, pos2, vec2};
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
/// The main half's name (tooltip and accessibility label) in both tab
/// styles: the Tab menu's command.
const MAIN_NAME: &str = "New Tab";
/// The list half's name (tooltip and accessibility label) in both tab
/// styles: the Tab menu's submenu of profiles.
const LIST_NAME: &str = "New Tab with Profile";
/// Horizontal padding inside the main half.
const LABEL_PAD: f32 = 10.0;
/// Horizontal padding inside the list half.
const ARROW_PAD: f32 = 7.0;
/// Space kept above and below the divider.
const DIVIDER_INSET: f32 = 8.0;
/// Wrap style's "▾" half's width.
const PINNED_LIST_W: f32 = 20.0;
/// The width Wrap style's control takes: a tab-high "+" half and the "▾" half.
pub const PINNED_W: f32 = TAB_H + PINNED_LIST_W;
/// The bare "+" of Wrap style's control.
const GLYPH: &str = "+";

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

/// Which mark the main half carries: Wrap style's bare "+" or Scroll
/// style's "+ New".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewLabel {
    /// A bare "+" in a square half.
    Glyph,
    /// "+ New".
    Text,
}

impl NewLabel {
    /// The main half's text.
    const fn text(self) -> &'static str {
        match self {
            Self::Glyph => GLYPH,
            Self::Text => LABEL,
        }
    }
}

/// Widths of the two halves.
#[derive(Clone, Copy, PartialEq)]
struct Halves {
    main: f32,
    list: f32,
}

/// The widths of the "+ New" control's halves. Measured once per font and
/// pixel density and kept in the context, so a frame allocates nothing for
/// it, and the same whatever the pointer does (the bar never reflows on
/// hover).
fn text_halves(ui: &Ui) -> Halves {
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

/// The halves' widths for `label`: the glyph's are fixed, the text's are
/// measured.
fn halves(ui: &Ui, label: NewLabel) -> Halves {
    match label {
        NewLabel::Glyph => Halves {
            main: TAB_H,
            list: PINNED_LIST_W,
        },
        NewLabel::Text => text_halves(ui),
    }
}

/// The width the "+ New" control takes in the tab bar.
#[must_use]
pub fn button_width(ui: &Ui) -> f32 {
    let h = halves(ui, NewLabel::Text);
    h.main + h.list
}

/// Draws the split control: the main half opens a tab with the default
/// profile, the "▾" half lists the profiles. Both tab styles use it and
/// differ only in `label`. Returns the command the user chose, if any.
/// `facts` are the window's (the splits act on its focused pane).
///
/// It is one rounded shape dressed as a resting tab, with a divider inside
/// it; under the pointer (and while the list is open) only the half
/// concerned takes the hovered tab's fill, so nothing moves or changes size.
pub fn new_tab_control(
    ui: &mut Ui,
    profiles: &[ProfileLabel],
    shortcuts: &NewShortcuts,
    facts: &WindowFacts<'_>,
    colors: &ChromeColors,
    label: NewLabel,
) -> Option<Command> {
    let h = halves(ui, label);
    let (rect, _) = ui.allocate_exact_size(vec2(h.main + h.list, TAB_H), Sense::hover());
    let split = rect.left() + h.main;
    let main_rect = Rect::from_min_max(rect.min, pos2(split, rect.bottom()));
    let list_rect = Rect::from_min_max(pos2(split, rect.top()), rect.max);
    let id = ui.scope_id().with("jetty-new-tab-control");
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

    let painter = ui.painter();
    let edge = Stroke::new(EDGE_W, colors.tab_edge);
    painter.rect(
        rect,
        CornerRadius::same(RADIUS),
        colors.tab,
        edge,
        StrokeKind::Inside,
    );
    // The lit half is filled inside the border, rounded at the control's
    // own corners only.
    let fill_half = |half: Rect, left: bool| {
        let inner = half.shrink(EDGE_W);
        let r = RADIUS.saturating_sub(1);
        let corners = if left {
            CornerRadius {
                nw: r,
                sw: r,
                ne: 0,
                se: 0,
            }
        } else {
            CornerRadius {
                nw: 0,
                sw: 0,
                ne: r,
                se: r,
            }
        };
        painter.rect_filled(inner, corners, colors.tab_hover);
    };
    if main.hovered() {
        fill_half(main_rect, true);
    }
    if list.hovered() || open {
        fill_half(list_rect, false);
    }
    let x = split.round();
    painter.line_segment(
        [
            pos2(x, rect.top() + DIVIDER_INSET),
            pos2(x, rect.bottom() - DIVIDER_INSET),
        ],
        edge,
    );
    // `tab_text` is the colour a resting tab's own title uses, guarded
    // against both `tab` and `tab_hover`.
    let font = TextStyle::Button.resolve(ui.style());
    painter.text(
        main_rect.center(),
        Align2::CENTER_CENTER,
        label.text(),
        font.clone(),
        colors.tab_text,
    );
    painter.text(
        list_rect.center(),
        Align2::CENTER_CENTER,
        ARROW,
        font,
        colors.tab_text,
    );

    let picked = main.clicked().then_some(Command::NewTab);
    list_menu(&list, profiles, shortcuts, facts, colors).or(picked)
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

    /// The width the control takes for `label`.
    fn width(ui: &Ui, label: NewLabel) -> f32 {
        let h = halves(ui, label);
        h.main + h.list
    }

    /// Runs `new_tab_control` in headless frames, clicks at the point `click`
    /// picks in the button's rect, and returns the labels of the widgets
    /// reported clicked.
    fn clicked_labels(label: NewLabel, click: impl Fn(Rect) -> egui::Pos2) -> Vec<String> {
        let mut h = HeadlessUi::new(vec2(1440.0, 900.0));
        let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
        let area = std::cell::Cell::new(Rect::NOTHING);
        let mut frame = |events: Vec<egui::Event>| {
            h.frame(events, |ui| {
                ui.horizontal(|ui| {
                    let start = ui.cursor().min;
                    let _ = new_tab_control(
                        ui,
                        &[],
                        &NewShortcuts::default(),
                        &WindowFacts::empty(),
                        &colors,
                        label,
                    );
                    area.set(Rect::from_min_size(start, vec2(width(ui, label), TAB_H)));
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
        for (label, names) in [
            (NewLabel::Text, ["New Tab", "New Tab with Profile"]),
            (NewLabel::Glyph, ["New Tab", "New Tab with Profile"]),
        ] {
            assert_eq!(
                clicked_labels(label, |r| pos2(r.left() + 4.0, r.center().y)),
                vec![names[0].to_owned()],
                "{label:?}"
            );
            assert_eq!(
                clicked_labels(label, |r| pos2(r.right() - 4.0, r.center().y)),
                vec![names[1].to_owned()],
                "{label:?}"
            );
        }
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

    /// Opens the "▾" list of a button in the window `facts` describes: the headless window's next frame, with
    /// `events`, draws it and returns the command that frame picked.
    fn open_list<'a>(
        facts: &'a WindowFacts<'a>,
    ) -> impl FnMut(Vec<egui::Event>) -> (Option<Command>, crate::test_frame::Drawn) + 'a {
        let mut h = HeadlessUi::new(vec2(1440.0, 900.0));
        let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
        let area = std::rc::Rc::new(std::cell::Cell::new(Rect::NOTHING));
        let seen = std::rc::Rc::clone(&area);
        let mut frame = move |events: Vec<egui::Event>| {
            let mut picked = None;
            let drawn = h.frame(events, |ui| {
                ui.horizontal(|ui| {
                    let start = ui.cursor().min;
                    picked = new_tab_control(
                        ui,
                        &[],
                        &NewShortcuts::default(),
                        facts,
                        &colors,
                        NewLabel::Text,
                    );
                    seen.set(Rect::from_min_size(start, vec2(button_width(ui), TAB_H)));
                });
            });
            (picked, drawn)
        };
        let _ = frame(vec![]);
        let _ = frame(vec![]);
        let list = pos2(area.get().right() - 4.0, area.get().center().y);
        let _ = frame(vec![egui::Event::PointerMoved(list)]);
        let _ = frame(crate::test_events::click_at(list));
        frame
    }

    /// Opens the "▾" list of a button in the window `facts` describes and
    /// clicks its row `label`: the command the click picked.
    fn pick_from_list(facts: &WindowFacts<'_>, label: &str) -> Option<Command> {
        let mut frame = open_list(facts);
        let at = frame(vec![]).1.text_rect(label).center();
        let _ = frame(vec![egui::Event::PointerMoved(at)]);
        frame(crate::test_events::click_at(at)).0
    }

    /// New Window is in the drawn list in switcher mode and window mode, and not in single window mode.
    #[test]
    fn the_drawn_list_has_new_window_except_in_single_window_mode() {
        for (window_mode, offered) in [
            (WindowMode::Window, true),
            (WindowMode::Switcher, true),
            (WindowMode::Single, false),
        ] {
            let facts = WindowFacts {
                window_mode,
                ..showing(None)
            };
            let drawn = open_list(&facts)(vec![]).1;
            assert!(drawn.has_text("Split Right"), "{window_mode:?}: no list");
            assert_eq!(drawn.has_text("New Window"), offered, "{window_mode:?}");
        }
    }

    #[test]
    fn the_new_tab_control_s_splits_are_disabled_without_a_focused_pane() {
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

    /// What one frame of the control drew.
    struct Drawn {
        /// The width the control took.
        width: f32,
        /// What the control reserves for the same frame.
        reserved: f32,
        /// Every filled rect: its rect, fill and border, in paint order.
        fills: Vec<(Rect, egui::Color32, Stroke)>,
        /// Every line segment: its points and stroke.
        lines: Vec<([egui::Pos2; 2], Stroke)>,
        /// The main half's and the `▾`'s text colours.
        inks: (egui::Color32, egui::Color32),
    }

    /// A headless window with the control, driven frame by frame.
    struct Rig {
        headless: std::cell::RefCell<HeadlessUi>,
        colors: ChromeColors,
        area: std::cell::Cell<Rect>,
        label: NewLabel,
    }

    impl Rig {
        fn new(label: NewLabel) -> Self {
            let rig = Self {
                headless: std::cell::RefCell::new(HeadlessUi::new(vec2(1440.0, 900.0))),
                colors: crate::chrome::chrome_colors(&jetty_config::ColorScheme::default()),
                area: std::cell::Cell::new(Rect::NOTHING),
                label,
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
                    let _ = new_tab_control(
                        ui,
                        &[],
                        &NewShortcuts::default(),
                        &WindowFacts::empty(),
                        &self.colors,
                        self.label,
                    );
                    reserved = width_of(ui, self.label);
                    self.area
                        .set(Rect::from_min_size(start, vec2(reserved, TAB_H)));
                });
                width = r.response.rect.width();
            });
            let mut fills = Vec::new();
            let mut lines = Vec::new();
            let mut texts = Vec::new();
            for s in &out.shapes {
                match &s.shape {
                    egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => {
                        fills.push((r.rect, r.fill, r.stroke));
                    }
                    egui::Shape::LineSegment { points, stroke } => lines.push((*points, *stroke)),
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
                lines,
                inks: (ink(self.label.text()), ink(ARROW)),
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

    fn width_of(ui: &Ui, label: NewLabel) -> f32 {
        width(ui, label)
    }

    const AWAY: egui::Pos2 = pos2(500.0, 500.0);
    const LABELS: [NewLabel; 2] = [NewLabel::Glyph, NewLabel::Text];

    #[test]
    fn the_reserved_width_is_the_same_hovered_open_or_at_rest() {
        for label in LABELS {
            let rig = Rig::new(label);
            let rest = rig.hover(AWAY);
            assert!(rest.width > 0.0, "{label:?}");
            assert_eq!(
                rest.width, rest.reserved,
                "{label:?}: takes what it reserves"
            );
            let on_main = rig.hover(rig.left());
            let on_list = rig.hover(rig.right());
            let open = rig.open_list_and_leave();
            for (state, d) in [("main", &on_main), ("list", &on_list), ("open", &open)] {
                assert_eq!(d.width, rest.width, "{label:?}: drawn width, {state}");
                assert_eq!(d.reserved, rest.reserved, "{label:?}: reserved, {state}");
            }
        }
    }

    #[test]
    fn the_wrap_width_is_the_width_the_layout_reads() {
        let rig = Rig::new(NewLabel::Glyph);
        assert_eq!(rig.hover(AWAY).width, PINNED_W);
    }

    #[test]
    fn the_new_tab_control_is_one_shape() {
        for label in LABELS {
            let rig = Rig::new(label);
            let c = rig.colors;
            let rest = rig.hover(AWAY);
            assert_eq!(rest.fills.len(), 1, "{label:?}: one filled rect");
            let (shape, fill, border) = rest.fills[0];
            assert_eq!(shape.height(), TAB_H, "{label:?}");
            assert_eq!(fill, c.tab, "{label:?}");
            assert_eq!(border, Stroke::new(1.0, c.tab_edge), "{label:?}");
            assert_eq!(rest.lines.len(), 1, "{label:?}: one divider");
            let ([a, b], line) = rest.lines[0];
            assert_eq!(line, Stroke::new(1.0, c.tab_edge), "{label:?}");
            assert_eq!(a.x, b.x, "{label:?}: vertical");
            assert!(shape.x_range().contains(a.x), "{label:?}: inside");
            assert_eq!(a.y - shape.top(), DIVIDER_INSET, "{label:?}: top inset");
            assert_eq!(
                shape.bottom() - b.y,
                DIVIDER_INSET,
                "{label:?}: bottom inset"
            );
            assert_eq!(rest.inks, (c.tab_text, c.tab_text), "{label:?}: text");
        }
    }

    #[test]
    fn a_click_on_the_plus_half_opens_a_tab_and_on_the_arrow_half_opens_the_list() {
        for label in LABELS {
            let click = |at: fn(Rect) -> egui::Pos2| {
                let mut h = HeadlessUi::new(vec2(1440.0, 900.0));
                let colors = crate::chrome::chrome_colors(&jetty_config::ColorScheme::default());
                let area = std::cell::Cell::new(Rect::NOTHING);
                let mut frame = |events: Vec<egui::Event>| {
                    let mut picked = None;
                    let drawn = h.frame(events, |ui| {
                        ui.horizontal(|ui| {
                            let start = ui.cursor().min;
                            picked = new_tab_control(
                                ui,
                                &[],
                                &NewShortcuts::default(),
                                &WindowFacts::empty(),
                                &colors,
                                label,
                            );
                            area.set(Rect::from_min_size(start, vec2(width(ui, label), TAB_H)));
                        });
                    });
                    (picked, drawn)
                };
                let _ = frame(vec![]);
                let _ = frame(vec![]);
                let p = at(area.get());
                let _ = frame(vec![egui::Event::PointerMoved(p)]);
                let picked = frame(crate::test_events::click_at(p)).0;
                let open = frame(vec![]).1.has_text("New Window");
                (picked, open)
            };
            let on_plus = click(|r| pos2(r.left() + 4.0, r.center().y));
            assert_eq!(on_plus, (Some(Command::NewTab), false), "{label:?}: +");
            let on_arrow = click(|r| pos2(r.right() - 4.0, r.center().y));
            assert_eq!(on_arrow, (None, true), "{label:?}: ▾ lists");
        }
    }

    #[test]
    fn only_the_half_under_the_pointer_lights() {
        for label in LABELS {
            let rig = Rig::new(label);
            let c = rig.colors;
            let rest = rig.hover(AWAY);
            assert_eq!(rest.fills.len(), 1, "{label:?}: rest");
            let split = rest.lines[0].0[0].x;
            let base = rest.fills[0].0;
            // The lit half's fill, and which half it covers.
            let lit = |d: &Drawn| -> Vec<(bool, egui::Color32)> {
                d.fills
                    .iter()
                    .skip(1)
                    .map(|(r, f, _)| (r.center().x < split, *f))
                    .collect()
            };
            let on_plus = rig.hover(rig.left());
            assert_eq!(lit(&on_plus), vec![(true, c.tab_hover)], "{label:?}: on +");
            let on_arrow = rig.hover(rig.right());
            assert_eq!(
                lit(&on_arrow),
                vec![(false, c.tab_hover)],
                "{label:?}: on ▾"
            );
            // The base shape is `tab` throughout, and nothing moves.
            for d in [&on_plus, &on_arrow] {
                assert_eq!(d.fills[0], (base, c.tab, Stroke::new(1.0, c.tab_edge)));
                assert_eq!(d.lines, rest.lines, "{label:?}: the divider stays");
            }
            let open = rig.open_list_and_leave();
            assert_eq!(lit(&open), vec![(false, c.tab_hover)], "{label:?}: open");
            assert_eq!(open.inks, (c.tab_text, c.tab_text), "{label:?}: text stays");
        }
    }

    #[test]
    fn a_pressed_row_of_the_list_reads() {
        use crate::chrome::{MIN_CONTRAST, apply_style, chrome_colors, contrast32};
        let shortcuts = NewShortcuts::new(&jetty_config::default_bindings());
        let shortcut = shortcuts
            .of(CommandId::SplitRight)
            .expect("Split Right has a default shortcut");
        let facts = WindowFacts {
            has_workspace: true,
            focused: Some(TerminalId::from(1)),
            ..WindowFacts::empty()
        };
        for name in ["crisp-dark", "gruvbox-dark"] {
            let colors = chrome_colors(&jetty_config::scheme(name).expect("a built-in scheme"));
            let mut h = HeadlessUi::new(vec2(1440.0, 900.0));
            apply_style(&h.ctx, &colors);
            let mut frame = |events| {
                h.frame(events, |ui| {
                    let label = NewLabel::Text;
                    let _ = new_tab_control(ui, &[], &shortcuts, &facts, &colors, label);
                })
            };
            let _ = frame(vec![]);
            let arrow = frame(vec![]).text_rect(ARROW).center();
            let _ = frame(vec![egui::Event::PointerMoved(arrow)]);
            let mut drawn = frame(crate::test_events::click_at(arrow));
            // Until the list has faded in.
            for _ in 0..12 {
                drawn = frame(vec![]);
            }
            let row = drawn.text_rect(shortcut).center();
            let _ = frame(vec![egui::Event::PointerMoved(row)]);
            let drawn = frame(vec![crate::test_events::primary(row, true)]);
            let fill = drawn.fill_under(shortcut);
            assert_eq!(fill, colors.menu_hover, "{name}");
            let r = contrast32(drawn.text_color(shortcut), fill);
            assert!(r >= MIN_CONTRAST, "{name}: {shortcut:?} reads {r:.2}");
        }
    }
}
