//! Where the toolbar's controls go, for the width it has: arithmetic on the
//! widths kept for them, so only the window's width moves anything in the
//! toolbar. What is typed, the filter, the grouping and the keyboard never do:
//! Show keeps the width of its longest label, and its place while the status
//! view does not draw it.
//!
//! The search box gives up width first, down to [`SEARCH_MIN`]; then the
//! controls wrap. Close ends row 1 in every arrangement, and off one row the
//! search box fills row 1 up to it:
//!
//! | Rows | From a width of | Row 1 | Row 2 | Row 3 |
//! |---|---|---|---|---|
//! | 1 | [`ONE_ROW_W`], 671 points | search, "Group by", its control, Show, Close | | |
//! | 2 | [`CONTROLS_W`], 339 points | search, Close | "Group by", its control, Show | |
//! | 3 | less | search, Close | "Group by", its control | Show |
//!
//! The words "Group by" are left out where their row is too narrow for them.
//! Row by row, left to right, the controls read in the keyboard's order
//! (`ToolbarItem::next`). In the smallest window (240 points) the toolbar is a
//! point narrower than the width kept for the Group by control, which then ends
//! in the sheet's padding. A window too short for the rows moves none of them:
//! what is under the toolbar has the height that is left.

use egui::{Rect, pos2, vec2};

/// The width kept for the Close button, in points. This and the other widths
/// are the controls' own, in the chrome's font and style, rounded up.
pub(crate) const CLOSE_W: f32 = 57.0;
/// The width kept for the words "Group by", in points.
pub(crate) const LABEL_W: f32 = 59.0;
/// The width kept for the Group by control, in points.
pub(crate) const GROUP_W: f32 = 161.0;
/// The Show button's width, in points: its longest label's.
pub(crate) const SHOW_W: f32 = 154.0;
/// The search box's least width on one row, in points.
const SEARCH_MIN: f32 = 160.0;
/// The search box's most width on one row, in points.
const SEARCH_MAX: f32 = 300.0;
/// Space between two controls, in points.
const GAP: f32 = 24.0;
/// Space between the words "Group by" and the control they name, in points.
const LABEL_GAP: f32 = 8.0;
/// A row's height, in points.
const ROW_H: f32 = 32.0;
/// Space between two rows, in points.
const ROW_GAP: f32 = 8.0;

/// The width of "Group by" and its control.
const LABELLED_W: f32 = LABEL_W + LABEL_GAP + GROUP_W;
/// The width of the Group by control and Show: what two rows need.
const CONTROLS_W: f32 = GROUP_W + GAP + SHOW_W;
/// What one row needs beside the search box.
const BESIDE_SEARCH_W: f32 = GAP + LABELLED_W + GAP + SHOW_W + GAP + CLOSE_W;
/// What one row needs.
const ONE_ROW_W: f32 = SEARCH_MIN + BESIDE_SEARCH_W;

/// Where each control goes: as wide as the width kept for it, a row high.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ToolbarParts {
    /// The search box.
    pub(crate) search: Rect,
    /// The Close button.
    pub(crate) close: Rect,
    /// The words "Group by", where they fit.
    pub(crate) label: Option<Rect>,
    /// The Group by control.
    pub(crate) group: Rect,
    /// Show's place, kept whatever the grouping.
    pub(crate) show: Rect,
}

/// How many rows a toolbar `width` wide takes.
fn rows(width: f32) -> u8 {
    if width >= ONE_ROW_W {
        1
    } else if width >= CONTROLS_W {
        2
    } else {
        3
    }
}

/// The height of a toolbar `width` wide.
pub(crate) fn height(width: f32) -> f32 {
    let rows = f32::from(rows(width));
    rows * ROW_H + (rows - 1.0) * ROW_GAP
}

/// The controls' places in the toolbar `area`, from its top down; its height
/// is [`height`]'s, less in a window too short for it.
pub(crate) fn parts(area: Rect) -> ToolbarParts {
    let at = |row: u8, left: f32, width: f32| {
        let top = area.top() + f32::from(row) * (ROW_H + ROW_GAP);
        Rect::from_min_size(pos2(left, top), vec2(width, ROW_H))
    };
    let width = area.width();
    let rows = rows(width);
    let close = at(0, area.right() - CLOSE_W, CLOSE_W);
    let search_w = if rows == 1 {
        (width - BESIDE_SEARCH_W).min(SEARCH_MAX)
    } else {
        (width - GAP - CLOSE_W).max(0.0)
    };
    let search = at(0, area.left(), search_w);
    let (row, left, has_label) = match rows {
        1 => (0, search.right() + GAP, true),
        2 => (1, area.left(), width >= LABELLED_W + GAP + SHOW_W),
        _ => (1, area.left(), width >= LABELLED_W),
    };
    let label = has_label.then(|| at(row, left, LABEL_W));
    let group = at(row, label.map_or(left, |l| l.right() + LABEL_GAP), GROUP_W);
    let show = if rows == 3 {
        at(2, area.left(), SHOW_W)
    } else {
        at(row, group.right() + GAP, SHOW_W)
    };
    ToolbarParts {
        search,
        close,
        label,
        group,
        show,
    }
}

#[cfg(test)]
mod tests {
    use super::super::overlay_types::ToolbarItem;
    use super::super::row_types::GroupBy;
    use super::*;

    /// Every whole width from `least` to 1,400 points, and the toolbar that
    /// wide, away from the origin as the sheet puts it.
    fn toolbars(least: u16) -> impl Iterator<Item = (f32, Rect)> {
        (least..=1400).map(|w| {
            let w = f32::from(w);
            (w, Rect::from_min_size(pos2(40.0, 32.0), vec2(w, height(w))))
        })
    }

    #[test]
    fn the_parts_never_overlap_or_leave_the_toolbar() {
        // From the width of the widest control, Group by's.
        assert!((GROUP_W - 161.0).abs() < f32::EPSILON);
        for (w, area) in toolbars(161) {
            let p = parts(area);
            let all: Vec<Rect> = [p.search, p.close, p.group, p.show]
                .into_iter()
                .chain(p.label)
                .collect();
            for (i, a) in all.iter().enumerate() {
                assert!(!a.is_negative(), "{w}: {a:?}");
                assert!(area.expand(0.01).contains_rect(*a), "{w}: {a:?} {area:?}");
                for b in &all[i + 1..] {
                    assert!(
                        !a.shrink(0.01).intersects(b.shrink(0.01)),
                        "{w}: {a:?} {b:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_parts_read_in_the_keyboards_order() {
        for (w, area) in toolbars(160) {
            let p = parts(area);
            let place = |item| match item {
                ToolbarItem::Search => p.search,
                ToolbarItem::GroupBy => p.group,
                ToolbarItem::Show => p.show,
            };
            let group = ToolbarItem::Search.next(GroupBy::Workspace);
            let order = [ToolbarItem::Search, group, group.next(GroupBy::Workspace)];
            let key = |item: &ToolbarItem| (place(*item).top(), place(*item).left());
            assert!(order.is_sorted_by(|a, b| key(a) < key(b)), "{w}: {p:?}");
        }
    }

    #[test]
    fn a_wider_toolbar_never_has_more_rows() {
        let mut last = f32::INFINITY;
        let mut changes = Vec::new();
        for (w, area) in toolbars(160) {
            let h = height(w);
            assert!(h <= last, "{w}: {h} after {last}");
            if h < last {
                changes.push((w, h));
            }
            last = h;
            if rows(w) == 1 {
                let search = parts(area).search.width();
                assert!((SEARCH_MIN..=SEARCH_MAX).contains(&search), "{w}: {search}");
            }
        }
        assert_eq!(changes, [(160.0, 112.0), (339.0, 72.0), (671.0, 32.0)]);
    }
}
