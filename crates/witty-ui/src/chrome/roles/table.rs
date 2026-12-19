//! The role table: each chrome colour role, its parent, and the step in
//! lightness it takes from it. The engine in the parent places the roles by
//! this table and the `settle` child keeps their gaps.

use super::{MIN_EDGE_GAP, MIN_SURFACE_GAP, QUIET_EDGE_GAP, SLACK};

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

/// The margin a pointer state's room keeps for `settle`'s nudges, so the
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
    GitPanel,
    HintEdge,
    TabEdge,
    TabHoverEdge,
    TabActiveEdge,
    PickerEdge,
    ButtonEdge,
    FieldEdge,
    CardEdge,
    PreviewEdge,
    Divider,
    CloseHover,
    ScrollTrack,
    ScrollThumb,
}

/// The number of roles, [`Role::Bg`] included.
pub(super) const COUNT: usize = Role::ScrollThumb as usize + 1;

/// How a role steps from its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Move {
    /// Elevation from the terminal: a positive step raises (lighter), a
    /// negative one recesses (darker), on every scheme. Taken whole while it
    /// stays within `FOLD_CEILING`, else folded.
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
pub(super) struct Spec {
    pub(super) role: Role,
    pub(super) parent: Role,
    pub(super) how: Move,
    /// The step's `OKLab` ΔL on a dark scheme.
    pub(super) step: f32,
    /// The step's `OKLab` ΔL on a light scheme: its sign may differ from
    /// `step`'s where the role's look differs by polarity.
    pub(super) light_step: f32,
    /// The share of the background's chroma the role keeps.
    pub(super) chroma: f32,
    /// Roles this one keeps at least `gap` from: pushed further its own way
    /// (toward the text, or the way its step went) past each. A surface settled
    /// again after the mid-tone shift takes the nearer side instead.
    pub(super) apart: &'static [Role],
    pub(super) gap: f32,
    /// Roles this one keeps only [`QUIET_EDGE_GAP`] from, the same way: a
    /// tab's edge from its own fill and from the edge a state before it.
    pub(super) quiet: &'static [Role],
    /// Roles this one keeps `gap` from on either side, pushed its own way
    /// only where it is short: a step toward the text that may sit on the
    /// far side of one of them.
    pub(super) beside: &'static [Role],
    /// The ΔL kept free for what steps from this role: under white for
    /// [`Role::Sunk`], beyond it toward the text for a pointer state.
    pub(super) room: f32,
    /// On a light scheme, the ΔL this role keeps free under white for the
    /// tab ramp's fills that step lighter past it, so each keeps its gap:
    /// where white is nearer, the role is placed that far under it, darker
    /// than its step, and the ramp folds down instead of the picker meeting
    /// the selected tab at white. A dark scheme's ramp heads for the text,
    /// whose room `cut` keeps.
    pub(super) under_white: f32,
    /// Text is drawn on this fill, so `lift_fills` counts it.
    pub(super) text: bool,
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
    pub(super) fn step_on(&self, dark: bool) -> f32 {
        if dark { self.step } else { self.light_step }
    }

    /// Each role this one keeps past its own way (see [`Spec::apart`]), with
    /// the gap it keeps from it.
    pub(super) fn gaps(&self) -> impl Iterator<Item = (Role, f32)> + Clone + '_ {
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
    pub(super) fn all_gaps(&self) -> impl Iterator<Item = (Role, f32, Side)> + '_ {
        let own = self.gaps().map(|(r, gap)| (r, gap, Side::Own));
        let either = self.beside.iter().map(|&r| (r, self.gap, Side::Either));
        own.chain(either)
    }
}

/// The side of another role a role keeps its gap on (see [`Spec`]'s lists).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// Past it the role's own way ([`Spec::apart`], [`Spec::quiet`]).
    Own,
    /// Either side ([`Spec::beside`]).
    Either,
}

use Role as R;

/// Every role but [`Role::Bg`], each after its parent and the roles it keeps
/// apart from. Steps are tuned to the approved mockups (ADR-0058; the
/// calibration test holds them within its tolerance); the property tests
/// hold them to the gaps.
pub(super) const TABLE: [Spec; COUNT - 1] = [
    // The menu bar and dialogs are raised; menus sit a shade away from the
    // text. Both rise clear of the bar shade on a dark scheme (a dialog holds
    // the settings pane, which is the bar shade); on a light one they fold
    // darker on near white, as they always have.
    surface(R::MenuBar, 0.068).light(0.057),
    surface(R::Popup, 0.068).light(0.046),
    // The bar shade: the tab bar, the settings pane, the Overview sheet.
    // Lighter than the terminal on a dark scheme, clearly darker on a light
    // one (before the mid-tone shift, which can take it to the other side).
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
    // Overview's selected header and rows: steps from the unpainted recess,
    // so they keep one look whatever the bar shade does.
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
    // A framed button sits on a dialog, the bar and the bar shade.
    stack(R::Button, R::Popup, 0.035)
        .light(0.048)
        .apart(&[R::Popup, R::MenuBar, R::Well]),
    toward(R::ButtonHover, R::Button, 0.04).apart(&[R::Button]),
    // The Git lists and diff use the field fill. Keep the panels framing them
    // close to it, on the way to the tab bar in either polarity.
    stack(R::GitPanel, R::Field, 0.021)
        .light(-0.032)
        .apart(&[R::Well, R::Hover, R::Active]),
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
    // A line between two areas: split panes, the activity panel's edge on the
    // terminal's side, a separator in a menu or a dialog.
    edge(
        R::Divider,
        0.13,
        &[R::Bg, R::MenuBar, R::Menu, R::Popup, R::GitPanel],
    ),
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
}
