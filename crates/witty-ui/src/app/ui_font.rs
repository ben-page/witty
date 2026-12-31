//! Live interface fonts. Look up a name only when it changes. Keep at most
//! one file read in flight and ignore an answer for a discarded preview.

use crossbeam_channel::{Receiver, TryRecvError};
use egui::{Context, FontData};
use witty_render::RenderResources;

use crate::chrome;

/// Zooms the interface to text of `size_px`, from the next pass. Not while a pointer button is down: a drag on the
/// setting's own field would move that field under the pointer.
pub(super) fn follow_size(ctx: &Context, size_px: f32) {
    if !ctx.input(|i| i.pointer.any_down()) {
        ctx.set_zoom_factor(chrome::ui_zoom(size_px));
    }
}

#[derive(Default)]
pub(super) struct UiFont {
    requested: Option<String>,
    pending: Option<Receiver<Option<[FontData; 2]>>>,
}

impl UiFont {
    /// Runs before text layout, including when the settings dialog previews or
    /// discards an edit. The renderer lock covers only the in-memory lookup.
    pub(super) fn update(
        &mut self,
        ctx: &Context,
        family: Option<&str>,
        rs: Option<&egui_wgpu::RenderState>,
    ) {
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(data) => data,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            };
            self.pending = None;
            if self.requested.as_deref() == family {
                ctx.set_fonts(result.map_or_else(chrome::fonts, chrome::with_ui_font));
            }
        }
        if self.requested.as_deref() == family {
            return;
        }
        self.requested = family.map(str::to_owned);
        let faces = family.and_then(|name| {
            rs?.renderer
                .write()
                .callback_resources
                .get_mut::<RenderResources>()?
                .shared
                .ui_font(name)
        });
        let Some(faces) = faces else {
            chrome::install_fonts(ctx);
            return;
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        let window = ctx.clone();
        match std::thread::Builder::new()
            .name("witty-ui-font".to_owned())
            .spawn(move || {
                if tx.send(faces.load()).is_ok() {
                    window.request_repaint();
                }
            }) {
            Ok(_) => self.pending = Some(rx),
            Err(error) => {
                tracing::warn!(%error, "could not start UI font loader, using Inter");
                chrome::install_fonts(ctx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ClientApp;
    use crate::app::test_support::FrameIn;
    use egui::{Event, FontFamily, pos2};

    #[test]
    fn the_size_zooms_the_interface_and_not_the_terminals_font() {
        let mut app = ClientApp::for_test();
        app.settle();
        assert_eq!(app.ctx.zoom_factor(), 1.0, "the default size");
        app.settings.get_mut().ui_font_size_px = 18.0;
        app.frame(FrameIn::idle());
        app.take_render_changes();
        app.frame(FrameIn::idle());
        let zoom = app.ctx.zoom_factor();
        assert!((zoom - 18.0 / 13.5).abs() < 1e-6, "{zoom}");
        assert_eq!((app.ppp, app.font_scale), (zoom, 1.0));
        assert!(app.take_render_changes().font, "the grid is laid out again");
        assert_eq!(app.settings.font_px(), 14.0);
    }

    #[test]
    fn the_size_waits_for_the_pointer_to_be_released() {
        let mut app = ClientApp::for_test();
        app.settle();
        let at = pos2(300.0, 200.0);
        app.frame(vec![
            Event::PointerMoved(at),
            crate::test_events::primary(at, true),
        ]);
        app.settings.get_mut().ui_font_size_px = 18.0;
        app.frame(FrameIn::idle());
        app.frame(FrameIn::idle());
        assert_eq!(app.ctx.zoom_factor(), 1.0, "held");
        app.frame(vec![crate::test_events::primary(at, false)]);
        app.frame(FrameIn::idle());
        assert!(app.ctx.zoom_factor() > 1.3, "released");
    }

    #[test]
    fn ui_font_replaces_both_weights_and_discards_stale_previews() {
        let mut window = crate::test_frame::HeadlessUi::new(egui::vec2(640.0, 480.0));
        let ctx = window.ctx.clone();
        let face = FontData::from_static(include_bytes!(
            "../../../witty-render/testdata/fonts/LiberationMono-Regular.ttf"
        ));
        let (tx, rx) = crossbeam_channel::bounded(1);
        let mut selection = UiFont {
            requested: Some("Example".into()),
            pending: Some(rx),
        };
        let mut check = |custom: bool| {
            window.frame(Vec::new(), |ui| {
                ui.fonts(|fonts| {
                    let defs = fonts.definitions();
                    for (family, key) in [
                        (FontFamily::Proportional, "ui-regular"),
                        (chrome::medium(12.0).family, "ui-medium"),
                    ] {
                        let stack = &defs.families[&family];
                        if custom {
                            assert_eq!(stack[0], key);
                        }
                        assert_eq!(
                            stack[usize::from(custom)..],
                            chrome::fonts().families[&family]
                        );
                    }
                });
            });
        };
        check(false);
        tx.send(Some([face.clone(), face.clone()])).unwrap();
        selection.update(&ctx, Some("Example"), None);
        check(true);
        selection.update(&ctx, Some("Unavailable"), None);
        check(false);
        let (tx, rx) = crossbeam_channel::bounded(1);
        selection.pending = Some(rx);
        tx.send(Some([face.clone(), face])).unwrap();
        selection.update(&ctx, None, None);
        check(false);
    }
}
