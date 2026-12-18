//! Topological graph for the current history page. Keep unfinished parent edges by object ID.
//! Only visible rows are painted. A filtered list hides edges whose endpoints may be absent.

use egui::{Align2, Color32, FontId, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use witty_protocol::{GitCommit, GitQuery};

use super::{Action, state::Board};
use crate::chrome::ChromeColors;

const STEP: f32 = 13.0;
const HEIGHT: f32 = 26.0;
const MAX_LANES: usize = 10;

pub(super) struct Lane {
    column: usize,
    incoming: Vec<(usize, usize)>,
    outgoing: Vec<(usize, usize, usize)>,
    color: usize,
    width: usize,
}

/// Track the first parent on the current lane when possible. Other heads retain their colour
/// even when removing a lane shifts them sideways.
pub(super) fn lanes(commits: &[GitCommit]) -> Vec<Lane> {
    let mut active: Vec<(&str, usize)> = Vec::new();
    let mut result = Vec::with_capacity(commits.len());
    let mut next = 0;
    for commit in commits {
        let incoming = active
            .iter()
            .enumerate()
            .take(MAX_LANES)
            .map(|(i, (_, c))| (i, *c))
            .collect();
        let column = active
            .iter()
            .position(|(id, _)| *id == commit.oid.as_str())
            .unwrap_or_else(|| {
                active.push((&commit.oid, next));
                next += 1;
                active.len() - 1
            });
        let before = active.clone();
        let (_, color) = active.remove(column);
        for (i, parent) in commit.parents.iter().enumerate() {
            if !active.iter().any(|(id, _)| *id == parent.as_str()) {
                let c = if i == 0 {
                    color
                } else {
                    next += 1;
                    next - 1
                };
                active.insert((column + i).min(active.len()), (parent, c));
            }
        }
        let mut outgoing = Vec::new();
        for (index, (id, c)) in before.iter().enumerate().take(MAX_LANES) {
            if index != column
                && let Some(to) = active.iter().position(|(other, _)| other == id)
            {
                outgoing.push((index, to, *c));
            }
        }
        for parent in &commit.parents {
            if let Some(to) = active.iter().position(|(id, _)| *id == parent.as_str()) {
                outgoing.push((column, to, active[to].1));
            }
        }
        result.push(Lane {
            column,
            incoming,
            outgoing,
            color,
            width: before.len().max(active.len()),
        });
    }
    result
}

fn ink(colors: &ChromeColors, index: usize) -> Color32 {
    [
        colors.accent,
        colors.status_text.done,
        colors.warn_text,
        colors.error_text,
        colors.text,
    ][index % 5]
}

fn paint(ui: &Ui, lane: &Lane, rect: Rect, c: &ChromeColors, head: bool) {
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let x = |col: usize| {
        rect.left()
            + 4.0
            + STEP * (f32::from(u16::try_from(col.min(MAX_LANES - 1)).unwrap_or_default()) + 0.5)
    };
    let mid = rect.center().y;
    let edge = |a: Pos2, b: Pos2, i| {
        painter.line_segment([a, b], Stroke::new(1.7, ink(c, i)));
    };
    for &(col, i) in &lane.incoming {
        edge(pos2(x(col), rect.top()), pos2(x(col), mid), i);
    }
    for &(from, to, i) in &lane.outgoing {
        edge(pos2(x(from), mid), pos2(x(to), rect.bottom()), i);
    }
    let at = pos2(x(lane.column), mid);
    if head {
        painter.circle_stroke(at, 6.0, Stroke::new(1.5, c.strong));
    }
    painter.circle_filled(at, 3.8, ink(c, lane.color));
}

pub(super) fn draw(
    ui: &mut Ui,
    board: &Board,
    selected: Option<&GitQuery>,
    search: &str,
    reveal: bool,
    c: &ChromeColors,
) -> Option<Action> {
    let data = &board.data;
    let find = search.trim().to_lowercase();
    let rows: Vec<_> = (0_u32..)
        .zip(data.commits.iter())
        .filter(|(_, commit)| {
            find.is_empty()
                || [
                    &*commit.subject,
                    &*commit.author,
                    &*commit.oid,
                    &*commit.refs,
                ]
                .iter()
                .any(|s| s.to_lowercase().contains(&find))
        })
        .collect();
    if rows.is_empty() {
        ui.label(if data.commits.is_empty() {
            "No commits yet"
        } else {
            "No matching commits in this page"
        });
        return None;
    }
    let max = board
        .lanes
        .iter()
        .map(|l| l.width)
        .max()
        .unwrap_or(1)
        .min(MAX_LANES);
    let width = if find.is_empty() {
        STEP * f32::from(u16::try_from(max).unwrap_or_default()) + 6.0
    } else {
        0.0
    };
    let mut action = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut scroll = ScrollArea::vertical()
        .id_salt("commits")
        .auto_shrink([false, false]);
    if reveal && let Some(GitQuery::Commit(index)) = selected {
        let center = (f32::from(u16::try_from(*index).unwrap_or_default()) + 0.5) * HEIGHT;
        scroll = scroll.vertical_scroll_offset((center - ui.available_height() * 0.5).max(0.0));
    }
    scroll.show_rows(ui, HEIGHT, rows.len(), |ui, range| {
        for &(i, commit) in &rows[range] {
            let q = GitQuery::Commit(i);
            let head = data.head.as_ref() == Some(&commit.oid);
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click());
            let picked = selected == Some(&q);
            super::row::background(ui, &response, picked, c);
            if width > 0.0 {
                paint(ui, &board.lanes[i as usize], rect, c, head);
            }
            describe(ui, &response, commit, width, c, head);
            if response.clicked() {
                action = Some(Action::Read(q));
            }
        }
    });
    action
}

fn describe(
    ui: &Ui,
    response: &egui::Response,
    commit: &GitCommit,
    width: f32,
    c: &ChromeColors,
    head: bool,
) {
    let rect = response.rect;
    let short_id = commit.oid.get(..8).unwrap_or(&commit.oid);
    let day = commit.date.get(..10).unwrap_or(&commit.date);
    let details = format!("{}  ·  {}  ·  {}", commit.author, day, short_id);
    let label = if commit.refs.is_empty() {
        commit.subject.to_string()
    } else {
        format!("[{}]   {}", commit.refs, commit.subject)
    };
    let right = if rect.width() > 510.0 {
        details.as_str()
    } else {
        short_id
    };
    let meta = ui
        .painter()
        .with_clip_rect(ui.clip_rect().intersect(Rect::from_x_y_ranges(
            (rect.right() - rect.width() * 0.38)..=rect.right(),
            rect.y_range(),
        )));
    let info = meta.text(
        rect.right_center() - vec2(7.0, 0.0),
        Align2::RIGHT_CENTER,
        right,
        FontId::monospace(11.0),
        c.dim,
    );
    let mut title = rect;
    title.set_left(rect.left() + width + 4.0);
    title.set_right((info.left() - 8.0).max(rect.right() - rect.width() * 0.38 - 8.0));
    ui.painter()
        .with_clip_rect(title.intersect(ui.clip_rect()))
        .text(
            title.left_center(),
            Align2::LEFT_CENTER,
            &label,
            FontId::proportional(13.0),
            if head { c.link_text } else { c.strong },
        );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{label}, {details}"))
    });
    response.clone().on_hover_ui(|ui| {
        ui.label(&label);
        ui.monospace(&*commit.oid);
        ui.label(&details);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_protocol::{WireText, WireVec};
    fn node(id: &str, parents: &[&str]) -> GitCommit {
        GitCommit {
            oid: WireText::cut(id),
            parents: WireVec::cut(parents.iter().map(|p| WireText::cut(*p)).collect()),
            ..GitCommit::default()
        }
    }

    #[test]
    fn merge_lanes_meet_at_the_common_parent() {
        let rows = lanes(&[
            node("m", &["a", "b"]),
            node("a", &["r"]),
            node("b", &["r"]),
            node("r", &[]),
        ]);
        assert_eq!(rows[0].outgoing.len(), 2);
        assert_eq!(rows[1].column, 0);
        assert_eq!(rows[2].column, 1);
        assert!(
            rows[2]
                .outgoing
                .iter()
                .any(|&(from, to, _)| from == 1 && to == 0)
        );
        assert_eq!(rows[3].incoming.len(), 1);
        assert_eq!(rows[3].outgoing, []);
    }
}
