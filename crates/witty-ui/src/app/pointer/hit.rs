//! The hit tests over the panes: whether something covers them, the layer a press lands on, the pane, grid,
//! separator and cell under the pointer, and a cell's position. Read-only: nothing here changes the window.

use egui::{Event, LayerId, Pos2, Rect};
use witty_protocol::{Pos, TerminalId};

use crate::app::ClientApp;
use crate::cell::Cell;
use crate::key_mode::{InputOwner, Over};
use crate::mirror::PaneRect;
use crate::panes::Separator;
use crate::pointer::cell_at;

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

    /// The topmost pane under `pos`: its terminal and grid rect.
    pub(in crate::app) fn pane_at(&self, pos: Pos2) -> Option<(TerminalId, egui::Rect)> {
        self.top_pane(pos).map(|p| (p.term, p.grid))
    }

    /// `term`'s grid rect, if it has a pane (the scratch terminal included).
    pub(in crate::app) fn inner_of(&self, term: TerminalId) -> Option<egui::Rect> {
        self.mirror.pane(term).map(|p| p.grid)
    }

    /// The separator under `pos`; none under the scratch terminal.
    pub(in crate::app) fn separator_at(&self, pos: Pos2) -> Option<Separator> {
        self.mirror.separator_at(pos)
    }

    /// The cell of `term` under `pos` (clamped to its grid).
    pub(in crate::app) fn cell(&self, term: TerminalId, pos: Pos2) -> Option<Cell> {
        let inner = self.inner_of(term)?;
        let v = self.mirror.term(term)?;
        let rel = (
            (pos.x - inner.left()) * self.ppp,
            (pos.y - inner.top()) * self.ppp,
        );
        Some(cell_at(rel, self.cell_px, v.grid.cols(), v.grid.rows()))
    }

    /// The position of cell `cell` of `term`.
    pub(in crate::app) fn pos_of(&self, term: TerminalId, cell: Cell) -> Option<Pos> {
        self.mirror.term(term)?.pos_at(cell)
    }
}
