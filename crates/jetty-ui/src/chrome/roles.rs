//! The chrome's colour roles: every fill and edge a signed step in perceived
//! lightness (`OKLab` L) from the surface it sits on, so a step looks the same
//! size on dark and light schemes and across hues.
//!
//! Surfaces follow elevation: a raised surface is lighter than its parent and
//! a recessed one darker, on dark and light schemes alike; a role whose look
//! differs by polarity (the tab bar's shade, lighter than the terminal on a
//! dark scheme and darker on a light one) takes its own step on a light
//! scheme. Where a step has no room (raised on white, recessed on black) it
//! folds: it goes the other way, smaller. Edges and pointer states step
//! toward the text side instead (lighter on a dark scheme, darker on a light
//! one): they exist for contrast, not elevation. Every role keeps the
//! background's hue at a reduced chroma; the accent is the one role with a
//! hue of its own.
//!
//! Pure arithmetic on scheme colours: the parent makes egui colours of the
//! result and guards the text drawn on it. The child `headroom` holds the
//! rules that keep room for the text drawn on a role; the child `accent`
//! holds the accent and the gamut fit every role is painted with.

use std::ops::Index;

use jetty_config::Rgb;

use super::colors::contrast;
use super::oklab::{lightness, to_oklab};

mod accent;
mod headroom;

pub(crate) use self::accent::accent;
use self::accent::fitted;
use self::headroom::{cut, folded, lift_fills};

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

/// A folded step's share of its full size.
const FOLD: f32 = 0.8;

/// The lightest a surface raised from the terminal may be (and one minus it
/// the darkest a recessed one may be) before its step folds: a sliver of
/// raise on a near-white terminal reads as none, so the menu bar and dialogs
/// fold darker there as they do on white.
const FOLD_CEILING: f32 = 0.97;

/// The share of the background's chroma a surface keeps: solarized stays
/// blue-ish and gruvbox warm without a bar inventing a hue.
const SURFACE_CHROMA: f32 = 0.5;

/// The share of the background's chroma an edge keeps.
const EDGE_CHROMA: f32 = 0.35;

/// Light schemes' scale on the edges' and scroll bars' steps toward the text:
/// a line on a near-white surface needs a little more ΔL to read as strongly.
const LIGHT_EDGE: f32 = 1.15;

/// Light schemes' scale on the × button's hover fill: the dark scheme's step
/// would make it as dark as an edge on a light tab.
const LIGHT_CLOSE: f32 = 0.55;

/// A pressed widget's step on from a hovered one.
const ACTIVE_STEP: f32 = 0.025;

/// The margin a pointer state's room keeps for [`settle`]'s nudges, so the
/// state stepping on from it still has the room once both are placed.
const SETTLE_ROOM: f32 = 0.01;

/// The room [`Role::Sunk`] leaves under white for the surfaces raised on it
/// (the pill, its hover, the selection), so they stay apart where the
/// background is near white.
const SUNK_ROOM: f32 = 0.10;

/// The room under white a light scheme's tab ramp keeps for each fill that
/// steps lighter past a role (a resting tab, then the hovered tab, the
/// selected tab, the picker and the hovered picker): a surface gap with its
/// slack, and a little for whole bytes. See [`Spec::under_white`].
const RAMP_STEP: f32 = 0.02;

/// A chrome colour role. [`Role::Bg`] is the terminal's background, the root
/// every other role steps from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Bg,
    MenuBar,
    Popup,
    Well,
    Sunk,
    Hover,
    Active,
    PopupHover,
    Menu,
    MenuHover,
    Field,
    Tab,
    TabHover,
    TabActive,
    Picker,
    PickerHover,
    Pill,
    PillHover,
    Selection,
    Card,
    CardHeader,
    CardHover,
    Button,
    ButtonHover,
    HintEdge,
    TabEdge,
    TabHoverEdge,
    TabActiveEdge,
    PickerEdge,
    ButtonEdge,
    FieldEdge,
    CardEdge,
    PreviewEdge,
    CloseHover,
    ScrollTrack,
    ScrollThumb,
}

/// The number of roles, [`Role::Bg`] included.
const COUNT: usize = Role::ScrollThumb as usize + 1;

/// How a role steps from its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Move {
    /// Elevation from the terminal: a positive step raises (lighter), a
    /// negative one recesses (darker), on every scheme. Taken whole while it
    /// stays within [`FOLD_CEILING`], else folded.
    Surface,
    /// Elevation from another surface, as [`Move::Surface`], but cut at white
    /// (or black) where the whole step has no room and [`MIN_SURFACE_GAP`]
    /// does; folded only where even that has none. [`Role::Sunk`] leaves room
    /// for what is raised on it, so the selection can reach white.
    Stack,
    /// Toward the text side: lighter on a dark scheme, darker on a light one;
    /// a negative step goes away from the text.
    Toward,
}

/// One row of the role table.
#[derive(Clone, Copy, Debug)]
struct Spec {
    role: Role,
    parent: Role,
    how: Move,
    /// The step's `OKLab` ΔL on a dark scheme.
    step: f32,
    /// The step's `OKLab` ΔL on a light scheme: its sign may differ from
    /// `step`'s where the role's look differs by polarity.
    light_step: f32,
    /// The share of the background's chroma the role keeps.
    chroma: f32,
    /// Roles this one keeps at least `gap` from: pushed further its own way
    /// (toward the text, or the way its step went) past each.
    apart: &'static [Role],
    gap: f32,
    /// Roles this one keeps only [`QUIET_EDGE_GAP`] from, the same way: a
    /// tab's edge from its own fill and from the edge a state before it.
    quiet: &'static [Role],
    /// Roles this one keeps `gap` from on either side, pushed its own way
    /// only where it is short: a step toward the text that may sit on the
    /// far side of one of them.
    beside: &'static [Role],
    /// The ΔL kept free for what steps from this role: under white for
    /// [`Role::Sunk`], beyond it toward the text for a pointer state.
    room: f32,
    /// On a light scheme, the ΔL this role keeps free under white for the
    /// tab ramp's fills that step lighter past it, so each keeps its gap:
    /// where white is nearer, the role is placed that far under it, darker
    /// than its step, and the ramp folds down instead of the picker meeting
    /// the selected tab at white. A dark scheme's ramp heads for the text,
    /// whose room [`cut`] keeps.
    under_white: f32,
    /// Text is drawn on this fill, so [`lift_fills`] counts it.
    text: bool,
}

const fn stack(role: Role, parent: Role, step: f32) -> Spec {
    Spec {
        role,
        parent,
        how: Move::Stack,
        step,
        light_step: step,
        chroma: SURFACE_CHROMA,
        apart: &[],
        gap: MIN_SURFACE_GAP,
        quiet: &[],
        beside: &[],
        room: 0.0,
        under_white: 0.0,
        text: true,
    }
}

const fn surface(role: Role, step: f32) -> Spec {
    Spec {
        how: Move::Surface,
        ..stack(role, Role::Bg, step)
    }
}

const fn toward(role: Role, parent: Role, step: f32) -> Spec {
    Spec {
        how: Move::Toward,
        ..stack(role, parent, step)
    }
}

/// An edge: a step from the terminal's background toward the text, kept
/// [`MIN_EDGE_GAP`] past the fill inside it and the surface outside it.
const fn edge(role: Role, step: f32, apart: &'static [Role]) -> Spec {
    Spec {
        light_step: step * LIGHT_EDGE,
        chroma: EDGE_CHROMA,
        apart,
        gap: MIN_EDGE_GAP,
        text: false,
        ..toward(role, Role::Bg, step)
    }
}

impl Spec {
    const fn apart(self, apart: &'static [Role]) -> Self {
        Spec { apart, ..self }
    }

    /// This spec with its step on a light scheme set to `light_step`.
    const fn light(self, light_step: f32) -> Self {
        Spec { light_step, ..self }
    }

    /// The step on a dark (`dark`) or light scheme.
    fn step_on(&self, dark: bool) -> f32 {
        if dark { self.step } else { self.light_step }
    }

    /// Each role this one keeps past its own way (see [`Spec::apart`]), with
    /// the gap it keeps from it.
    fn gaps(&self) -> impl Iterator<Item = (Role, f32)> + Clone + '_ {
        let full = self.apart.iter().map(|&r| (r, self.gap));
        full.chain(self.quiet.iter().map(|&r| (r, QUIET_EDGE_GAP)))
    }

    /// This spec keeping `steps` [`RAMP_STEP`]s under white on a light
    /// scheme (its `under_white`).
    const fn room_under_white(self, steps: f32) -> Self {
        Spec {
            under_white: steps * RAMP_STEP,
            ..self
        }
    }

    /// Each role this one keeps apart from, with its gap and the side it
    /// keeps it on.
    fn all_gaps(&self) -> impl Iterator<Item = (Role, f32, Side)> + '_ {
        let own = self.gaps().map(|(r, gap)| (r, gap, Side::Own));
        let either = self.beside.iter().map(|&r| (r, self.gap, Side::Either));
        own.chain(either)
    }
}

/// The side of another role a role keeps its gap on (see [`Spec`]'s lists).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// Past it the role's own way ([`Spec::apart`], [`Spec::quiet`]).
    Own,
    /// Either side ([`Spec::beside`]).
    Either,
}

use Role as R;

/// Every role but [`Role::Bg`], each after its parent and the roles it keeps
/// apart from. Steps are tuned to the approved mockups (spec "Roles and
/// calibration", and the tab bar feedback design's Goal 1); the property
/// tests hold them to the gaps.
const TABLE: [Spec; COUNT - 1] = [
    // The menu bar and dialogs are raised; menus sit a shade away from the
    // text. Both rise clear of the bar shade on a dark scheme (a dialog holds
    // the settings pane, which is the bar shade); on a light one they fold
    // darker on near white, as they always have.
    surface(R::MenuBar, 0.068).light(0.057),
    surface(R::Popup, 0.068).light(0.046),
    // The bar shade: the tab bar, the settings pane, the Overview sheet.
    // Lighter than the terminal on a dark scheme, clearly darker on a light
    // one.
    surface(R::Well, 0.045)
        .light(-0.10)
        .apart(&[R::MenuBar, R::Popup]),
    // A recess from the terminal, never painted: the ground the activity
    // pill and the Overview's selection step from, so they keep their look
    // whatever the bar shade does.
    Spec {
        room: SUNK_ROOM,
        text: false,
        ..surface(R::Sunk, -0.02).apart(&[R::MenuBar, R::Popup])
    },
    // Pointer states keep a gap from the fill they change, toward the text,
    // or away from it where the text would not read there.
    // A press steps on from the hover, the way the hover went; the hover keeps
    // room for it. The hover also fills an Overview row off a card, on the
    // bar shade: apart from it on either side, as a light scheme's bar shade
    // sits below the bar by more than the hover's step.
    Spec {
        room: ACTIVE_STEP + SETTLE_ROOM,
        beside: &[R::Well],
        ..toward(R::Hover, R::MenuBar, 0.035).apart(&[R::MenuBar])
    },
    toward(R::Active, R::Hover, ACTIVE_STEP).apart(&[R::Hover]),
    toward(R::PopupHover, R::Popup, 0.045).apart(&[R::Popup]),
    // A shade further from the text than the terminal, and past the bar
    // where the bar is further.
    toward(R::Menu, R::Bg, -0.02).apart(&[R::MenuBar]),
    toward(R::MenuHover, R::Menu, 0.06).apart(&[R::Menu]),
    // Fields are the terminal's own background, kept apart from the bar
    // shade and dialogs (inset in the settings pane on a dark scheme).
    Spec {
        chroma: 1.0,
        ..stack(R::Field, R::Bg, 0.0).apart(&[R::Well, R::Popup])
    },
    // The tab ramp, lighter at each step on both polarities: a resting tab
    // raised from the bar shade, a hovered one a step more, the selected tab,
    // the picker and the hovered picker. On a light scheme each keeps room
    // under white for the fills past it, so near white the ramp steps down
    // from white instead of meeting at it.
    stack(R::Tab, R::Well, 0.035)
        .light(0.06)
        .apart(&[R::Well])
        .room_under_white(4.0),
    stack(R::TabHover, R::Tab, 0.025)
        .light(0.02)
        .apart(&[R::Tab])
        .room_under_white(3.0),
    // The selected tab: the brightest tab, a large step past a hovered one
    // (toward the text on a dark scheme, cut back or folded where its text
    // would not read; away from it on a light one).
    toward(R::TabActive, R::TabHover, 0.075)
        .light(-0.075)
        .apart(&[R::TabHover, R::Tab, R::Well])
        .room_under_white(2.0),
    // The workspace picker: the strongest neutral fill on the bar, the least
    // gap past the selected tab (toward the text on a dark scheme, folding
    // only where the selected tab folds; away from it on a light one).
    toward(R::Picker, R::TabActive, MIN_SURFACE_GAP + SLACK)
        .light(-(MIN_SURFACE_GAP + SLACK))
        .apart(&[R::Well, R::Tab, R::TabActive])
        .room_under_white(1.0),
    // Hovered or open, a step further the picker's way: lighter on both
    // polarities (the picker leaves it room under white on a light scheme);
    // clear of every tab fill and the bar on either side.
    Spec {
        beside: &[R::Picker, R::TabActive, R::TabHover, R::Tab, R::Well],
        ..toward(R::PickerHover, R::Picker, 0.025).light(-0.025)
    },
    // The activity panel's "N commands" pill at rest and hovered, and the
    // Overview's selected header and rows: the tab fills from before the bar
    // shade followed the polarity, on the old recess.
    stack(R::Pill, R::Sunk, 0.035).apart(&[R::Sunk, R::MenuBar]),
    stack(R::PillHover, R::Pill, 0.025).apart(&[R::Pill]),
    stack(R::Selection, R::PillHover, 0.075).apart(&[R::PillHover]),
    // Cards stay raised on the Overview sheet (a step, so a selected
    // header's `Selection` still stands off the header strip); on a light
    // scheme as far as the terminal's own lightness.
    stack(R::Card, R::Well, 0.02)
        .light(0.10)
        .apart(&[R::Well, R::Selection]),
    // Toward the text from the card: lighter on a dark scheme, darker on a light one.
    toward(R::CardHeader, R::Card, 0.018).apart(&[R::Card]),
    // A hovered row in a card: a step from the card toward the text, apart
    // from the card and, on either side, from the card header, which a
    // selected row in a card takes.
    Spec {
        beside: &[R::CardHeader],
        ..toward(R::CardHover, R::Card, 0.035).apart(&[R::Card])
    },
    stack(R::Button, R::Popup, 0.035)
        .light(0.048)
        .apart(&[R::Popup, R::MenuBar]),
    toward(R::ButtonHover, R::Button, 0.04).apart(&[R::Button]),
    // A faint hint badge's outline, on the bar and in menus.
    edge(R::HintEdge, 0.115, &[R::MenuBar, R::Menu, R::MenuHover]),
    // A tab's edges: quiet against their own fill, the full gap from the
    // bar shade, each state's a step past the one before; the selected tab's
    // the strongest.
    Spec {
        quiet: &[R::Tab],
        ..edge(R::TabEdge, 0.09, &[R::Well]).light(0.15)
    },
    Spec {
        quiet: &[R::TabHover, R::TabEdge],
        ..edge(R::TabHoverEdge, 0.12, &[R::Well]).light(0.185)
    },
    Spec {
        quiet: &[R::TabHoverEdge, R::TabActive],
        ..edge(R::TabActiveEdge, 0.15, &[R::Well]).light(0.22)
    },
    // The workspace picker's edge, at rest, hovered and open.
    edge(R::PickerEdge, 0.25, &[R::Picker, R::PickerHover, R::Well]).light(0.22),
    // One border for a framed button at rest, hovered, pressed and open
    // (`active`), on the bar, a dialog or the tab bar.
    edge(
        R::ButtonEdge,
        0.18,
        &[
            R::Button,
            R::ButtonHover,
            R::Active,
            R::Popup,
            R::MenuBar,
            R::Well,
        ],
    ),
    edge(R::FieldEdge, 0.163, &[R::Field, R::Well, R::Popup]),
    // Around a card's body and its header strip, on the Overview sheet, and
    // over a selected header's fill.
    edge(
        R::CardEdge,
        0.125,
        &[R::Card, R::CardHeader, R::Selection, R::Well],
    ),
    edge(R::PreviewEdge, 0.163, &[R::Bg, R::Well]),
    // The × button's hover fill, clear of every tab fill it shows on; its
    // glyph is text.
    toward(R::CloseHover, R::Bg, 0.215)
        .light(0.215 * LIGHT_CLOSE)
        .apart(&[R::Tab, R::TabHover, R::TabActive]),
    // Scroll bars: a quiet track clear of the surfaces it is drawn on (the
    // bar shade, dialogs, the activity panel, menus and fields), a strong
    // thumb.
    Spec {
        text: false,
        ..toward(R::ScrollTrack, R::Bg, 0.072)
            .light(0.072 * LIGHT_EDGE)
            .apart(&[R::Well, R::Popup, R::MenuBar, R::Menu, R::Field])
    },
    Spec {
        text: false,
        ..toward(R::ScrollThumb, R::Bg, 0.24)
            .light(0.24 * LIGHT_EDGE)
            .apart(&[R::ScrollTrack])
    },
];

/// The roles' colours for one terminal background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Roles {
    colors: [Rgb; COUNT],
    /// White text contrasts more with the background than black does: the
    /// text side is lighter.
    pub dark: bool,
    /// Every role was shifted away from the text for it ([`lift_fills`]): a
    /// mid tone, where a step toward the text may have folded.
    #[cfg(test)]
    pub shifted: bool,
}

impl Index<Role> for Roles {
    type Output = Rgb;

    fn index(&self, role: Role) -> &Rgb {
        &self.colors[role as usize]
    }
}

/// The roles for a terminal background `bg`.
pub(crate) fn roles(bg: Rgb) -> Roles {
    let (white, black) = (Rgb(255, 255, 255), Rgb(0, 0, 0));
    // Dark or light by the black/white crossover, not luminance 0.5: on a
    // mid grey (#999999, luminance 0.32) black reads far better than white.
    let dark = contrast(bg, white) > contrast(bg, black);
    let base = to_oklab(bg);
    let paint = |role: Role, l: f32| match TABLE.get((role as usize).wrapping_sub(1)) {
        None => bg,
        Some(spec) => fitted(l, base, spec.chroma),
    };
    let mut ls = [base.l; COUNT];
    // Each role's way from its parent, as placed.
    let mut ways = [1.0; COUNT];
    for spec in &TABLE {
        let i = spec.role as usize;
        let start = cut(spec, place(spec, &ls, dark), &ls, dark, &paint);
        ways[i] = way(spec, start, ls[spec.parent as usize], dark);
        ls[i] = settle(spec, start, ways[i], &ls, dark, &paint);
    }
    let shifted = lift_fills(&mut ls, &paint, dark);
    if shifted {
        // The shift keeps the gaps between roles but not to the terminal, so
        // the roles settle again. A step toward the text keeps the way it was
        // placed (its gaps are on that side); a surface is pushed on the side
        // it is on, or, where the shift left it on its parent, the shift's way
        // (away from the text), which keeps what the shift won for the text.
        let away = if dark { -1.0 } else { 1.0 };
        for spec in &TABLE {
            let i = spec.role as usize;
            let own = match spec.how {
                Move::Toward => ways[i],
                Move::Surface | Move::Stack => {
                    let d = ls[i] - ls[spec.parent as usize];
                    if d.abs() > NUDGE { d.signum() } else { away }
                }
            };
            ls[i] = settle(spec, ls[i], own, &ls, dark, &paint);
        }
    }
    let mut colors = [bg; COUNT];
    for (i, c) in colors.iter_mut().enumerate().skip(1) {
        *c = paint(TABLE[i - 1].role, ls[i]);
    }
    Roles {
        colors,
        dark,
        #[cfg(test)]
        shifted,
    }
}

/// The step a nudge in [`settle`] takes.
const NUDGE: f32 = 0.002;

/// The most nudges [`settle`] takes.
const NUDGES: u8 = 80;

/// The lightness of the colour `spec` renders as: from `l`, nudged the way
/// `own` until that colour keeps its gaps to the roles in `ls` (for a step
/// toward the text, on the `own` side of each). Colours are whole bytes,
/// which are coarse in `OKLab` near black (#010101 is already L 0.067), so
/// the gaps are measured on the colour, not the target.
fn settle(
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
fn way(spec: &Spec, l: f32, parent: f32, dark: bool) -> f32 {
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
fn place(spec: &Spec, ls: &[f32; COUNT], dark: bool) -> f32 {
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
    fn the_table_is_in_role_order_with_parents_first() {
        for (i, spec) in TABLE.iter().enumerate() {
            assert_eq!(spec.role as usize, i + 1, "{:?}", spec.role);
            assert!((spec.parent as usize) < i + 1, "{:?}", spec.role);
            for (a, ..) in spec.all_gaps() {
                assert!((a as usize) < i + 1, "{:?} apart from {a:?}", spec.role);
            }
        }
    }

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
