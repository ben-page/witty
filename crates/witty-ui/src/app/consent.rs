//! The consent dialog: a request, its fixed text, and its addition laid out
//! once (so the up to 16 KiB text is not copied or laid out every frame).

use std::sync::Arc;

use egui::{Context, Galley, Ui};

use super::dialog_frame::{self, TEXT_HEIGHT, WIDE};
use crate::consent::{self, ConsentPick};
use crate::galley_cache::{AtlasState, LayoutCache, LayoutKey};

/// The consent dialog: a request, its fixed text, and its addition laid out
/// once (so the up to 16 KiB text is not copied or laid out every frame).
pub(super) struct ConsentDialog {
    /// The request.
    pub(super) view: witty_protocol::ConsentView,
    heading: String,
    intro: String,
    /// The addition, laid out once; its own cache, drawn every frame it shows.
    galleys: LayoutCache<Arc<Galley>, ()>,
}

impl ConsentDialog {
    pub(super) fn new(view: witty_protocol::ConsentView) -> Self {
        Self {
            heading: consent::heading(&view),
            intro: consent::intro(&view),
            view,
            galleys: LayoutCache::default(),
        }
    }

    /// The addition's galley for `ui`'s width, scale, font and color: the
    /// cached one unless one of those changed or egui rebuilt its atlas
    /// (read each frame, as the activity panel's cache does).
    fn galley(&mut self, ui: &Ui) -> Arc<Galley> {
        let key = LayoutKey {
            fetch: 0,
            font: egui::TextStyle::Monospace.resolve(ui.style()),
            wrap_width: ui.available_width(),
            ppp: ui.pixels_per_point(),
            color: ui.visuals().text_color(),
        };
        let (width, color) = (key.wrap_width, key.color);
        let addition = self.view.addition.as_str();
        self.galleys.begin_frame(|| AtlasState::of(ui.ctx()));
        let galley = self.galleys.get_or_layout((), key.clone(), || {
            ui.painter()
                .layout(addition.to_owned(), key.font.clone(), color, width)
        });
        let galley = Arc::clone(galley);
        self.galleys.end_frame(|| AtlasState::of(ui.ctx()));
        galley
    }
}

/// Shows the consent dialog: the exact path and addition (monospace,
/// selectable, scrolling), then Add, Not now and Never (Escape is Not now).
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
        ui.add(egui::Label::new(c.intro.as_str()).wrap());
        ui.add_space(6.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(TEXT_HEIGHT)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let galley = c.galley(ui);
                    ui.add(egui::Label::new(galley).selectable(true));
                });
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(consent::outro()).wrap());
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
