//! Keep the four tabs, search, Show and Close on one row when possible.
//! On narrower sheets search and Show move below the tabs. Reserve Show's
//! slot on Activity too, so switching tabs never moves the list.

use egui::{Rect, pos2, vec2};

/// The width kept for the Close button, in points. This and the other widths
/// are the controls' own, in the chrome's font and style, rounded up.
pub(crate) const CLOSE_W: f32 = 57.0;
/// The four tabs with the standard button padding.
pub(crate) const GROUP_W: f32 = 336.;
/// The Show button's width, in points: its longest label's.
pub(crate) const SHOW_W: f32 = 154.0;
/// The search box's least width on one row, in points.
const SEARCH_MIN: f32 = 160.0;
/// The search box's most width on one row, in points.
const SEARCH_MAX: f32 = 300.0;
/// Space between two controls, in points.
const GAP: f32 = 24.0;
/// A row's height, in points.
const ROW_H: f32 = 32.0;
/// Space between two rows, in points.
const ROW_GAP: f32 = 8.0;

const CONTROLS_W: f32 = SEARCH_MIN + GAP + SHOW_W;
const ONE_ROW_W: f32 = GROUP_W + GAP + CONTROLS_W + GAP + CLOSE_W;

/// Where each control goes: as wide as the width kept for it, a row high.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ToolbarParts {
    /// The search box.
    pub(crate) search: Rect,
    /// The Close button.
    pub(crate) close: Rect,
    /// The tabs.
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
    // On two rows the tabs share theirs with Close, and get narrower for it.
    let beside = if rows == 2 { GAP + CLOSE_W } else { 0.0 };
    let group = at(0, area.left(), GROUP_W.min(width - beside));
    let close = at(u8::from(rows == 3), area.right() - CLOSE_W, CLOSE_W);
    let search = match rows {
        1 => at(
            0,
            group.right() + GAP,
            (width - ONE_ROW_W + SEARCH_MIN).min(SEARCH_MAX),
        ),
        2 => at(1, area.left(), width - SHOW_W - GAP),
        _ => at(1, area.left(), (width - GAP - CLOSE_W).max(0.)),
    };
    let show = if rows == 3 {
        at(2, area.left(), SHOW_W)
    } else {
        at(rows - 1, search.right() + GAP, SHOW_W)
    };
    ToolbarParts {
        search,
        close,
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
        for (w, area) in toolbars(160) {
            let p = parts(area);
            let all = [p.search, p.close, p.group, p.show];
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
            let search = ToolbarItem::GroupBy.next(GroupBy::Workspace);
            let order = [
                ToolbarItem::GroupBy,
                search,
                search.next(GroupBy::Workspace),
            ];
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
        assert_eq!(
            changes,
            [(160.0, 112.0), (CONTROLS_W, 72.0), (ONE_ROW_W, 32.0)]
        );
    }
}
