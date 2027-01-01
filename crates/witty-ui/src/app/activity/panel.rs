//! Drawing one activity panel: its header, with the switch between its pages
//! where the agent can exchange messages, and its rows (mark, command,
//! duration), with an expanded row's output drawn by the parent's `output`.
//! Free functions over the parent's `PanelFrame` (what a panel reads) and
//! `PanelOutcome` (what it reports); the parent loops over the open panels
//! and acts on each outcome.
//!
//! The module `rows_tests` tests that the rows, laid out only where the
//! panel's view shows them, draw as the whole list does.

use std::time::{SystemTime, UNIX_EPOCH};

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, CornerRadius, FontId, Layout, Rect, RichText, Role, ScrollArea, Sense, Stroke,
    TextStyle, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use witty_config::PanelSide;
use witty_protocol::EntryStateView;

use super::output::output_ui;
use super::{PanelFrame, PanelOutcome};
use crate::activity::{ActivityPanel, RowView, row_text, running_duration};
use crate::app::messages::panel::{low_page_ui, page_ui};
use crate::chrome::segmented::segmented;
use crate::chrome::{ChromeColors, EDGE_W};
use crate::hover::Hover as _;
use crate::kept_text;
use crate::messages::PanelPage;
use crate::status::colours;

/// The panel's header.
const HEADER: &str = "Agent activity";
/// Padding inside the panel, in points.
const PAD: f32 = 6.0;
/// The space kept under the header, in points, beside the items' own spacing.
const HEADER_GAP: f32 = 6.0;
/// In a panel lower than this inside, which leaves no room for a button under
/// the header, the header scrolls with the Messages page, in points.
const HEADER_SCROLLS: f32 = 68.0;
/// What the switch between the pages takes beside its names and their padding,
/// in points.
const SWITCH_EDGES: f32 = 8.0;
/// The room the header keeps for the close button, in points.
const CLOSE_W: f32 = 36.0;
/// A header narrower than this, the narrowest panel's beside a scroll bar, has
/// a smaller close button, in points.
const TIGHT_W: f32 = 140.0;
/// The space beside that button's `×`, in points.
const TIGHT_PAD: f32 = 4.0;
/// The space beside a page's name in a narrow panel, in points.
const NARROW_PAD: f32 = 2.0;
/// Width of a row's mark column, in points.
const MARK_W: f32 = 18.0;
/// Space between a row's command and its duration, in points.
const GAP: f32 = 8.0;

/// Milliseconds since the Unix epoch (0 if the clock is before it).
pub(in crate::app) fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// One panel in `rect`: raised in the menu bar's shade, with a line
/// (`divider`) on the terminal's side, where its width is dragged.
pub(super) fn panel_ui(
    ui: &mut Ui,
    rect: Rect,
    side: PanelSide,
    panel: Option<&ActivityPanel>,
    f: &mut PanelFrame<'_>,
) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::ZERO, f.colors.menu_bar);
    let edge = if side == PanelSide::Left {
        rect.right() - 0.5
    } else {
        rect.left() + 0.5
    };
    let line = Stroke::new(EDGE_W, f.colors.divider);
    painter.vline(edge, rect.y_range(), line);

    let inner = rect.shrink(PAD);
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("witty-activity", f.term.0))
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    ui.set_clip_rect(inner.intersect(ui.clip_rect()));
    if let Some(page) = &mut f.messages {
        let mut out = PanelOutcome::default();
        if inner.height() < HEADER_SCROLLS {
            ScrollArea::vertical()
                .id_salt(("witty-low-panel", f.term.0))
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .show(&mut ui, |ui| {
                    header(ui, f.page, f.colors, &mut out);
                    out.ask = low_page_ui(ui, page, f.colors, f.outputs, f.now);
                });
        } else {
            header(&mut ui, f.page, f.colors, &mut out);
            out.ask = page_ui(&mut ui, page, f.colors, f.outputs, f.now);
        }
        f.out = out;
        return;
    }
    header(&mut ui, f.page, f.colors, &mut f.out);
    match panel {
        Some(p) if p.entries().len() > 0 => rows_ui(&mut ui, p, f),
        _ => {
            ui.label(RichText::new("No commands yet.").color(f.colors.dim));
        }
    }
}

/// The panel's top line: its title, or the switch between its pages with `page` the shown one, and the close button.
fn header(ui: &mut Ui, page: Option<PanelPage>, colors: &ChromeColors, out: &mut PanelOutcome) {
    let tight = ui.available_width() < TIGHT_W;
    ui.horizontal(|ui| {
        match page {
            Some(page) => out.page = switch(ui, page, colors),
            None => {
                ui.strong(HEADER);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if tight {
                ui.spacing_mut().button_padding.x = TIGHT_PAD;
            }
            if ui
                .small_button("×")
                .hover_text("Hide the activity panel")
                .clicked()
            {
                out.close = true;
            }
        });
    });
    ui.allocate_space(vec2(0.0, HEADER_GAP));
}

/// The switch between the panel's pages, `now` the shown one; the page picked.
/// In a panel too narrow for it beside the close button its text is smaller and
/// its segments closer.
fn switch(ui: &mut Ui, now: PanelPage, colors: &ChromeColors) -> Option<PanelPage> {
    let picked = ui.scope(|ui| {
        // egui's buttons are in the body style.
        let font = TextStyle::Body.resolve(ui.style());
        let names = PanelPage::NAMES.map(|n| kept_text::text(ui.ctx(), n, &font).size().x);
        let pad = ui.spacing().button_padding.x;
        let wide = names.iter().sum::<f32>() + 4.0 * pad + SWITCH_EDGES;
        if wide > ui.available_width() - CLOSE_W {
            let small = TextStyle::Small.resolve(ui.style());
            ui.style_mut().text_styles.insert(TextStyle::Body, small);
            ui.spacing_mut().button_padding.x = NARROW_PAD;
        }
        segmented(ui, &PanelPage::NAMES, Some(now.index()), None, colors).picked
    });
    picked.inner.map(PanelPage::at)
}

/// The rows, newest at the bottom, following new rows unless the user has
/// scrolled up. Only the rows the view shows are laid out, and every
/// expanded row with its output (its height is known only by drawing it,
/// and its cached layout is kept only while drawn); a run of collapsed rows
/// out of view is bare space of its height, so the content height, the
/// scroll bar and sticking to the bottom are the whole list's, but a row not
/// laid out gives no accessibility node.
fn rows_ui(ui: &mut Ui, panel: &ActivityPanel, f: &mut PanelFrame<'_>) {
    let body = TextStyle::Body.resolve(ui.style());
    let mono = TextStyle::Monospace.resolve(ui.style());
    let row_h = ui
        .text_style_height(&TextStyle::Body)
        .max(ui.text_style_height(&TextStyle::Monospace))
        + 6.0;
    ScrollArea::vertical()
        .id_salt(("witty-activity-rows", f.term.0))
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let clip = ui.clip_rect();
            let mut top = ui.cursor().top();
            // The collapsed rows out of view since the last row laid out.
            let (mut skipped, mut skipped_h) = (0, 0.0);
            for row in panel.rows() {
                // egui draws a row whose edge only touches the clip rect.
                let in_view = top <= clip.bottom() && top + row_h >= clip.top();
                if !row.expanded && !in_view {
                    skipped += 1;
                    skipped_h += row_h;
                    top += row_h;
                    continue;
                }
                if skipped > 0 {
                    ui.add_space(skipped_h);
                    // The same ids for a row however far it is scrolled.
                    ui.skip_ahead_auto_ids(skipped);
                    (skipped, skipped_h) = (0, 0.0);
                }
                let fonts = (&body, &mono);
                if row_ui(ui, row, row_h, fonts, f) {
                    f.out.toggle = Some(row.entry.id);
                }
                if row.expanded {
                    output_ui(ui, row, &mono, f);
                }
                top = ui.cursor().top();
            }
            if skipped > 0 {
                ui.add_space(skipped_h);
            }
        });
}

/// One row; returns whether it was clicked. Unfilled at rest, in `hover`
/// under the pointer, in `active` while expanded. Its duration is `dim` on
/// the panel's fill and `text` on a filled row, where `dim` is not guarded.
fn row_ui(
    ui: &mut Ui,
    row: RowView<'_>,
    row_h: f32,
    (body, mono): (&FontId, &FontId),
    f: &mut PanelFrame<'_>,
) -> bool {
    let (now, covered) = (f.now, f.covered);
    let width = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
    if ui.is_rect_visible(r) {
        let e = row.entry;
        if e.state == EntryStateView::Running && covered.is_none_or(|c| !c.contains_rect(r)) {
            f.out.running_visible = true;
        }
        let c = f.colors;
        let painter = ui.painter();
        let fill = if resp.hovered() {
            Some(c.hover)
        } else {
            row.expanded.then_some(c.active)
        };
        if let Some(fill) = fill {
            painter.rect_filled(r, CornerRadius::same(2), fill);
        }
        let mid = r.center().y;
        let mark_at = pos2(r.left() + MARK_W / 2.0 - 1.0, mid);
        paint_mark(painter, mark_at, body.size * 0.7, e.state);
        let weak = if fill.is_some() { c.text } else { c.dim };
        // Only a running row's text is formatted per frame.
        let duration = if e.state == EntryStateView::Running {
            running_duration(e, now)
        } else {
            row.duration.to_owned()
        };
        let duration = painter.layout_no_wrap(duration, body.clone(), weak);
        let dur_x = r.right() - 2.0 - duration.size().x;
        let cmd_x = r.left() + MARK_W;
        let mut job = LayoutJob::simple_singleline(row.command.to_owned(), mono.clone(), c.text);
        job.wrap = TextWrapping::truncate_at_width((dur_x - GAP - cmd_x).max(0.0));
        let command = painter.layout_job(job);
        let cmd_y = mid - command.size().y / 2.0;
        painter.galley(pos2(cmd_x, cmd_y), command, c.text);
        let dur_y = mid - duration.size().y / 2.0;
        painter.galley(pos2(dur_x, dur_y), duration, weak);
    }
    let clicked = resp.clicked();
    // Built only when an accessibility tree is being produced.
    resp.widget_info(|| {
        let t = row_text(row.entry, now);
        let label = format!("{} {} {}", t.mark, t.command, t.duration);
        WidgetInfo::labeled(Role::Button, true, label)
    });
    // Built only while hovered: the whole command and how it ended.
    resp.hover_ui(|ui| {
        ui.label(RichText::new(row.entry.command.as_str()).monospace());
        if let EntryStateView::Failed { exit: Some(code) } = row.entry.state {
            ui.label(format!("Exit status {code}"));
        }
    });
    clicked
}

/// Paints a row's mark, `size` points across, centred on `c`: ✓ passed,
/// ✗ failed, ■ interrupted, ⋯ running ([`row_text`]'s marks), in the tab
/// markers' colors (Done, Failed, Gone quiet, Working). Painted rather than
/// drawn as text: egui's bundled fonts have no ✓ or ✗.
fn paint_mark(painter: &egui::Painter, c: egui::Pos2, size: f32, state: EntryStateView) {
    let h = size / 2.0;
    let at = |x: f32, y: f32| pos2(c.x + x * h, c.y + y * h);
    match state {
        EntryStateView::Passed => {
            let stroke = Stroke::new(1.6, colours::DONE);
            painter.line_segment([at(-0.9, 0.0), at(-0.3, 0.7)], stroke);
            painter.line_segment([at(-0.3, 0.7), at(0.9, -0.7)], stroke);
        }
        EntryStateView::Failed { .. } => {
            let stroke = Stroke::new(1.6, colours::FAILED);
            painter.line_segment([at(-0.7, -0.7), at(0.7, 0.7)], stroke);
            painter.line_segment([at(-0.7, 0.7), at(0.7, -0.7)], stroke);
        }
        EntryStateView::Interrupted => {
            let square = Rect::from_center_size(c, vec2(1.2 * h, 1.2 * h));
            let fill = colours::GONE_QUIET;
            painter.rect_filled(square, CornerRadius::ZERO, fill);
        }
        EntryStateView::Running => {
            let fill = colours::WORKING;
            for x in [-0.75, 0.0, 0.75] {
                painter.circle_filled(at(x, 0.0), 0.18 * size, fill);
            }
        }
    }
}

#[cfg(test)]
mod rows_tests;
