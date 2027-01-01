//! The overlay's frame: where its parts go, and drawing them. In a window
//! with a workspace the Overview is a centred sheet over a dimmed window (a
//! scrim that takes every click; a click on it outside the sheet closes the
//! Overview, unless it dismisses an open menu); in a window with no workspace it fills the pane area, since
//! there is nothing behind it. Inside the sheet: the toolbar across the top,
//! the rows on the left with the footer under them, the preview on the
//! right. Space and fill separate the parts, never lines.

use egui::{Color32, CornerRadius, Id, LayerId, Order, Rect, Sense, Shadow, Vec2, pos2, vec2};

use super::feedback::{Backdrop, Feedback};
use super::overlay::{KeyboardAt, OverviewState};
use super::preview;
use super::{row_menu, rows, toolbar, toolbar_layout};
use crate::chrome::ChromeColors;
use crate::ime::Preedit;

/// Height of the footer's row under the list, in points.
const FOOTER_H: f32 = 36.0;
/// Height of the preview's heading, in points.
const TITLE_H: f32 = 26.0;
/// The least preview that is drawn, its padding included: about five columns
/// and a row. A smaller one would run past the sheet and show nothing of use.
const PREVIEW_MIN: Vec2 = vec2(60.0, 40.0);
/// Space between the sheet's edge and its parts, in points.
const PAD: f32 = 16.0;
/// Space between the toolbar and what is under it, in points.
const GAP: f32 = 12.0;
/// Space between the list and the preview, in points.
const SPLIT_GAP: f32 = 20.0;
/// The least margin around the sheet, in points.
const MARGIN: f32 = 12.0;
/// The margin's share of the window's width and height on each side (the
/// sheet's share is 80%), where it is more than [`MARGIN`].
const MARGIN_SHARE: f32 = 0.1;
/// The sheet's corner radius, in points.
const RADIUS: u8 = 12;
/// The sheet's soft shadow.
const SHADOW: Shadow = Shadow {
    offset: [0, 8],
    blur: 28,
    spread: 0,
    color: Color32::from_black_alpha(90),
};

/// Where the overlay's parts go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OverlayRects {
    /// The dimmed window behind the sheet; `None` in a window with no
    /// workspace (nothing is behind it).
    pub(crate) scrim: Option<Rect>,
    /// The sheet.
    pub(crate) sheet: Rect,
    /// The toolbar across the top of the sheet.
    pub(crate) toolbar: Rect,
    /// The rows.
    pub(crate) list: Rect,
    /// The row under the list where Clear all goes.
    pub(crate) footer: Rect,
    title: Rect,
    /// The preview pane (the grid goes inside, padded like a pane).
    pub(crate) preview: Rect,
}

impl OverlayRects {
    /// Whether there is room for the preview; if not, neither it nor its heading
    /// is drawn.
    pub(crate) fn shows_preview(&self) -> bool {
        self.preview.width() >= PREVIEW_MIN.x && self.preview.height() >= PREVIEW_MIN.y
    }

    /// The same parts for a page without a Show: where Show would have a row of its own under the search box, the
    /// content starts there. The toolbar's own parts stay where the other tabs have them.
    pub(crate) fn without_show(mut self) -> Self {
        let under_search = toolbar_layout::parts(self.toolbar).search.bottom() + GAP;
        self.list.min.y = self.list.min.y.min(under_search);
        self
    }
}

/// The margin around the sheet along an axis `size` points long: a tenth
/// of it, and at least [`MARGIN`]. Continuous, so a bigger window never
/// gets a smaller sheet.
fn sheet_margin(size: f32) -> f32 {
    (size * MARGIN_SHARE).max(MARGIN)
}

/// The list's width for the sheet's inner width `inner`: half of it, 280
/// to 640 points, and never wider than `inner`.
fn list_width(inner: f32) -> f32 {
    (inner * 0.5).clamp(280.0, 640.0).min(inner)
}

/// The overlay's layout. With a workspace: a scrim over the whole `window`
/// and the sheet centred in it, inset by [`sheet_margin`] on each axis (80%
/// of the window, less in a tiny one). Without: no scrim, and the sheet is the
/// `pane_area`. Inside the sheet the toolbar runs across the top, as high as
/// its width needs ([`toolbar_layout::height`]); the list takes the left (see
/// [`list_width`]) with the footer under it, and the preview's heading and
/// grid the rest, full height below the toolbar.
pub(crate) fn layout(window: Rect, pane_area: Rect, has_workspace: bool) -> OverlayRects {
    let (scrim, sheet) = if has_workspace {
        let sheet = window.shrink2(vec2(
            sheet_margin(window.width()),
            sheet_margin(window.height()),
        ));
        (Some(window), sheet)
    } else {
        (None, pane_area)
    };
    let inner = sheet.shrink(PAD);
    let right_of = |x: f32| x.min(inner.right()).max(inner.left());
    let below = |y: f32| y.min(inner.bottom()).max(inner.top());
    let toolbar = Rect::from_min_max(
        inner.min,
        pos2(
            inner.right(),
            below(inner.top() + toolbar_layout::height(inner.width())),
        ),
    );
    let top = below(toolbar.bottom() + GAP);
    let list_right = right_of(inner.left() + list_width(inner.width()));
    let footer_top = below(inner.bottom() - FOOTER_H).max(top);
    let list = Rect::from_min_max(pos2(inner.left(), top), pos2(list_right, footer_top));
    let footer = Rect::from_min_max(
        pos2(inner.left(), footer_top),
        pos2(list_right, inner.bottom()),
    );
    let left = right_of(list_right + SPLIT_GAP);
    let title = Rect::from_min_max(pos2(left, top), pos2(inner.right(), below(top + TITLE_H)));
    let preview = Rect::from_min_max(pos2(left, title.bottom()), inner.max);
    OverlayRects {
        scrim,
        sheet,
        toolbar,
        list,
        footer,
        title,
        preview,
    }
}

/// Where a page that takes the whole sheet is, and what holds for its keyboard.
#[derive(Clone, Copy)]
pub(crate) struct Sheet<'a> {
    pub(crate) rects: &'a OverlayRects,
    /// `[keyboard] ime`: whether input methods work on its tabs.
    pub(crate) ime: bool,
}

/// A page that takes the whole sheet, `tab`'s: Manage or Messages. It uses egui's modal
/// input for its editable fields, with the same sheet, toolbar and footer as the terminal
/// views, across both columns. `on_tabs` gives the tabs the keyboard. `body` draws the search, what
/// belongs beside it and the content; it is told first whether text was typed on the tabs, for the
/// search to take. Returns the picked tab, whether to close, and what `footer` returned.
pub(crate) fn sheet_page<R>(
    ctx: &egui::Context,
    id: Id,
    (tab, on_tabs): (toolbar::Tab, bool),
    Sheet { rects: r, ime }: Sheet<'_>,
    c: &ChromeColors,
    body: impl FnOnce(bool, &mut egui::Ui, &mut egui::Ui, &mut egui::Ui),
    footer: impl FnOnce(&mut egui::Ui) -> R,
) -> (Option<toolbar::Picked>, bool, R) {
    let area = egui::Area::new(id)
        .kind(egui::UiKind::Modal)
        .order(Order::Foreground)
        .sense(Sense::hover())
        .fixed_pos(r.sheet.min)
        .constrain(false);
    let frame = egui::Frame::NONE.fill(c.well);
    let (frame, scrim) = if r.scrim.is_some() {
        (frame.shadow(SHADOW).corner_radius(RADIUS), c.scrim)
    } else {
        (frame, Color32::TRANSPARENT)
    };
    let modal = egui::Modal::new(id)
        .area(area)
        .frame(frame)
        .backdrop_color(scrim)
        .show(ctx, |ui| {
            ui.set_max_size(r.sheet.size());
            ui.set_min_size(r.sheet.size());
            let keys = toolbar::TabKeys::Focus { take: on_tabs, ime };
            let used = toolbar::tabs(ui, r.toolbar, tab, keys, c);
            let parts = toolbar_layout::parts(r.toolbar);
            let mut control = |rect| {
                ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                )
            };
            let mut filter = control(parts.search);
            let mut show = control(parts.show);
            let right = r.toolbar.right();
            let mut content =
                ui.new_child(egui::UiBuilder::new().max_rect(r.list.with_max_x(right)));
            content.shrink_clip_rect(content.max_rect());
            body(used.typed, &mut filter, &mut show, &mut content);
            let mut row = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(r.footer.with_max_x(right))
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            row.shrink_clip_rect(row.max_rect());
            (used.picked, used.close, footer(&mut row))
        });
    let (tab, close, actions) = modal.inner;
    (
        tab,
        close || (!modal.any_popup_open && modal.backdrop_response.clicked()),
        actions,
    )
}

/// The layer [`draw`] draws the overlay in, over the whole window.
pub(crate) fn layer() -> LayerId {
    LayerId::new(Order::Middle, Id::unique("witty-overview"))
}

/// How the overlay looks: the window's colours.
pub(crate) struct Look {
    /// The chrome's colours (the sheet's fill, text).
    pub(crate) chrome: ChromeColors,
    /// The terminal background the preview's grid sits on.
    pub(crate) bg: Color32,
}

/// Draws the overlay: the scrim (taking every click the parts do not), the
/// sheet, the toolbar (the search box with the input method's `preedit`
/// after its text), the rows, the footer, the preview where it has room (its
/// grid in `grid`, prepared by the window) and the row menu, which opens beside the
/// selected row where this frame drew it. Writes nothing: returns what the
/// pointer did, for `OverviewState::apply` after the frame.
pub(crate) fn draw(
    ctx: &egui::Context,
    s: &OverviewState,
    r: &OverlayRects,
    grid: Option<Rect>,
    look: &Look,
    preedit: Option<&Preedit>,
    paint_grid: impl FnOnce(&egui::Painter),
) -> Feedback {
    let mut f = Feedback::default();
    let whole = r.scrim.unwrap_or(r.sheet);
    egui::Area::new(layer().id)
        .order(layer().order)
        .fixed_pos(whole.min)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_clip_rect(whole);
            let painter = ui.painter();
            if r.scrim.is_some() {
                painter.rect_filled(whole, 0.0, look.chrome.scrim);
                painter.add(SHADOW.as_shape(r.sheet, CornerRadius::same(RADIUS)));
                painter.rect_filled(r.sheet, CornerRadius::same(RADIUS), look.chrome.well);
            } else {
                painter.rect_filled(r.sheet, 0.0, look.chrome.well);
            }
            // Allocated first, so the parts drawn after it take their own
            // clicks and this takes every other one (nothing reaches the
            // window below). A click that dismisses the row menu or a popup
            // (the Show menu, drawn later this frame) does only that.
            f.popup_open = egui::Popup::is_any_open(ctx);
            let back = ui.allocate_rect(whole, Sense::click());
            if back.clicked()
                && let Some(p) = back.interact_pointer_pos()
            {
                if !r.sheet.contains(p) {
                    f.backdrop = Some(Backdrop::Outside);
                } else if r.shows_preview() && r.title.union(r.preview).contains(p) {
                    f.backdrop = Some(Backdrop::Preview);
                }
            }
            f.toolbar = toolbar::toolbar(ui, r.toolbar, s, &look.chrome, preedit);
            f.list = rows::rows(ui, r.list, s, &look.chrome);
            f.clear_all = toolbar::footer(ui, r.footer, s);
            if !r.shows_preview() {
                return;
            }
            let grid = grid.filter(|_| s.preview().term().is_some());
            let empty = s
                .preview()
                .term()
                .is_none()
                .then_some("Select a terminal to preview it.");
            preview::draw(
                ui,
                r.title,
                grid,
                empty.unwrap_or(s.preview().title()),
                s.keyboard() == KeyboardAt::Preview,
                (look.bg, look.chrome.preview_edge),
                paint_grid,
            );
        });
    f.menu = row_menu::menu(ctx, s, f.list.selected_rect, &look.chrome);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h))
    }

    /// A pane area under a menu bar and a tab bar.
    fn panes(w: f32, h: f32) -> Rect {
        Rect::from_min_max(pos2(0.0, 60.0), pos2(w, h))
    }

    #[test]
    fn sheet_is_centred_at_80_percent() {
        let win = window(1280.0, 800.0);
        let r = layout(win, panes(1280.0, 800.0), true);
        assert_eq!(r.scrim, Some(win));
        assert_eq!(
            r.sheet,
            Rect::from_min_size(pos2(128.0, 80.0), vec2(1024.0, 640.0))
        );
    }

    #[test]
    fn sheet_margin_is_a_tenth_of_each_axis_and_at_least_12_points() {
        assert!((sheet_margin(1280.0) - 128.0).abs() < 0.01);
        assert!((sheet_margin(600.0) - 60.0).abs() < 0.01);
        assert!((sheet_margin(100.0) - 12.0).abs() < f32::EPSILON);
        let win = window(600.0, 90.0);
        let r = layout(win, panes(600.0, 90.0), true);
        assert_eq!(r.scrim, Some(win));
        assert_eq!(
            r.sheet,
            Rect::from_min_max(pos2(60.0, 12.0), pos2(540.0, 78.0))
        );
    }

    #[test]
    fn the_sheet_never_shrinks_as_the_window_grows() {
        // No size threshold: across every width and height (the old 640×420
        // boundary included) a bigger window never gets a smaller sheet.
        let mut last = Rect::NOTHING.size();
        for w in (40..=2000).step_by(1) {
            #[allow(clippy::cast_precision_loss)]
            let w = w as f32;
            let p = layout(window(w, w * 0.6), panes(w, w * 0.6), true).sheet;
            assert!(p.width() >= last.x && p.height() >= last.y, "{w}: {p:?}");
            last = p.size();
        }
        let at = |w: f32, h: f32| layout(window(w, h), panes(w, h), true).sheet.size();
        assert!(at(640.0, 500.0).x >= at(639.0, 500.0).x);
        assert!(at(800.0, 420.0).y >= at(800.0, 419.0).y);
    }

    #[test]
    fn every_part_is_in_the_sheet_at_every_size() {
        for w in 240..=1400_u16 {
            // Every height where the toolbar and the footer run out of room.
            for h in (160..260_u16).chain((260..=900).step_by(20)) {
                let (w, h) = (f32::from(w), f32::from(h));
                for has_workspace in [true, false] {
                    let r = layout(window(w, h), panes(w, h), has_workspace);
                    for part in [r.toolbar, r.list, r.footer, r.title, r.preview] {
                        let (size, sheet) = (part.size(), r.sheet.expand(0.01));
                        assert!(size.x >= 0.0 && size.y >= 0.0, "{w}x{h}: {part:?}");
                        assert!(sheet.contains_rect(part), "{w}x{h}: {part:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn empty_window_has_no_scrim() {
        let area = panes(1280.0, 800.0);
        let r = layout(window(1280.0, 800.0), area, false);
        assert_eq!(r.scrim, None);
        assert_eq!(r.sheet, area);
    }

    #[test]
    fn list_is_half_the_sheet_clamped() {
        assert!((list_width(400.0) - 280.0).abs() < f32::EPSILON);
        assert!((list_width(2000.0) - 640.0).abs() < f32::EPSILON);
        assert!((list_width(260.0) - 260.0).abs() < f32::EPSILON);
        assert!((list_width(1000.0) - 500.0).abs() < f32::EPSILON);
        // In the layout: the default window's list is half the sheet's
        // inner width; the footer sits under it, the preview beside both.
        let r = layout(window(1280.0, 800.0), panes(1280.0, 800.0), true);
        let inner = r.sheet.shrink(PAD);
        assert!((r.list.width() - inner.width() * 0.5).abs() < 0.01);
        assert!((r.footer.top() - r.list.bottom()).abs() < f32::EPSILON);
        assert!((r.footer.width() - r.list.width()).abs() < f32::EPSILON);
        assert!(r.preview.left() > r.list.right());
        assert!(r.title.top() >= r.toolbar.bottom());
        assert!(r.list.top() >= r.toolbar.bottom());
        assert!(r.sheet.contains_rect(r.preview));
    }
}
