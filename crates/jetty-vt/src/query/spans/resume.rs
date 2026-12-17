//! Resume from both cuts, one budget of rows at a time.

use super::{
    Glyph, Lines, Point, QueryError, Screens, SpanStep, Walker, WordWalk, active_point, to_position,
};

pub(crate) fn walk_word(
    screens: &Screens,
    walk: &WordWalk,
    word_chars: &str,
    budget: usize,
) -> Result<SpanStep, QueryError> {
    let mut next = walk.clone();
    let end = active_point(screens, next.range.end)?;
    let lines = Lines::new(&screens.active().grid);
    let mut whole = Walker::new(lines, word_chars);
    let mut left = i64::try_from(budget.max(1)).unwrap_or(i64::MAX);
    let same = |g: &Glyph| g.class == walk.open.class;

    // Spend the budget on the older rows first, since they are evicted first.
    if let Some(start) = screens.locate(next.range.start) {
        if next.open.older {
            next.open.older = false;
            // A resize may put the next glyph on the cut's own row.
            if let Some(previous) = whole
                .glyph(start)
                .filter(same)
                .and_then(|cut| whole.before(&cut))
                .filter(same)
            {
                let walker = Walker {
                    top: whole.top.max(previous.first.row.saturating_sub(left - 1)),
                    ..whole
                };
                let first = walker.first(previous);
                left -= previous.first.row - first.first.row + 1;
                next.range.start = to_position(screens, first.first)?;
                next.open.older = whole.before(&first).is_some_and(|g| same(&g));
            }
        }
    } else {
        next.range.start = to_position(
            screens,
            Point {
                row: whole.top,
                col: 0,
            },
        )?;
        next.open.older = false;
    }

    // Check both cuts every step, even if we spent the whole budget on older text.
    if next.open.newer {
        let cut = whole.glyph(end).filter(same);
        next.open.newer = cut.is_some();
        if left > 0
            && let Some(cut) = cut
        {
            whole.bottom = active_point(screens, next.bound)?.row;
            next.open.newer = false;
            if let Some(after) = whole.after(&cut).filter(same) {
                let walker = Walker {
                    bottom: whole.bottom.min(after.last.row.saturating_add(left - 1)),
                    ..whole
                };
                let last = walker.last(after);
                next.range.end = to_position(screens, last.last)?;
                next.open.newer = whole.after(&last).is_some_and(|g| same(&g));
            }
        }
    }
    Ok(if next.open.older || next.open.newer {
        SpanStep::More(next)
    } else {
        SpanStep::Done(next.range)
    })
}
