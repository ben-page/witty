//! Only visible commits reach the painter. Keep every column distinct, including on compact layouts.
use super::super::icons::Icon;
use super::{ChromeColors, GitCommit, Input, history};
use crate::line_text;
use egui::{Color32, FontId, Rect, Response, Stroke, Ui, pos2};

const STEP: f32 = 13.0;

pub(super) fn width(graph: &history::Graph, available: f32) -> f32 {
    if graph.width == 0 {
        0.0
    } else {
        let lanes = f32::from(graph.width);
        (available - 195.0).clamp(5.0 * lanes, STEP * lanes) + 7.0
    }
}

/// Each fill is the graph ink. Reverse its existing contrast pair for the label.
pub(in crate::app::git) fn lane_colors(c: &ChromeColors, index: u8) -> (Color32, Color32) {
    match index % 5 {
        0 => (c.accent, c.accent_text),
        1 => (c.status_text.done, c.well),
        2 => (c.warn_text, c.well),
        3 => (c.error_text, c.well),
        _ => (c.text, c.well),
    }
}

fn edges(ui: &Ui, rect: Rect, lane: &history::Lane, c: &ChromeColors, head: bool, step: f32) {
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let x = |i: u8| rect.left() + 4.0 + step * (f32::from(i) + 0.5);
    let mid = rect.center().y;
    for (i, &color) in (0_u8..).zip(&lane.incoming) {
        painter.line_segment(
            [pos2(x(i), rect.top()), pos2(x(i), mid)],
            Stroke::new(1.7, lane_colors(c, color).0),
        );
    }
    for &(from, to, color) in &lane.outgoing {
        painter.line_segment(
            [pos2(x(from), mid), pos2(x(to), rect.bottom())],
            Stroke::new(1.7, lane_colors(c, color).0),
        );
    }
    let dot = pos2(x(lane.column), mid);
    let radius = (step * 0.38).min(3.8);
    if head {
        painter.circle_stroke(dot, radius + 2.2, Stroke::new(1.5, c.strong));
    }
    painter.circle_filled(dot, radius, lane_colors(c, lane.color).0);
}

pub(super) fn row(
    ui: &Ui,
    r: &Response,
    commit: &GitCommit,
    input: Input<'_>,
    index: usize,
    width: f32,
    c: &ChromeColors,
) {
    let head = input.data.head.as_ref() == Some(&commit.oid);
    let marked = input.marked == Some(commit.oid.as_str());
    let selected = input.selected == Some(commit.oid.as_str())
        || input.pair.is_some_and(|(from, _)| from == &commit.oid);
    super::super::row::background(ui, r, selected, c);
    let rect = r.rect;
    let lane = input.graph().lanes.get(index);
    if width > 0.0
        && let Some(lane) = lane
    {
        let step = (width - 7.0) / f32::from(input.graph().width.max(1));
        edges(ui, rect, lane, c, head, step);
    }
    let mut content = rect;
    content.min.x += width;
    let right = metadata(ui, content, commit, c);
    let mut left = rect.left() + width + 5.0;
    let paint_text = |s: &str, from: f32, to: f32, font: FontId, color: Color32| {
        line_text::paint(ui.painter(), s, from, to, rect.center().y, (&font, color)).right()
    };
    if marked {
        left = paint_text("Base", left, right, FontId::proportional(12.0), c.warn_text) + 7.0;
    }
    if !commit.refs.is_empty() {
        let room = (right - left).max(0.);
        // Allow more chips on wide rows while reserving space for the subject.
        let budget = (room - 200.).clamp(room * 0.38, room * 0.55);
        let mut area = rect;
        area.set_left(left);
        area.set_right(left + budget);
        left = chips(ui, area, &commit.refs, lane.map_or(0, |l| l.color), c);
    }
    paint_text(
        &commit.subject,
        left,
        right,
        FontId::proportional(13.0),
        if head { c.link_text } else { c.strong },
    );
    r.widget_info(|| {
        let status = if marked { "Comparison base, " } else { "" };
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!(
                "{status}{}, {}, {}, {}, {}",
                commit.subject, commit.refs, commit.author, commit.date, commit.oid
            ),
        )
    });
    r.clone().on_hover_ui(|ui| {
        ui.label(commit.subject.as_str());
        if !commit.refs.is_empty() {
            ui.label(commit.refs.as_str());
        }
        ui.monospace(commit.oid.as_str());
        ui.label(format!("{}  ·  {}", commit.author, commit.date));
        ui.weak("Ctrl/Cmd-click a second commit to compare. Double-click to browse the tree.");
    });
}

/// Decorations come from the frozen history page. A comma is legal in a ref,
/// but a space is not, so split only on the separator written by history.
fn chips(ui: &Ui, mut area: Rect, refs: &str, color: u8, c: &ChromeColors) -> f32 {
    let names = refs.split(", ");
    let count = names.clone().count();
    let start = area.left();
    let mut end = start;
    let (fill, ink) = lane_colors(c, color);
    for (index, name) in names.enumerate() {
        let tag = name.strip_prefix("tag: ");
        let label = tag.unwrap_or(name);
        let colors = if tag.is_some() {
            (ink, fill)
        } else {
            (fill, ink)
        };
        let mut slot = area;
        if index + 1 < count {
            // Leave space for a gap and the overflow count.
            slot.max.x -= if count - index > 100 { 48. } else { 38. };
        }
        if let Some(right) = chip(ui, slot, label, colors, tag.is_some(), index == 0) {
            end = right;
            area.min.x = right + 4.;
        } else {
            let more = format!("+{}", count - index);
            if let Some(right) = chip(ui, area, &more, (c.git_panel, c.text), false, false) {
                end = right;
            }
            break;
        }
    }
    if end > start { end + 7. } else { start }
}

fn chip(
    ui: &Ui,
    area: Rect,
    label: &str,
    (fill, ink): (Color32, Color32),
    tag: bool,
    allow_elision: bool,
) -> Option<f32> {
    let icon = if tag { 18. } else { 0. };
    let galley = line_text::lay_out(
        ui.painter(),
        label,
        area.width() - icon - 10.,
        (&FontId::proportional(12.), ink),
    )?;
    if !allow_elision && galley.elided {
        return None;
    }
    let y = area.center().y;
    let rect = Rect::from_min_size(
        pos2(area.left(), y - 9.),
        egui::vec2(galley.size().x + icon + 10., 18.),
    );
    ui.painter().rect_filled(rect, 4., fill);
    if tag {
        Icon::Tag.paint(ui, pos2(rect.left() + 11., y), ink);
    }
    line_text::place(ui.painter(), galley, rect.left() + 5. + icon, y, ink);
    Some(rect.right())
}

fn metadata(ui: &Ui, rect: Rect, commit: &GitCommit, c: &ChromeColors) -> f32 {
    let short = commit.oid.get(..8).unwrap_or(&commit.oid);
    let day = commit.date.get(..10).unwrap_or(&commit.date);
    let id = rect.right() - 65.0;
    let text = |s: &str, left, right| {
        line_text::paint(
            ui.painter(),
            s,
            left,
            right,
            rect.center().y,
            (&FontId::monospace(11.0), c.dim),
        );
    };
    text(short, id, rect.right());
    if rect.width() < 500.0 {
        return id - 8.0;
    }
    let date = id - 80.0;
    text(day, date, id - 5.0);
    let author = date - (rect.width() * 0.15).min(165.0);
    text(&commit.author, author, date - 8.0);
    author - 10.0
}
