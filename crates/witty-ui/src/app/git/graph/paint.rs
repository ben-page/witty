//! Only visible commits reach the painter. Keep every column distinct, including on compact layouts.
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

fn ink(c: &ChromeColors, index: u8) -> Color32 {
    [
        c.accent,
        c.status_text.done,
        c.warn_text,
        c.error_text,
        c.text,
    ][usize::from(index % 5)]
}

fn edges(ui: &Ui, rect: Rect, lane: &history::Lane, c: &ChromeColors, head: bool, step: f32) {
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let x = |i: u8| rect.left() + 4.0 + step * (f32::from(i) + 0.5);
    let mid = rect.center().y;
    for (i, &color) in (0_u8..).zip(&lane.incoming) {
        painter.line_segment(
            [pos2(x(i), rect.top()), pos2(x(i), mid)],
            Stroke::new(1.7, ink(c, color)),
        );
    }
    for &(from, to, color) in &lane.outgoing {
        painter.line_segment(
            [pos2(x(from), mid), pos2(x(to), rect.bottom())],
            Stroke::new(1.7, ink(c, color)),
        );
    }
    let dot = pos2(x(lane.column), mid);
    let radius = (step * 0.38).min(3.8);
    if head {
        painter.circle_stroke(dot, radius + 2.2, Stroke::new(1.5, c.strong));
    }
    painter.circle_filled(dot, radius, ink(c, lane.color));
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
    if width > 0.0
        && let Some(lane) = input.graph().lanes.get(index)
    {
        let step = (width - 7.0) / f32::from(input.graph().width.max(1));
        edges(ui, rect, lane, c, head, step);
    }
    let mut content = rect;
    content.min.x += width;
    let right = metadata(ui, content, commit, c);
    let mut left = rect.left() + width + 5.0;
    let line = |s: &str, from: f32, to: f32, font: FontId, color: Color32| {
        line_text::paint(ui.painter(), s, from, to, rect.center().y, (&font, color)).right()
    };
    if marked {
        left = line("Base", left, right, FontId::proportional(12.0), c.warn_text) + 7.0;
    }
    if !commit.refs.is_empty() {
        let end = left + (right - left) * 0.38;
        let font = FontId::proportional(12.);
        if let Some(galley) = line_text::lay_out(
            ui.painter(),
            &commit.refs,
            end - left - 10.,
            (&font, c.link_text),
        ) {
            let badge = Rect::from_min_size(
                pos2(left, rect.center().y - 9.),
                egui::vec2(galley.size().x + 10., 18.),
            );
            ui.painter().rect_filled(badge, 4., c.active);
            ui.painter().rect_stroke(
                badge,
                4.,
                Stroke::new(1., c.button_edge),
                egui::StrokeKind::Inside,
            );
            line_text::place(
                ui.painter(),
                galley,
                left + 5.,
                rect.center().y,
                c.link_text,
            );
            left = badge.right() + 7.;
        }
    }
    line(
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
