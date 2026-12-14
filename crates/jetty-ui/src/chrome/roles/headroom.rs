//! The role engine's text-headroom rules: where a role would leave the text
//! drawn on it nothing to reach, a step toward the text is cut back or folded
//! ([`cut`], [`folded`]), and on a mid tone every role is shifted away from
//! the text ([`lift_fills`]), so the text guard can always succeed.

use jetty_config::Rgb;

use super::super::colors::{MIN_CONTRAST, contrast};
use super::{COUNT, Move, Role, SLACK, Spec, TABLE, way};

/// The contrast the text extreme reaches on every text fill once [`lift_fills`] has
/// moved them, a little above [`MIN_CONTRAST`] so the text guard has room.
const FILL_HEADROOM: f32 = 5.0;

/// `l`, the target of a step toward the text on a fill that carries text,
/// cut back toward its parent where the text extreme (white on a dark scheme,
/// black on a light one) would read under [`FILL_HEADROOM`] on it, but never
/// short of its gaps past the roles it keeps apart from. A step toward the
/// text takes the fill toward the text's lightness, so on a mid tone it would
/// leave the text guard nothing to reach; elsewhere it changes nothing.
///
/// Where even those gaps toward the text (and the role's room beyond them)
/// leave the extreme under [`MIN_CONTRAST`], the step folds: it goes away
/// from the text, past every role it keeps apart from, as a surface folds
/// where it has no room.
pub(super) fn cut(
    spec: &Spec,
    l: f32,
    ls: &[f32; COUNT],
    dark: bool,
    paint: &impl Fn(Role, f32) -> Rgb,
) -> f32 {
    let extreme = if dark {
        Rgb(255, 255, 255)
    } else {
        Rgb(0, 0, 0)
    };
    let ratio = |l: f32| contrast(extreme, paint(spec.role, l));
    let toward_text =
        spec.how == Move::Toward && spec.step_on(dark) > 0.0 && !folded(spec.parent, ls, dark);
    if !toward_text || !spec.text || ratio(l) >= FILL_HEADROOM {
        return l;
    }
    let parent = ls[spec.parent as usize];
    let way = way(spec, l, parent, dark);
    // The furthest point from the parent the text still reads on.
    let (mut near, mut far) = (parent, l);
    for _ in 0..16 {
        let mid = f32::midpoint(near, far);
        if ratio(mid) >= FILL_HEADROOM {
            near = mid;
        } else {
            far = mid;
        }
    }
    // Along `way`, the gaps put the role at least past the furthest role it
    // keeps apart from; folded, at least past the nearest, the other way.
    let past = spec
        .gaps()
        .map(|(other, gap)| way * ls[other as usize] + gap + SLACK);
    let short = spec
        .gaps()
        .map(|(other, gap)| way * ls[other as usize] - gap - SLACK);
    let (Some(furthest), Some(nearest)) = (past.reduce(f32::max), short.reduce(f32::min)) else {
        return near;
    };
    let kept = way * (way * near).max(furthest);
    // A state stepping on from another toward the text never folds on its
    // own: the other kept room for it, or folded and took it along.
    let stacked = TABLE
        .get((spec.parent as usize).wrapping_sub(1))
        .is_some_and(|p| p.how == Move::Toward && p.step_on(dark) > 0.0 && p.text);
    if stacked || ratio((kept + way * spec.room).clamp(0.0, 1.0)) >= MIN_CONTRAST {
        kept
    } else {
        (way * nearest).clamp(0.0, 1.0)
    }
}

/// Whether `role` is a step toward the text that [`cut`] folded away from it
/// (a state stepping on from it then goes the same way).
pub(super) fn folded(role: Role, ls: &[f32; COUNT], dark: bool) -> bool {
    let Some(spec) = (role as usize).checked_sub(1).map(|i| &TABLE[i]) else {
        return false;
    };
    let text_side = if dark { 1.0 } else { -1.0 };
    spec.how == Move::Toward
        && spec.step_on(dark) > 0.0
        && text_side * (ls[role as usize] - ls[spec.parent as usize]) < 0.0
}

/// Moves every role away from the text extreme (toward black on a dark
/// scheme, toward white on a light one) by one ΔL when the extreme does not
/// reach [`MIN_CONTRAST`] on every text fill, just far enough that it reaches
/// [`FILL_HEADROOM`]. On a mid grey the fills would otherwise sit where
/// neither white nor black text reads on all of them, and the text guard
/// could not succeed; elsewhere it changes nothing. One ΔL for all keeps the
/// gaps between roles. A role that is the terminal's own colour
/// ([`Move::Terminal`]) stays: the text extreme already reads on the
/// terminal. Returns whether it moved them.
pub(super) fn lift_fills(
    ls: &mut [f32; COUNT],
    paint: &impl Fn(Role, f32) -> Rgb,
    dark: bool,
) -> bool {
    let (extreme, away) = if dark {
        (Rgb(255, 255, 255), -1.0)
    } else {
        (Rgb(0, 0, 0), 1.0)
    };
    let worst = |d: f32| {
        TABLE
            .iter()
            .filter(|s| s.text && s.how != Move::Terminal)
            .map(|s| {
                contrast(
                    extreme,
                    paint(s.role, shifted(ls[s.role as usize], away * d)),
                )
            })
            .fold(f32::INFINITY, f32::min)
    };
    if worst(0.0) >= MIN_CONTRAST {
        return false;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..16 {
        let mid = f32::midpoint(lo, hi);
        if worst(mid) >= FILL_HEADROOM {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    for (spec, l) in TABLE.iter().zip(ls.iter_mut().skip(1)) {
        if spec.how != Move::Terminal {
            *l = shifted(*l, away * hi);
        }
    }
    true
}

fn shifted(l: f32, d: f32) -> f32 {
    (l + d).clamp(0.0, 1.0)
}
