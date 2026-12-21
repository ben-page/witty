//! The hit tests over the panes: whether something covers them, the layer a press lands on, the pane, grid,
//! separator and cell under the pointer, and a cell's position. Read-only: nothing here changes the window.
//!
//! A pane draws its terminal at [`ClientApp::drawn`]: its grid rect, or, while something else sized the
//! terminal, its size on the grid rect's bottom-left corner. Every mapping between a point and a cell (the paint,
//! the pointer, links, the input method's caret) goes through it. The size a pane asks for and its scrollbar
//! lane (which maps no cell) read its grid rect.

use egui::{Event, LayerId, Pos2, Rect};
use witty_protocol::{Pos, TerminalId};

use crate::app::ClientApp;
use crate::cell::Cell;
use crate::key_mode::{InputOwner, Over};
use crate::mirror::PaneRect;
use crate::panes::Separator;
use crate::pointer::cell_at;
use crate::term_view::drawn_rect;

/// Whether the panes take no pointer input under `owner`: a dialog, or the
/// Overview (with menu mode over it or not), which covers them; its preview
/// takes no mouse input either. A press leaves menu mode in the key pass, but
/// motion and the wheel keep it on, so they reach here with menu mode over
/// the Overview (egui finds the panes' layer under the overlay, so only this
/// keeps them off the panes). Menu mode over the panes leaves them
/// uncovered (a press there leaves the mode and reaches the pane).
#[must_use]
pub(in crate::app) fn covers_panes(owner: InputOwner) -> bool {
    match owner {
        InputOwner::Dialog | InputOwner::Menu(Over::Overview) | InputOwner::Overview => true,
        InputOwner::Menu(Over::Panes)
        | InputOwner::Mode
        | InputOwner::Ime(_)
        | InputOwner::Terminal(_)
        | InputOwner::Nobody => false,
    }
}

impl ClientApp {
    /// Whether `pos` is on `layer`, the panes', with nothing above it there.
    /// It is also the menu bar's and the tab bar's layer
    /// ([`Self::pressed_panes`]).
    pub(in crate::app) fn on_panes(&self, pos: Pos2, layer: LayerId) -> bool {
        self.layer_at(pos) == Some(layer)
    }

    /// Whether this frame's events press a button on the panes: in their
    /// `area`, with nothing drawn over their `layer` there. The area counts
    /// because the menu bar, the banner and the tab bar are drawn beside the
    /// panes in the same layer.
    pub(in crate::app) fn pressed_panes(&self, layer: LayerId, area: Rect) -> bool {
        self.events.iter().any(|e| {
            matches!(e, Event::PointerButton { pos, pressed: true, .. }
                if area.contains(*pos) && self.on_panes(*pos, layer))
        })
    }

    /// The layer a press at `pos` lands on: the window's one hit test by
    /// layer. With a dialog open, egui's answer ([`egui::Context::layer_id_at`]):
    /// its modal layer under everything above it. With none open, the
    /// topmost layer there that takes presses: egui's modal layer is the last
    /// pass's, so in the first pass after a dialog closes egui would still
    /// answer the dialog's layer everywhere (#503; the closer lets presses
    /// through the dialog's own layer, `let_presses_through`).
    pub(in crate::app) fn layer_at(&self, pos: Pos2) -> Option<LayerId> {
        if self.dialog.is_open() {
            self.ctx.layer_id_at(pos)
        } else {
            self.ctx
                .memory(|m| m.areas().layer_id_at(pos, &m.to_global))
        }
    }

    /// The topmost pane whose whole rect contains `pos` (the scratch
    /// terminal, if shown there): its terminal, grid rect and outer rect.
    pub(in crate::app) fn top_pane(&self, pos: Pos2) -> Option<&PaneRect> {
        self.mirror.top_pane(pos)
    }

    /// The topmost pane under `pos`: its terminal and the part of its grid
    /// it shows ([`Self::shown`]).
    pub(in crate::app) fn pane_at(&self, pos: Pos2) -> Option<(TerminalId, egui::Rect)> {
        self.top_pane(pos).map(|p| (p.term, self.shown(p)))
    }

    /// Where `term`'s grid is drawn ([`Self::drawn`]), if it has a pane (the
    /// scratch terminal included).
    pub(in crate::app) fn drawn_of(&self, term: TerminalId) -> Option<egui::Rect> {
        self.mirror.pane(term).map(|p| self.drawn(p))
    }

    /// The part of `term`'s drawn grid its pane shows ([`Self::shown`]), if
    /// it has a pane.
    pub(in crate::app) fn shown_of(&self, term: TerminalId) -> Option<egui::Rect> {
        self.mirror.pane(term).map(|p| self.shown(p))
    }

    /// The part of pane `p`'s drawn grid ([`Self::drawn`]) inside its grid
    /// rect: all of it, unless the terminal is larger than the pane.
    pub(in crate::app) fn shown(&self, p: &PaneRect) -> egui::Rect {
        self.drawn(p).intersect(p.grid)
    }

    /// Whether `pos` is on `term`'s pane grid but off the grid it shows: the
    /// pane's background beside a terminal sized elsewhere and smaller than
    /// the pane. Never on a pane drawn on its grid rect.
    pub(in crate::app) fn beside_terminal(&self, term: TerminalId, pos: Pos2) -> bool {
        self.mirror
            .pane(term)
            .is_some_and(|p| p.grid.contains(pos) && !self.shown(p).contains(pos))
    }

    /// Where pane `p` draws its terminal's grid: while something else sized
    /// the terminal ([`crate::mirror::Mirror::sized_elsewhere`]: a preview
    /// typed into it, until the pane's own size is seen again), the
    /// terminal's own size on the grid rect's bottom-left corner
    /// ([`drawn_rect`]), cut by the pane's clip; else its grid rect, as
    /// while the pane's own resize is in flight.
    pub(in crate::app) fn drawn(&self, p: &PaneRect) -> egui::Rect {
        let Some(v) = self
            .mirror
            .term(p.term)
            .filter(|_| self.mirror.sized_elsewhere(p.term))
        else {
            return p.grid;
        };
        let cell_pt = (self.cell_px.0 / self.ppp, self.cell_px.1 / self.ppp);
        let term_dims = (v.grid.cols(), v.grid.rows());
        drawn_rect(p.grid, self.cells_in(p.grid), term_dims, cell_pt)
    }

    /// The separator under `pos`; none under the scratch terminal.
    pub(in crate::app) fn separator_at(&self, pos: Pos2) -> Option<Separator> {
        self.mirror.separator_at(pos)
    }

    /// The cell of `term` under `pos` (clamped to its grid). The rows above
    /// its pane and the columns past it, of a terminal larger than the pane,
    /// are never under the pointer: `pos` is taken at the pane's edge there.
    pub(in crate::app) fn cell(&self, term: TerminalId, pos: Pos2) -> Option<Cell> {
        let p = self.mirror.pane(term)?;
        let v = self.mirror.term(term)?;
        let drawn = self.drawn(p);
        let pos = Pos2::new(pos.x.min(p.grid.right()), pos.y.max(p.grid.top()));
        let rel = (
            (pos.x - drawn.left()) * self.ppp,
            (pos.y - drawn.top()) * self.ppp,
        );
        Some(cell_at(rel, self.cell_px, v.grid.cols(), v.grid.rows()))
    }

    /// The position of cell `cell` of `term`.
    pub(in crate::app) fn pos_of(&self, term: TerminalId, cell: Cell) -> Option<Pos> {
        self.mirror.term(term)?.pos_at(cell)
    }
}
