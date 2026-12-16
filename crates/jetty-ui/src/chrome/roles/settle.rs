//! Placing a role: its target lightness from its parent ([`place`]), the way
//! it is pushed to keep its gaps ([`way`]), and the nudges that make the
//! rendered colour keep them ([`settle`]).

use jetty_config::Rgb;

use super::super::oklab::lightness;
use super::headroom::folded;
use super::table::{COUNT, Move, Role, Side, Spec};
use super::{MIN_SURFACE_GAP, SLACK};

/// A folded step's share of its full size.
const FOLD: f32 = 0.8;

/// The lightest a surface raised from the terminal may be (and one minus it
/// the darkest a recessed one may be) before its step folds: a sliver of
/// raise on a near-white terminal reads as none, so the menu bar and dialogs
/// fold darker there as they do on white.
const FOLD_CEILING: f32 = 0.97;

/// The step a nudge in [`settle`] takes.
pub(super) const NUDGE: f32 = 0.002;

/// The most nudges [`settle`] takes.
const NUDGES: u8 = 80;

/// The lightness of the colour `spec` renders as: from `l`, nudged the way
/// `own` until that colour keeps its gaps to the roles in `ls` (for a step
/// toward the text, on the `own` side of each). Colours are whole bytes,
/// which are coarse in `OKLab` near black (#010101 is already L 0.067), so
/// the gaps are measured on the colour, not the target.
pub(super) fn settle(
    spec: &Spec,
    mut l: f32,
    own: f32,
    ls: &[f32; COUNT],
    dark: bool,
    paint: &impl Fn(Role, f32) -> Rgb,
) -> f32 {
    let parent = ls[spec.parent as usize];
    let mut way = own;
    for _ in 0..NUDGES {
        let m = lightness(paint(spec.role, l));
        if keeps_its_gaps(spec, m, parent, own, ls, dark) {
            return m;
        }
        let next = (l + way * NUDGE).clamp(0.0, 1.0);
        if (next - l).abs() < NUDGE / 2.0 {
            // At the end of the range: the other way.
            way = -way;
        }
        l = next;
    }
    lightness(paint(spec.role, l))
}

/// The way `spec`, placed at `l` from `parent`, is pushed to keep a gap: the
/// way it moved from its parent. Where it sits on its parent, the way its
/// step goes: toward the text side for a step toward it (away for a negative
/// step), else up.
pub(super) fn way(spec: &Spec, l: f32, parent: f32, dark: bool) -> f32 {
    let stepped = match spec.how {
        Move::Toward => spec.step_on(dark) * if dark { 1.0 } else { -1.0 },
        Move::Surface | Move::Stack => 0.0,
    };
    let d = if (l - parent).abs() > f32::EPSILON {
        l - parent
    } else {
        stepped
    };
    if d < 0.0 { -1.0 } else { 1.0 }
}

/// Whether a role rendered at lightness `m` keeps [`MIN_SURFACE_GAP`] from
/// its parent (a raised or recessed surface) and its own gap from each role
/// it keeps apart from (beyond it the role's `way`, for a step toward or
/// away from the text), on the side each list says ([`Side`]).
fn keeps_its_gaps(
    spec: &Spec,
    m: f32,
    parent: f32,
    way: f32,
    ls: &[f32; COUNT],
    dark: bool,
) -> bool {
    let elevation =
        matches!(spec.how, Move::Surface | Move::Stack) && spec.step_on(dark).abs() > 0.0;
    if elevation && (m - parent).abs() < MIN_SURFACE_GAP {
        return false;
    }
    spec.all_gaps().all(|(other, gap, side)| {
        let o = ls[other as usize];
        let off = m - o;
        match (spec.how, side) {
            (Move::Toward, Side::Own) => way * off >= gap,
            _ => off.abs() >= gap,
        }
    })
}

/// `spec`'s target lightness, from its parent's in `ls`: the step (see
/// [`elevate`]; kept under white by the role's room, and on a light scheme
/// by [`Spec::under_white`]), then pushed its own way past each role it
/// keeps apart from.
pub(super) fn place(spec: &Spec, ls: &[f32; COUNT], dark: bool) -> f32 {
    let parent = ls[spec.parent as usize];
    let text_side = if dark { 1.0 } else { -1.0 };
    let want = spec.step_on(dark);
    let mut l = match spec.how {
        Move::Surface | Move::Stack => elevate(parent, want, spec.how).min(1.0 - spec.room),
        Move::Toward => {
            let on = if folded(spec.parent, ls, dark) {
                -1.0
            } else {
                1.0
            };
            (parent + on * text_side * want).clamp(0.0, 1.0)
        }
    };
    if !dark {
        l = l.min(1.0 - spec.under_white);
    }
    let way = way(spec, l, parent, dark);
    for (other, gap, side) in spec.all_gaps() {
        let o = ls[other as usize];
        let need = gap + SLACK;
        let pushed = o + way * need;
        let short = match (spec.how, side) {
            // Each push only moves the role's own way, so a gap already
            // kept stays kept.
            (Move::Toward, Side::Own) => way * (l - o) < need,
            _ => (l - o).abs() < need,
        };
        if short {
            l = if (0.0..=1.0).contains(&pushed) {
                pushed
            } else {
                o - way * need
            };
        }
    }
    l
}

/// `parent` raised (`want` > 0) or recessed by `want`, as `how` says: a
/// [`Move::Surface`] step whole or folded; a [`Move::Stack`] step whole, cut
/// at the end of the range, or folded. A fold goes the other way by [`FOLD`]
/// of the step, and at least the least gap.
fn elevate(parent: f32, want: f32, how: Move) -> f32 {
    let to = parent + want;
    let need = MIN_SURFACE_GAP + SLACK;
    let folded = parent - want.signum() * (want.abs() * FOLD).max(need);
    if how == Move::Surface {
        return if (1.0 - FOLD_CEILING..=FOLD_CEILING).contains(&to) {
            to
        } else {
            folded
        };
    }
    if (0.0..=1.0).contains(&to) {
        return to;
    }
    let end = if want > 0.0 { 1.0 } else { 0.0 };
    if (end - parent).abs() >= need {
        end
    } else {
        folded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_with_no_room_folds_and_a_stacked_one_stops_at_white() {
        for parent in [1.0, 0.95] {
            let folded = elevate(parent, 0.057, Move::Surface);
            assert!(folded < parent && folded > parent - 0.057, "{folded}");
        }
        assert!((elevate(0.95, 0.1, Move::Stack) - 1.0).abs() < f32::EPSILON);
        let folded = elevate(0.995, 0.05, Move::Stack);
        assert!(folded < 0.995 - MIN_SURFACE_GAP, "{folded}");
        let up = elevate(0.0, -0.02, Move::Surface);
        assert!(up >= MIN_SURFACE_GAP, "{up}");
    }
}
