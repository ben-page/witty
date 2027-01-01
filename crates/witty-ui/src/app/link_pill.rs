//! The pill under an armed link: what it says, how it is laid out and cached, where it goes and
//! its drawing. The plan it names for a text file is `links`' ([`ClientApp::text_plan`]), so the
//! pill and Ctrl+click agree.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Frame, Id, Pos2, Rect, TextStyle, Ui, pos2, vec2};
use witty_platform::OpenPlan;
use witty_preview::FileKind;

use super::ClientApp;
use crate::chrome::{ChromeColors, medium};
use crate::links::{Hover, Opener, PillText, pill_text};

/// Space between the pill and the link's cell, in points.
const PILL_GAP: f32 = 4.0;

/// The pill as last laid out: rebuilt only when the hover, the editor setting or the chrome changes,
/// so an armed frame copies nothing.
pub(super) struct PillCache {
    generation: u64,
    links: witty_config::LinksSettings,
    colors: ChromeColors,
    job: Arc<LayoutJob>,
}

/// `text` laid out as the pill shows it: the notice's text, its bold part in the medium UI weight and the
/// strong colour.
fn pill_job(text: &PillText, style: &egui::Style, colors: &ChromeColors) -> LayoutJob {
    let body = TextStyle::Body.resolve(style);
    let plain = TextFormat::simple(body.clone(), colors.text);
    let strong = TextFormat::simple(medium(body.size), colors.strong);
    let mut job = LayoutJob::default();
    let mut at = 0;
    if let Some(bold) = text.bold.clone() {
        job.append(&text.text[..bold.start], 0.0, plain.clone());
        job.append(&text.text[bold.clone()], 0.0, strong);
        at = bold.end;
    }
    job.append(&text.text[at..], 0.0, plain);
    job
}

/// Where the pill goes for a link whose first visible cell is `cell`, in a pane `pane`, when it is
/// `height` tall: under the cell, or above it when it would leave the pane there. Returns the point
/// and the pill's corner that sits on it.
fn pill_place(cell: Rect, height: f32, pane: Rect) -> (Pos2, Align2) {
    let below = cell.bottom() + PILL_GAP;
    if below + height <= pane.bottom() {
        (pos2(cell.left(), below), Align2::LEFT_TOP)
    } else {
        (
            pos2(cell.left(), cell.top() - PILL_GAP),
            Align2::LEFT_BOTTOM,
        )
    }
}

impl ClientApp {
    /// What the pill says for `hover`: for a text file the editor [`Self::text_plan`] picks, for
    /// media the desktop's app, and for a file the desktop won't take
    /// ([`Self::refused_for_desktop`]) why not.
    pub(super) fn hover_pill_text(&self, hover: &Hover) -> PillText {
        if self.previews_file(hover) {
            return pill_text(
                &hover.link.target,
                hover.facts.as_ref(),
                Opener::Preview,
                self.profiles.home.as_deref(),
            );
        }
        let kind = hover.facts.as_ref().map(|f| f.kind);
        let app_name = hover.app.as_ref().map(|a| a.name.as_str());
        let editor = match self.text_plan(hover) {
            Some(OpenPlan::InTab { name, .. } | OpenPlan::Detached { name, .. }) => Some(name),
            Some(OpenPlan::Desktop) | None => None,
        };
        let opener = match (
            self.refused_for_desktop(hover),
            kind,
            editor.as_deref(),
            app_name,
        ) {
            // The same predicate as Ctrl+click's, which then sends nothing.
            (Some(text), ..) => Opener::NotForDesktop { text },
            (None, Some(FileKind::Text), Some(name), _) => Opener::Editor(name),
            (
                None,
                Some(
                    FileKind::Text
                    | FileKind::Pdf
                    | FileKind::Image
                    | FileKind::Audio
                    | FileKind::Video,
                ),
                _,
                Some(name),
            ) => Opener::App(name),
            _ => Opener::Desktop,
        };
        pill_text(
            &hover.link.target,
            hover.facts.as_ref(),
            opener,
            self.profiles.home.as_deref(),
        )
    }

    /// The pill's layout for the armed hover, built again only when something it shows changed.
    fn pill_job(&mut self, style: &egui::Style) -> Option<Arc<LayoutJob>> {
        let hover = self.links.hover().filter(|h| h.armed)?;
        let generation = self.links.generation();
        let fresh = self.link_pill.as_ref().is_some_and(|p| {
            p.generation == generation
                && p.links == self.settings.get().links
                && p.colors == self.chrome
        });
        if !fresh {
            let text = self.hover_pill_text(hover);
            self.link_pill = Some(PillCache {
                generation,
                links: self.settings.get().links.clone(),
                colors: self.chrome,
                job: Arc::new(pill_job(&text, style, &self.chrome)),
            });
        }
        self.link_pill.as_ref().map(|p| Arc::clone(&p.job))
    }

    /// Draws an interactive media card, or the ordinary link pill below its
    /// first visible cell (above near the bottom). Returns its rect when drawn.
    pub(super) fn draw_link_pill(&mut self, ui: &Ui) -> Option<Rect> {
        // Nor beside a menu, as no tooltip shows there (`crate::hover`).
        if self.dialog.is_open() || self.overview.is_some() || crate::menus::any_open(&self.ctx) {
            return None;
        }
        if let Some(rect) = self.draw_media_card(ui) {
            return Some(rect);
        }
        let job = self.pill_job(ui.style())?;
        let hover = self.links.hover()?;
        let pane = self.mirror.pane(hover.term)?;
        let (drawn, outer) = (self.drawn(pane), pane.outer);
        let (row, col) = hover.cells.first()?.start;
        let (w, h) = (self.cell_px.0 / self.ppp, self.cell_px.1 / self.ppp);
        let cell = Rect::from_min_size(
            drawn.min + vec2(f32::from(col) * w, f32::from(row) * h),
            vec2(w, h),
        );
        let id = Id::unique("witty-link-pill");
        // Its height last frame; on the first, a line of text in the popup frame.
        let height = self.ctx.memory(|m| m.area_rect(id)).map_or_else(
            || ui.text_style_height(&TextStyle::Body) + ui.style().spacing.menu_margin.sum().y,
            |r| r.height(),
        );
        let (at, pivot) = pill_place(cell, height, outer);
        let shown = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .pivot(pivot)
            .fixed_pos(at)
            .constrain_to(outer)
            .interactable(false)
            .show(ui.ctx(), |ui| {
                ui.set_max_width(outer.width() * 0.8);
                Frame::popup(ui.style()).show(ui, |ui| ui.label(job));
            });
        Some(shown.response.rect)
    }
}
