//! The pane geometry [`Mirror`] lays out from its workspace view: the
//! active tab's panes, their activity panels and separators, and the shown
//! scratch terminal over the top. "The scratch terminal is last" holds only
//! in [`Mirror::panes`], which yields the panes in paint order.

use egui::{Pos2, Rect, pos2, vec2};
use witty_config::ActivityPanelSettings;
use witty_protocol::TerminalId;

use super::{Mirror, active_tab};
use crate::panes::{Separator, grid_rect, min_grid_width, pane_grid_rect, panel_split, separators};
use crate::scratch::scratch_rect;

/// One pane as laid out: its terminal, its grid rect (snapped to physical
/// pixels) and its whole rect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PaneRect {
    /// The terminal it shows.
    pub term: TerminalId,
    /// Where the grid is drawn.
    pub grid: Rect,
    /// The whole pane: padding, optional scrollbar lane and grid.
    pub outer: Rect,
}

/// What the layout takes from the window besides the mirror.
pub(crate) struct LayoutInput<'a> {
    /// The activity panels' side and width.
    pub panel: &'a ActivityPanelSettings,
    /// Physical pixels per point.
    pub ppp: f32,
    /// The cell size in physical pixels.
    pub cell_px: (f32, f32),
    /// The scratch terminal's height, as a fraction of the pane area.
    pub scratch_height: f32,
}

/// Pane geometry of the active tab and the shown scratch terminal,
/// including which grids reserve a scrollbar lane. A screen switch
/// invalidates this cache even when the window stays the same size.
pub(super) struct Geometry {
    /// The area the layout fills.
    area: Rect,
    /// The active tab's panes.
    panes: Vec<PaneRect>,
    /// Stack selectors and floating-pane title bars.
    headers: Vec<(TerminalId, Rect)>,
    /// All split rectangles before zoom or activity panels, in reading order.
    split: Vec<(witty_core::TerminalId, witty_core::Rect)>,
    /// The shown scratch terminal's pane, over the top of the area.
    scratch: Option<PaneRect>,
    /// Split separators.
    seps: Vec<Separator>,
    /// `(terminal, panel rect)`: the open activity panels of the active
    /// tab, each carved from its pane's rect (so `panes` holds what is left
    /// for the terminal).
    panels: Vec<(TerminalId, Rect)>,
    valid: bool,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            area: Rect::NOTHING,
            panes: Vec::new(),
            headers: Vec::new(),
            split: Vec::new(),
            scratch: None,
            seps: Vec::new(),
            panels: Vec::new(),
            valid: false,
        }
    }
}

impl Mirror {
    /// Lays the panes out again before they are next used (the one way to
    /// say the geometry is stale).
    pub(crate) fn invalidate_layout(&mut self) {
        self.geom.valid = false;
    }

    /// Whether the geometry must be laid out for `area`.
    pub(crate) fn needs_layout(&self, area: Rect) -> bool {
        !self.geom.valid || self.geom.area != area
    }

    /// The area the panes were last laid out in.
    pub(crate) fn area(&self) -> Rect {
        self.geom.area
    }

    /// Where an overlay that keeps to the panes (clear of the bars around
    /// them) anchors: the area the panes were last laid out in, kept while
    /// the layout is stale (so the overlay does not jump for a frame), and
    /// `window` (the whole window) only before any layout has happened.
    pub(crate) fn overlay_area(&self, window: Rect) -> Rect {
        if self.geom.area == Rect::NOTHING {
            window
        } else {
            self.geom.area
        }
    }

    /// Lays out the active tab's panes, activity panels and separators in
    /// `area`, then the shown scratch terminal over its top. An open panel
    /// is carved from its pane first, so the grid rect (and the `Resize` the
    /// window sends) is what is left for the terminal.
    pub(crate) fn lay_out(&mut self, area: Rect, input: &LayoutInput<'_>) {
        self.forget_closed_pages(input.panel);
        self.lay_out_tab(area, input);
        self.lay_out_scratch(input);
    }

    /// Layout and panel drags must leave the same number of columns.
    pub(crate) fn min_terminal_width(&self, term: TerminalId, cell_w: f32, ppp: f32) -> f32 {
        min_grid_width(
            cell_w,
            ppp,
            self.agent_panel(term)
                .and_then(|p| p.native_preview_columns),
        )
    }

    fn pane_rect(&self, term: TerminalId, outer: Rect, ppp: f32) -> PaneRect {
        // Keep the primary grid stable as scrollback grows and the bar fades.
        let grid = if self.term(term).is_some_and(|v| v.modes.alt_screen) {
            grid_rect(outer, ppp)
        } else {
            pane_grid_rect(outer, ppp)
        };
        PaneRect { term, grid, outer }
    }

    fn lay_out_tab(&mut self, area: Rect, input: &LayoutInput<'_>) {
        let g = &mut self.geom;
        g.area = area;
        g.panes.clear();
        g.headers.clear();
        g.split.clear();
        g.panels.clear();
        g.seps.clear();
        g.valid = true;
        let Some(layout) = &self.active_layout else {
            return;
        };
        let core = witty_core::Rect {
            x: area.left(),
            y: area.top(),
            w: area.width(),
            h: area.height(),
        };
        let ap = input.panel;
        let Some(tab) = self.ws.as_ref().and_then(active_tab) else {
            return;
        };
        let layers = &tab.layers;
        let tiles = if layers.is_empty() {
            None
        } else {
            let content = layers
                .iter()
                .map(|&(t, l)| (t.into(), l.into()))
                .collect::<Vec<_>>();
            witty_core::visible_tiles(layout, &content)
        };
        let mut split = tiles.as_ref().unwrap_or(layout).rects(core);
        if !layers.is_empty() {
            append_floats(&mut split, tab, core);
        }
        for &(t, r) in &split {
            let term: TerminalId = t.into();
            let mut pane = match self.zoomed {
                Some(zoom) if zoom != term => continue,
                Some(_) => area,
                None => Rect::from_min_size(pos2(r.x, r.y), vec2(r.w, r.h)),
            };
            if tab.layer(term).is_some() && self.zoomed.is_none() {
                let mut header = pane;
                header.set_height(25.0_f32.min(pane.height() * 0.4));
                pane.set_top(header.bottom());
                self.geom.headers.push((term, header));
            }
            let (outer, panel) = if self.activity_panel_open(term, ap) {
                let min_grid = self.min_terminal_width(term, input.cell_px.0, input.ppp);
                panel_split(pane, ap.side, ap.width_px, min_grid)
            } else {
                (pane, None)
            };
            let rect = self.pane_rect(term, outer, input.ppp);
            self.geom.panes.push(rect);
            if let Some(p) = panel {
                self.geom.panels.push((term, p));
            }
        }
        self.geom.split = split;
        if self.zoomed.is_none() {
            if let Some(projected) = tiles {
                self.geom.seps = separators(&witty_protocol::LayoutView::from(&projected), core);
            } else if let Some(view) = tab.layout() {
                self.geom.seps = separators(view, core);
            }
        }
    }

    pub(crate) fn headers(&self) -> &[(TerminalId, Rect)] {
        &self.geom.headers
    }

    pub(crate) fn split_rects(&self) -> &[(witty_core::TerminalId, witty_core::Rect)] {
        &self.geom.split
    }

    fn lay_out_scratch(&mut self, input: &LayoutInput<'_>) {
        self.geom.scratch = None;
        let Some(term) = self.shown_scratch().map(|s| s.term) else {
            return;
        };
        let cell_h_pt = input.cell_px.1 / input.ppp;
        let outer = scratch_rect(self.geom.area, input.scratch_height, cell_h_pt);
        self.geom.scratch = Some(self.pane_rect(term, outer, input.ppp));
    }

    /// Every pane in paint order: the active tab's, then the shown scratch
    /// terminal's (so it is resized, prepared and painted like a pane, and
    /// is the topmost).
    pub(crate) fn panes(&self) -> impl Iterator<Item = &PaneRect> {
        self.geom.panes.iter().chain(self.geom.scratch.as_ref())
    }

    /// How many panes [`Self::panes`] yields.
    pub(crate) fn pane_count(&self) -> usize {
        self.geom.panes.len() + usize::from(self.geom.scratch.is_some())
    }

    /// The `i`th pane of [`Self::panes`].
    pub(crate) fn nth_pane(&self, i: usize) -> Option<&PaneRect> {
        self.panes().nth(i)
    }

    /// The active tab's panes, without the scratch terminal.
    pub(crate) fn tab_panes(&self) -> &[PaneRect] {
        &self.geom.panes
    }

    /// The shown scratch terminal's pane.
    pub(crate) fn scratch_pane(&self) -> Option<&PaneRect> {
        self.geom.scratch.as_ref()
    }

    /// The shown scratch terminal's whole rect.
    pub(crate) fn scratch_rect(&self) -> Option<Rect> {
        self.geom.scratch.map(|p| p.outer)
    }

    /// `term`'s pane, if it has one (the scratch terminal included).
    pub(crate) fn pane(&self, term: TerminalId) -> Option<&PaneRect> {
        self.panes().find(|p| p.term == term)
    }

    /// The topmost pane whose whole rect contains `pos` (the scratch
    /// terminal, if shown there).
    pub(crate) fn top_pane(&self, pos: Pos2) -> Option<&PaneRect> {
        if self.geom.headers.iter().any(|(_, r)| r.contains(pos))
            && !self.scratch_rect().is_some_and(|r| r.contains(pos))
        {
            return None;
        }
        self.geom
            .scratch
            .iter()
            .chain(self.geom.panes.iter().rev())
            .find(|p| p.outer.contains(pos))
    }

    /// The split separators.
    pub(crate) fn separators(&self) -> &[Separator] {
        &self.geom.seps
    }

    /// The separator under `pos`; none under the scratch terminal.
    pub(crate) fn separator_at(&self, pos: Pos2) -> Option<Separator> {
        if self.scratch_rect().is_some_and(|r| r.contains(pos))
            || self.headers().iter().any(|(_, r)| r.contains(pos))
            || self.top_pane(pos).is_some_and(|pane| {
                matches!(
                    self.active_tab().and_then(|tab| tab.layer(pane.term)),
                    Some(witty_protocol::PaneLayer::Float { .. })
                )
            })
        {
            return None;
        }
        self.geom.seps.iter().copied().find(|s| {
            let g = s.grab;
            pos.x >= g.x && pos.x <= g.x + g.w && pos.y >= g.y && pos.y <= g.y + g.h
        })
    }

    /// `(terminal, panel rect)`: the active tab's open activity panels.
    pub(crate) fn panels(&self) -> &[(TerminalId, Rect)] {
        &self.geom.panels
    }
}

/// A tab owns its floats. Stagger their title bars and constrain each one
/// to the tab even in a tiny window. Pinned panes always paint last.
fn append_floats(
    split: &mut Vec<(witty_core::TerminalId, witty_core::Rect)>,
    tab: &witty_protocol::TabView,
    area: witty_core::Rect,
) {
    let mut floats = tab
        .layers
        .iter()
        .filter_map(|&(id, l)| match l {
            witty_protocol::PaneLayer::Float { pinned, order } => Some((pinned, order, id)),
            witty_protocol::PaneLayer::Stack { .. } => None,
        })
        .collect::<Vec<_>>();
    floats.sort_by_key(|&(pinned, order, _)| (pinned, order));
    let w = area.w * 0.6;
    let h = area.h * 0.6;
    for (i, (_, _, id)) in floats.into_iter().enumerate() {
        let offset = f32::from(u16::try_from(i % 5).unwrap_or(0));
        split.push((
            id.into(),
            witty_core::Rect {
                x: area.x + area.w * (0.12 + 0.055 * offset),
                y: area.y + area.h * (0.10 + 0.07 * offset),
                w,
                h,
            },
        ));
    }
}
