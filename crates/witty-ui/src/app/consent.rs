//! The consent dialog: a request and its fixed text, whose exact parts are laid
//! out once (so an up to 16 KiB text is not copied or laid out every frame).
//!
//! A question about messages that the user called up on the Overview's Messages
//! page takes that page's place, since the page is a dialog itself, and gives
//! way to it again however it closes.

use std::sync::Arc;

use egui::{Context, Galley, Ui};

use super::dialog_frame::{self, TEXT_HEIGHT, WIDE};
use super::messages::page::MessagesPage;
use crate::consent::{self, ConsentPick, Part};
use crate::galley_cache::{AtlasState, LayoutCache, LayoutKey};

/// The consent dialog: a request and its fixed text.
pub(super) struct ConsentDialog {
    /// The request.
    pub(super) view: witty_protocol::ConsentView,
    heading: String,
    /// The Messages page it took the place of.
    pub(super) back: Option<Box<MessagesPage>>,
    body: Vec<Part>,
    /// The exact parts by their place in the body, laid out once; its own cache, drawn every frame it shows.
    galleys: LayoutCache<Arc<Galley>, usize>,
}

impl ConsentDialog {
    pub(super) fn new(view: witty_protocol::ConsentView) -> Self {
        Self {
            heading: consent::heading(&view),
            back: None,
            body: consent::body(&view),
            view,
            galleys: LayoutCache::default(),
        }
    }

    /// Draws the body: the exact parts monospace, selectable and scrolling.
    fn body_ui(&mut self, ui: &mut Ui) {
        let Self { body, galleys, .. } = self;
        galleys.begin_frame(|| AtlasState::of(ui.ctx()));
        for (i, part) in body.iter().enumerate() {
            match part {
                Part::Text(text) => {
                    ui.add(egui::Label::new(text.as_str()).wrap());
                }
                Part::Exact(text) => {
                    dialog_frame::inset(ui).show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(i)
                            .max_height(TEXT_HEIGHT)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                let galley = Self::galley(galleys, i, text, ui);
                                ui.add(egui::Label::new(galley).selectable(true));
                            });
                    });
                }
            }
            ui.add_space(6.0);
        }
        galleys.end_frame(|| AtlasState::of(ui.ctx()));
    }

    /// The galley of part `i`, `text`, for `ui`'s width, scale, font and color:
    /// the cached one unless one of those changed or egui rebuilt its atlas
    /// (read each frame, as the activity panel's cache does).
    fn galley(
        galleys: &mut LayoutCache<Arc<Galley>, usize>,
        i: usize,
        text: &str,
        ui: &Ui,
    ) -> Arc<Galley> {
        let key = LayoutKey {
            fetch: 0,
            font: egui::TextStyle::Monospace.resolve(ui.style()),
            wrap_width: ui.available_width(),
            ppp: ui.pixels_per_point(),
            color: ui.visuals().text_color(),
        };
        let (width, color) = (key.wrap_width, key.color);
        let galley = galleys.get_or_layout(i, key.clone(), || {
            ui.painter()
                .layout(text.to_owned(), key.font.clone(), color, width)
        });
        Arc::clone(galley)
    }
}

/// Shows the consent dialog: what it means and exactly what it changes, then Add, Not now and Never (Escape is Not now).
/// Until `armed` the buttons are drawn disabled and Escape answers nothing.
/// Not now is the safe button, focused when `focus_safe`.
pub(super) fn show_consent(
    ctx: &Context,
    c: &mut ConsentDialog,
    armed: bool,
    focus_safe: bool,
) -> ConsentPick {
    let body = |ui: &mut Ui| {
        ui.heading(c.heading.as_str());
        ui.add_space(6.0);
        c.body_ui(ui);
    };
    let button = dialog_frame::dialog(ctx, WIDE, body, |ui| {
        if !armed {
            ui.disable();
        }
        let mut button = None;
        for (label, p) in [
            ("Add", ConsentPick::Add),
            ("Not now", ConsentPick::NotNow),
            ("Never", ConsentPick::Never),
        ] {
            let safe = focus_safe && p == ConsentPick::NotNow;
            if dialog_frame::safe_button(ui, label, safe).clicked() {
                button = Some(p);
            }
        }
        button
    });
    let escape = armed && dialog_frame::escape_pressed(ctx);
    consent::pick(button, escape)
}
