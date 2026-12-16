//! The chrome's colour roles: every fill and edge a signed step in perceived
//! lightness (`OKLab` L) from the surface it sits on, so a step looks the same
//! size on dark and light schemes and across hues.
//!
//! Surfaces follow elevation: a raised surface is lighter than its parent and
//! a recessed one darker, on dark and light schemes alike; a role whose look
//! differs by polarity (the bar shade, lighter than the terminal on a dark
//! scheme and darker on a light one) takes its own step on a light scheme.
//! Where a step has no room (raised on white, recessed on black) it folds: it
//! goes the other way, smaller. On a mid tone where text would not read on
//! every fill, all roles shift away from the text, and a surface may end on
//! the other side of the terminal. Edges and pointer states step toward the
//! text side instead (lighter on a dark scheme, darker on a light one): they
//! exist for contrast, not elevation. Every role keeps the background's hue
//! at a reduced chroma. The accent, which is not in the table, has a hue of
//! its own, as the colours in `colors/inks.rs` do.
//!
//! Pure arithmetic on scheme colours: the parent makes egui colours of the
//! result and guards the text drawn on it. The child `table` holds the role
//! table, the child `settle` places each role so it keeps its gaps, the child
//! `headroom` holds the rules that keep room for the text drawn on a role and
//! the child `accent` holds the accent and the gamut fit every role is painted
//! with.

use std::ops::Index;

use jetty_config::Rgb;

use super::contrast::contrast;
use super::oklab::to_oklab;

mod accent;
mod headroom;
mod settle;
mod table;

pub(crate) use self::accent::{accent, fitted, stands_off};
use self::headroom::{cut, lift_fills};
use self::settle::{place, settle, settle_nearest, way};
pub(crate) use self::table::Role;
use self::table::{COUNT, Move, TABLE};

/// The least `OKLab` ΔL between two surfaces that touch (a bar and the
/// terminal, a tab and the tab bar, a thumb and its track). It sits just
/// under the quietest steps in the role table (about 0.02: a card's header
/// strip off its body, an Overview card off its sheet on a dark scheme, a
/// hovered tab off a resting one on a light scheme), so those steps keep
/// their size; a larger gap would push them apart.
pub(crate) const MIN_SURFACE_GAP: f32 = 0.015;

/// The least `OKLab` ΔL between an edge and both the fill inside it and the
/// surface outside it: a 1-point line needs more than a surface step to show.
pub(crate) const MIN_EDGE_GAP: f32 = 0.06;

/// The least `OKLab` ΔL between a tab's edge and its own fill, and between
/// one tab state's edge and the next: the owner's quiet tab border sits close
/// to its fill (about 0.02 to 0.03 on a dark scheme). The edge still keeps
/// [`MIN_EDGE_GAP`] from the tab bar, which is what outlines the tab.
pub(crate) const QUIET_EDGE_GAP: f32 = 0.02;

/// How far past a minimum gap a pushed role lands, so rounding to bytes
/// cannot take it under the minimum.
const SLACK: f32 = 0.004;

/// The roles' colours for one terminal background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Roles {
    colors: [Rgb; COUNT],
    /// White text contrasts more with the background than black does: the
    /// text side is lighter.
    pub dark: bool,
}

impl Index<Role> for Roles {
    type Output = Rgb;

    fn index(&self, role: Role) -> &Rgb {
        &self.colors[role as usize]
    }
}

/// The roles for a terminal background `bg`.
pub(crate) fn roles(bg: Rgb) -> Roles {
    solve(bg).0
}

/// Whether every role of `bg` was shifted away from the text for it
/// ([`lift_fills`]): a mid tone, where a step toward the text may have folded.
#[cfg(test)]
pub(crate) fn shifts(bg: Rgb) -> bool {
    solve(bg).1
}

/// The roles for `bg`, and whether [`lift_fills`] shifted them.
fn solve(bg: Rgb) -> (Roles, bool) {
    let (white, black) = (Rgb(255, 255, 255), Rgb(0, 0, 0));
    // Dark or light by the black/white crossover, not luminance 0.5: on a
    // mid grey (#999999, luminance 0.32) black reads far better than white.
    let dark = contrast(bg, white) > contrast(bg, black);
    let base = to_oklab(bg);
    let paint = |role: Role, l: f32| match TABLE.get((role as usize).wrapping_sub(1)) {
        None => bg,
        Some(spec) => fitted(l, base, spec.chroma),
    };
    // Each role's lightness as painted, which the steps read, and that of
    // the colour it is stored as, which the gaps are judged on.
    let (mut ls, mut shown) = ([base.l; COUNT], [base.l; COUNT]);
    // Each role's way from its parent, as placed.
    let mut ways = [1.0; COUNT];
    for spec in &TABLE {
        let i = spec.role as usize;
        let start = cut(spec, place(spec, &ls, dark), &ls, dark, &paint);
        ways[i] = way(spec, start, ls[spec.parent as usize], dark);
        let settled = settle(spec, start, ways[i], &shown, dark, &paint);
        (ls[i], shown[i]) = (settled.l, settled.shown);
    }
    let shifted = lift_fills(&mut ls, &paint, dark);
    if shifted {
        // The shift keeps the gaps between roles but not to the terminal, so
        // the roles settle again. A step toward the text keeps the way it was
        // placed (its gaps are on that side). A surface goes the shorter way
        // (on a tie, the shift's: away from the text): pushed on past the
        // terminal and the menu bar, the bar shade would end above the tabs
        // and cards raised on it.
        let away = if dark { -1.0 } else { 1.0 };
        for spec in &TABLE {
            let i = spec.role as usize;
            let settled = match spec.how {
                Move::Toward => settle(spec, ls[i], ways[i], &shown, dark, &paint),
                Move::Surface | Move::Stack => {
                    settle_nearest(spec, ls[i], away, &shown, dark, &paint)
                }
            };
            (ls[i], shown[i]) = (settled.l, settled.shown);
        }
    }
    let mut colors = [bg; COUNT];
    for (i, c) in colors.iter_mut().enumerate().skip(1) {
        *c = paint(TABLE[i - 1].role, ls[i]);
    }
    (Roles { colors, dark }, shifted)
}
