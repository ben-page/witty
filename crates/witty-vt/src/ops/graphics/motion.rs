//! Keep ordinary image anchors with their rows when a region rotates in place.
//! Full-screen upward scrolling already preserves logical positions in history.

use std::ops::RangeInclusive;

use super::super::Ctx;
use crate::{
    Point, Position,
    state::{Screen, Screens, State},
};

impl super::Placed {
    /// Text queries clamp positions to the right edge. A placement can instead
    /// be entirely offscreen, with a visible child to its left.
    pub(super) fn anchor(&self, screens: &Screens) -> Option<Point> {
        let (mut point, past) = screens.locate_past(self.at)?;
        if past {
            let start = screens.position_at(Point { col: 0, ..point })?;
            point.col = u16::try_from(self.at.offset().checked_sub(start.offset())?).ok()?;
        }
        Some(point)
    }
}

pub(in crate::ops) fn linefeed(ctx: &mut Ctx<'_>) {
    let screen = ctx.state.screens.active();
    if !screen.in_columns()
        || !ctx.state.graphics.has_placements()
        || screen.cursor.row() != screen.margins.bottom
    {
        ctx.screen().linefeed();
        return;
    }
    rotate(ctx.state, screen.margins.region(), -1, Screen::linefeed);
}

/// Resolve a wrap before writing to the new line. A soft wrap can join two logical
/// lines, changing positions even for surviving rows below the cursor.
pub(in crate::ops) fn wrap(state: &mut State) {
    let screen = state.screens.active();
    let delta = if screen.in_columns() && screen.cursor.row() == screen.margins.bottom {
        -1
    } else {
        0
    };
    rotate(state, screen.margins.region(), delta, Screen::wrap_line);
}

pub(in crate::ops) fn rotate(
    state: &mut State,
    region: RangeInclusive<u16>,
    delta: i32,
    change: impl FnOnce(&mut Screen),
) {
    let g = &mut state.graphics;
    let screens = &mut state.screens;
    let margins = screens.active().margins;
    let full_width = !screens.active().partial_width();
    let full_up = full_width
        && delta < 0
        && *region.start() == 0
        && *region.end() + 1 == screens.active().grid.size().rows();
    if full_up || !g.has_placements() {
        change(screens.active_mut());
        return;
    }
    let first = i64::from(*region.start());
    let last = i64::from(*region.end());
    let before = g.placements.len();
    g.placements.retain_mut(|p| {
        let Some(mut point) = p.anchor(screens) else {
            return true;
        };
        if point.row < 0 {
            return true;
        }
        if (first..=last).contains(&point.row)
            && (full_width || (margins.left..=margins.right).contains(&point.col))
        {
            point.row += i64::from(delta);
            if !(first..=last).contains(&point.row) {
                return false;
            }
        }
        p.destination = Some(point);
        true
    });
    change(screens.active_mut());
    g.placements.retain_mut(|p| {
        let Some(point) = p.destination.take() else {
            return true;
        };
        let Some(start) = screens.position_at(Point { col: 0, ..point }) else {
            return false;
        };
        let Some(offset) = start.offset().checked_add(u32::from(point.col)) else {
            return false;
        };
        p.at = Position::new(start.screen(), start.line(), offset);
        true
    });
    if before != g.placements.len() {
        g.collect(screens);
    }
}
