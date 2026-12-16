//! Placing a role: its target lightness from its parent ([`place`]), the way
//! it is pushed to keep its gaps ([`way`]), and the nudges that make the
//! colour it is stored as keep them: one way ([`settle`]), or the shorter of
//! both ([`settle_nearest`], for a surface after the mid-tone shift).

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
const NUDGE: f32 = 0.002;

/// The most nudges [`settle`] takes.
const NUDGES: u8 = 80;

/// Where [`settle`] leaves a role.
#[derive(Clone, Copy, Debug)]
pub(super) struct Settled {
    /// The lightness the role is painted at, which the steps from it read.
    pub(super) l: f32,
    /// The lightness of the colour the role is stored as (`l`, painted),
    /// which the gaps are judged on.
    pub(super) shown: f32,
}

/// Settles `spec` from `l`: nudged the way `own` until the colour it is
/// stored as keeps its gaps to the roles before it, whose stored colours'
/// lightness is in `shown` (for a step toward the text, on the `own` side of
/// each).
///
/// The gaps are judged on the stored colour, not on the target or on the
/// lightness it is painted at. Colours are whole bytes, which are coarse in
/// `OKLab` near black (#010101 is already L 0.067), so a target can round
/// into a gap; and the role is painted at the lightness the target rendered
/// as, which can round again, to another byte.
pub(super) fn settle(
    spec: &Spec,
    mut l: f32,
    own: f32,
    shown: &[f32; COUNT],
    dark: bool,
    paint: &impl Fn(Role, f32) -> Rgb,
) -> Settled {
    let render = |l: f32| {
        let l = lightness(paint(spec.role, l));
        let shown = lightness(paint(spec.role, l));
        Settled { l, shown }
    };
    let mut way = own;
    for _ in 0..NUDGES {
        let settled = render(l);
        if keeps_its_gaps(spec, settled.shown, own, shown, dark) {
            return settled;
        }
        let next = (l + way * NUDGE).clamp(0.0, 1.0);
        if (next - l).abs() < NUDGE / 2.0 {
            // At the end of the range: the other way.
            way = -way;
        }
        l = next;
    }
    render(l)
}

/// [`settle`]s `spec` from `l` both ways and keeps the result nearer `l`; on
/// a tie, the one settled the way `tie`.
///
/// It compares the distance alone, not whether a result kept its gaps, so it
/// relies on [`settle`] never running out of [`NUDGES`]. A scan of every
/// background found no surface short of its gaps.
pub(super) fn settle_nearest(
    spec: &Spec,
    l: f32,
    tie: f32,
    shown: &[f32; COUNT],
    dark: bool,
    paint: &impl Fn(Role, f32) -> Rgb,
) -> Settled {
    let [first, other] = [tie, -tie].map(|way| settle(spec, l, way, shown, dark, paint));
    if (other.shown - l).abs() < (first.shown - l).abs() {
        other
    } else {
        first
    }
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

/// Whether a role stored at lightness `m` keeps [`MIN_SURFACE_GAP`] from
/// its parent (a raised or recessed surface) and its own gap from each role
/// it keeps apart from (beyond it the role's `way`, for a step toward or
/// away from the text), on the side each list says ([`Side`]). `shown` holds
/// the other roles' stored lightness.
fn keeps_its_gaps(spec: &Spec, m: f32, way: f32, shown: &[f32; COUNT], dark: bool) -> bool {
    let parent = shown[spec.parent as usize];
    let elevation =
        matches!(spec.how, Move::Surface | Move::Stack) && spec.step_on(dark).abs() > 0.0;
    if elevation && (m - parent).abs() < MIN_SURFACE_GAP {
        return false;
    }
    spec.all_gaps().all(|(other, gap, side)| {
        let off = m - shown[other as usize];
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
    use super::super::super::oklab::{Oklab, from_oklab};
    use super::super::table::TABLE;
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

    #[test]
    fn a_framed_button_is_pushed_off_the_bar_shade() {
        // The shade placed where the button would sit: the engine's own steps
        // keep the two apart on every background tried, so no scheme shows it.
        let button = &TABLE[Role::Button as usize - 1];
        let grey = |_: Role, l: f32| from_oklab(Oklab { l, a: 0.0, b: 0.0 });
        let mut shown = [0.3; COUNT];
        shown[Role::Well as usize] = 0.4;
        for way in [1.0, -1.0] {
            let off = settle(button, 0.4, way, &shown, true, &grey).shown - 0.4;
            assert!(way * off >= MIN_SURFACE_GAP, "{way}: {off:+.4}");
        }
    }
}
