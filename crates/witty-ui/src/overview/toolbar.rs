//! The toolbar, its search box and Show menu, and the footer: drawn from the
//! overlay state, returning what the pointer did.

use egui::accesskit::Role;
use egui::output::IMEOutput;
use egui::text::{CCursor, TextFormat};
use egui::{
    Align, Align2, Button, CornerRadius, IMEPurpose, Layout, Rect, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, pos2, vec2,
};

use super::elided;
use super::feedback::ToolbarFeedback;
use super::overlay::{KeyboardAt, OverviewState};
use super::overlay_types::{SHOW_FILTERS, ToolbarItem};
use super::row_text::ROW_H;
use super::row_types::{GroupBy, StateFilter};
use super::rows::{ICON_W, paint_marker};
use super::toolbar_layout::{self, SHOW_W};
use crate::chrome::ChromeColors;
use crate::chrome::segmented::segmented;
use crate::field_text;
use crate::hover::Hover as _;
use crate::ime::Preedit;
use crate::status::marker;

/// The search box's height, in points.
const SEARCH_H: f32 = 28.0;
/// The Clear all button's height in the chrome's style, in points.
pub(crate) const CLEAR_H: f32 = 26.0;
/// A view of the Overview. Messages and Manage share the tab strip but have their own rows and search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    List(GroupBy),
    Messages,
    Manage,
}

/// The tab the user went to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Picked {
    pub(crate) tab: Tab,
    /// With an arrow key, not a click: the tabs keep the keyboard.
    pub(crate) by_key: bool,
}

/// What the user did on the tabs.
pub(crate) struct TabsUsed {
    pub(crate) picked: Option<Picked>,
    pub(crate) close: bool,
    /// Text was typed while egui's focus was on them: it is for the page's
    /// search, which takes the keyboard before it is drawn.
    pub(crate) typed: bool,
}

/// What the keyboard does on the tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabKeys {
    /// The Overview's own keys act on them, or none: only the outline is drawn,
    /// when they are there.
    Outlined(bool),
    /// egui's focus is on them, as on a page that takes the whole sheet: Left
    /// and Right go to the tab beside the focused one. `take` puts it there, and
    /// `ime` lets an input method work there.
    Focus { take: bool, ime: bool },
}

/// The tabs' four labels in the button font, in points, rounded up.
const LABELS_W: f32 = 244.0;
/// The tabs' trough around and between the buttons, in points.
const TROUGH_W: f32 = 12.0;

/// What the empty search box says.
const HINT: &str = "Search terminals";

/// The keyboard's outline around the toolbar item it is on.
fn focus_outline(ui: &Ui, r: Rect, radius: u8) {
    ui.painter().rect_stroke(
        r.expand(1.0),
        CornerRadius::same(radius),
        Stroke::new(1.0, ui.visuals().selection.stroke.color),
        StrokeKind::Outside,
    );
}

/// Draws `add` in `part` of the toolbar, centred on its row, from its left or
/// its right end as `layout` goes.
fn in_part<R>(ui: &mut Ui, part: Rect, layout: Layout, add: impl FnOnce(&mut Ui) -> R) -> R {
    let builder = UiBuilder::new().max_rect(part).layout(layout);
    ui.scope_builder(builder, add).inner
}

/// The toolbar in `rect`, each control where [`toolbar_layout`] puts it: the
/// tabs, search box, Show (the workspace view only) and a Close button
/// (the mouse's way out of a window that shows only the Overview). The input
/// method's `preedit` shows in the search box. Returns what the pointer did,
/// and where the box's caret is while the keys are in it.
///
/// Drawn in one scope, and a part that is left out leaves its id unused, so that
/// no widget in or after the toolbar changes its id with the grouping or the
/// window's width.
pub(super) fn toolbar(
    ui: &mut Ui,
    rect: Rect,
    s: &OverviewState,
    c: &ChromeColors,
    preedit: Option<&Preedit>,
) -> ToolbarFeedback {
    let scope = UiBuilder::new().max_rect(rect);
    ui.scope_builder(scope, |ui| controls(ui, rect, s, c, preedit))
        .inner
}

/// The toolbar's controls (see [`toolbar`]).
fn controls(
    ui: &mut Ui,
    rect: Rect,
    s: &OverviewState,
    c: &ChromeColors,
    preedit: Option<&Preedit>,
) -> ToolbarFeedback {
    let mut clicks = ToolbarFeedback::default();
    let keyboard_is_on = |item| s.keyboard() == KeyboardAt::Toolbar && s.toolbar_item() == item;
    let parts = toolbar_layout::parts(rect);
    let from_left = Layout::left_to_right(Align::Center);
    let used = tabs(
        ui,
        rect,
        Tab::List(s.list().options().group),
        TabKeys::Outlined(keyboard_is_on(ToolbarItem::GroupBy)),
        c,
    );
    clicks.tab = used.picked.map(|p| p.tab);
    clicks.close = used.close;
    (clicks.search, clicks.caret) = in_part(ui, parts.search, from_left, |ui| {
        let has_keyboard = keyboard_is_on(ToolbarItem::Search);
        search_box(ui, s, parts.search.width(), has_keyboard, c, preedit)
    });
    if s.list().options().group == GroupBy::Workspace {
        in_part(ui, parts.show, from_left, |ui| {
            show_menu(ui, s, keyboard_is_on(ToolbarItem::Show), c, &mut clicks);
        });
    }
    clicks
}

/// Shared navigation for all four views. Returns the picked tab and Close.
pub(crate) fn tabs(
    ui: &mut Ui,
    rect: Rect,
    current: Tab,
    keys: TabKeys,
    c: &ChromeColors,
) -> TabsUsed {
    const CHOICES: [Tab; 4] = [
        Tab::List(GroupBy::Status),
        Tab::List(GroupBy::Workspace),
        Tab::Messages,
        Tab::Manage,
    ];
    let parts = toolbar_layout::parts(rect);
    let (picked, typed) = in_part(
        ui,
        parts.group,
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(Role::Group);
                node.set_label("Overview tabs");
            });
            let width = parts.group.width();
            if width < toolbar_layout::GROUP_W {
                // Share what the labels and the trough leave between the eight
                // sides of the four buttons, in the whole points egui pads by.
                let left = width - TROUGH_W - LABELS_W;
                ui.spacing_mut().button_padding.x = (left / 8.).floor().max(1.);
                if left < 8. {
                    let body = egui::TextStyle::Button.resolve(ui.style()).size;
                    let size = body * (width - TROUGH_W - 8.) / LABELS_W;
                    let size = (size * 2.).floor() / 2.;
                    ui.style_mut().override_font_id = Some(egui::FontId::proportional(size));
                }
            }
            let now = CHOICES.iter().position(|t| *t == current);
            let drawn = segmented(
                ui,
                &["Activity", "Workspaces", "Messages", "Manage"],
                now,
                None,
                c,
            );
            let (beside, typed) = match keys {
                TabKeys::Outlined(on) => {
                    if let Some(selected) = drawn.current.filter(|_| on) {
                        focus_outline(ui, selected, 3);
                    }
                    (None, false)
                }
                TabKeys::Focus { take, ime } => {
                    if let Some(id) = drawn.current_id.filter(|_| take) {
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                    let beside = drawn.focused.and_then(|i| beside(ui, i));
                    if ime && drawn.focused.is_some() {
                        take_input_method(ui, parts.search);
                    }
                    (beside, drawn.focused.is_some() && types(ui, ime))
                }
            };
            let clicked = drawn.picked.map(|i| (i, false));
            let picked = clicked.or(beside.map(|i| (i, true)));
            let picked = picked.and_then(|(i, by_key)| {
                let tab = *CHOICES.get(i)?;
                Some(Picked { tab, by_key })
            });
            (picked, typed)
        },
    );
    let close = in_part(
        ui,
        parts.close,
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.button("Close")
                .hover_text("Close the Overview")
                .clicked()
        },
    );
    TabsUsed {
        picked,
        close,
        typed,
    }
}

/// Whether this frame types text other than a space, which presses the tab. `ime`: what an input method commits counts.
fn types(ui: &Ui, ime: bool) -> bool {
    let is_text = |t: &str| t.chars().any(|c| !c.is_whitespace() && !c.is_control());
    ui.input(|i| {
        let mut events = i.events.iter();
        events.any(|e| match e {
            egui::Event::Text(t) => is_text(t),
            egui::Event::Ime(egui::ImeEvent::Commit(t)) => ime && is_text(t),
            _ => false,
        })
    })
}

/// Turns the platform's input method on while the tabs have the keyboard, at the page's search box `search`, which takes
/// what it commits. Moving the keyboard there before that would end the composition.
fn take_input_method(ui: &Ui, search: Rect) {
    ui.output_mut(|o| {
        o.ime = Some(IMEOutput {
            purpose: IMEPurpose::Normal,
            rect: search,
            cursor_rect: Rect::from_min_size(search.min, vec2(1., search.height())),
            should_interrupt_composition: false,
        });
    });
}

/// The index of the tab that Left or Right goes to from the focused tab `i`.
fn beside(ui: &Ui, i: usize) -> Option<usize> {
    let pressed = |key| ui.input(|input| input.key_pressed(key));
    if pressed(egui::Key::ArrowRight) {
        Some(i + 1)
    } else if pressed(egui::Key::ArrowLeft) {
        i.checked_sub(1)
    } else {
        None
    }
}

/// The painted search box, `width` wide, a field (`field`, bordered in
/// `field_edge`): a magnifier, the query (or the `dim` placeholder, elided
/// to the box) with the input method's `preedit` after it
/// ([`field_text::job`]) and, with the keyboard in it, a caret. Returns
/// whether it was clicked, and with the keyboard in it, the box's rect and
/// the caret's.
fn search_box(
    ui: &mut Ui,
    s: &OverviewState,
    width: f32,
    has_keyboard: bool,
    c: &ChromeColors,
    preedit: Option<&Preedit>,
) -> (bool, Option<(Rect, Rect)>) {
    let (r, resp) = ui.allocate_exact_size(vec2(width, SEARCH_H), Sense::click());
    let painter = ui.painter_at(r.expand(2.0));
    let edge = Stroke::new(crate::chrome::EDGE_W, c.field_edge);
    painter.rect(r, CornerRadius::same(6), c.field, edge, StrokeKind::Inside);
    let glass = pos2(r.left() + 14.0, r.center().y - 1.0);
    let stroke = Stroke::new(1.5, c.text);
    painter.circle_stroke(glass, 4.5, stroke);
    painter.line_segment([glass + vec2(3.3, 3.3), glass + vec2(6.5, 6.5)], stroke);
    let text_left = r.left() + 28.0;
    let text_right = r.right() - 8.0;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let half = font.size * 0.6;
    let text = painter.with_clip_rect(Rect::from_x_y_ranges(text_left..=text_right, r.y_range()));
    let query = &s.list().options().query;
    let caret = if query.is_empty() && preedit.is_none() {
        let style = (&font, c.dim);
        elided::paint(&text, HINT, text_left, text_right, r.center().y, style);
        Rect::from_x_y_ranges(
            text_left..=text_left,
            r.center().y - half..=r.center().y + half,
        )
    } else {
        let format = TextFormat {
            font_id: font.clone(),
            color: c.strong,
            ..TextFormat::default()
        };
        let (job, at) = field_text::job(query, preedit, None, &format, c);
        let galley = painter.layout_job(job);
        // A query longer than the box shows its end, where the caret
        // usually is; a caret further left (in a long preedit) stays in
        // view.
        let at = galley.pos_from_cursor(CCursor::new(at));
        let end = text_left.min(text_right - galley.size().x - 2.0);
        let start = end.max(text_left - at.left());
        let top = r.center().y - galley.size().y / 2.0;
        text.galley(pos2(start, top), galley, c.strong);
        let x = start + at.left() + 1.0;
        Rect::from_x_y_ranges(x..=x, r.center().y - half..=r.center().y + half)
    };
    if has_keyboard {
        painter.line_segment(
            [caret.left_top(), caret.left_bottom()],
            Stroke::new(1.0, c.strong),
        );
        focus_outline(ui, r, 6);
    }
    (resp.clicked(), has_keyboard.then_some((r, caret)))
}

/// The Show menu button and its menu: All, then the six statuses with
/// their markers and counts.
fn show_menu(
    ui: &mut Ui,
    s: &OverviewState,
    has_keyboard: bool,
    c: &ChromeColors,
    clicks: &mut ToolbarFeedback,
) {
    let styles = crate::chrome::menu_styles(ui.ctx(), c);
    // As wide as its longest label, the arrow at its right end: its words
    // stay put as the filter changes.
    let button = Button::new(s.list().show_label())
        .right_text("\u{25be}")
        .min_size(vec2(SHOW_W, 0.0));
    let (resp, _) = egui::containers::menu::MenuButton::from_button(button)
        .config(styles.config())
        .ui(ui, |ui| {
            ui.set_min_width(180.0);
            for (f, label) in SHOW_FILTERS.iter().zip(s.list().show_labels()) {
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                let chosen = s.list().options().filter == *f;
                if chosen {
                    ui.painter()
                        .rect_filled(r, CornerRadius::same(4), c.highlight);
                } else if resp.hovered() {
                    ui.painter().rect_filled(
                        r,
                        CornerRadius::same(4),
                        ui.visuals().widgets.hovered.weak_bg_fill,
                    );
                }
                let icon = pos2(r.left() + 6.0 + ICON_W / 2.0, r.center().y);
                if let StateFilter::Only(st) = f
                    && let Some(m) = marker(*st)
                {
                    paint_marker(ui.painter(), icon, m);
                }
                ui.painter().text(
                    pos2(r.left() + 6.0 + ICON_W + 6.0, r.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    egui::TextStyle::Body.resolve(ui.style()),
                    if chosen { c.highlight_text } else { c.strong },
                );
                if resp.clicked() {
                    clicks.filter = Some(*f);
                    ui.close();
                }
            }
        });
    if has_keyboard {
        focus_outline(ui, resp.rect, 3);
    }
    if resp.clicked() {
        clicks.show = true;
    }
}

/// The footer in `rect`: Clear all at the left when some terminal is
/// Done, Failed or New output. The row is there either way, so the list
/// never moves when it comes or goes. In a window too short for the button it
/// is not drawn. Returns whether it was clicked.
pub(super) fn footer(ui: &mut Ui, rect: Rect, s: &OverviewState) -> bool {
    if !s.clearable() || rect.height() < CLEAR_H {
        return false;
    }
    let mut clear = false;
    let builder = UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(builder, |ui| {
        clear = ui
            .button("Clear all")
            .hover_text("Mark every Done, Failed and New output terminal seen")
            .clicked();
    });
    clear
}
