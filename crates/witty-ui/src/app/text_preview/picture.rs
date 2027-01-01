//! A single image per side pane. Convert the pixels on the preview worker.
//! A new fit follows the panel size. Manual zoom is in physical pixels.
use crate::hover::Hover as _;
use crate::kept_text;
use egui::{Color32, Context, Frame, Rect, ScrollArea, TextStyle, TextureHandle, Ui, Vec2, vec2};

pub(super) struct Picture {
    texture: TextureHandle,
    original: Vec2,
    dimensions: String,
    zoom: Option<f32>,
}

impl Picture {
    pub(super) fn new(ctx: &Context, image: &witty_preview::ImagePreview) -> Self {
        let color = egui::ColorImage::from_rgba_unmultiplied(image.pixels.size, &image.pixels.rgba);
        Self::load(ctx, color, image.dimensions)
    }

    /// An image from the terminal, at the size the program sent.
    pub(super) fn inline(ctx: &Context, color: egui::ColorImage) -> Self {
        let edge = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let dimensions = (edge(color.width()), edge(color.height()));
        Self::load(ctx, color, dimensions)
    }

    fn load(ctx: &Context, color: egui::ColorImage, (width, height): (u32, u32)) -> Self {
        // Only layout uses floats. The dimension label keeps the exact pixel counts.
        #[allow(clippy::cast_precision_loss)]
        let original = vec2(width as f32, height as f32);
        Self {
            texture: ctx.load_texture("image preview", color, egui::TextureOptions::LINEAR),
            original,
            dimensions: format!("{width} × {height}"),
            zoom: None,
        }
    }

    fn fit(&self, area: Vec2, ppp: f32) -> f32 {
        let ratios = area * ppp / self.original;
        ratios.x.min(ratios.y).min(1.)
    }

    fn controls(&mut self, ui: &mut Ui) -> (Option<f32>, Rect) {
        let mut step = None;
        let position = ui
            .horizontal_wrapped(|ui| {
                let font = TextStyle::Button.resolve(ui.style());
                let ctx = ui.ctx().clone();
                let label = |s: &str| kept_text::text(&ctx, s, &font);
                if ui
                    .add(egui::Button::new(label("Fit")).selected(self.zoom.is_none()))
                    .clicked()
                {
                    self.zoom = None;
                }
                if ui.button(label("−")).hover_text("Zoom out").clicked() {
                    step = Some(0.8);
                }
                // Reserve a stable button width. The fit percentage depends on the
                // height left after the controls wrap, so draw it after layout.
                let size = label("800%").size() + 2. * ui.spacing().button_padding;
                let (_, rect) = ui.allocate_space(size.max(ui.spacing().interact_size));
                if ui.button(label("+")).hover_text("Zoom in").clicked() {
                    step = Some(1.25);
                }
                ui.label(label(&self.dimensions));
                rect
            })
            .inner;
        (step, position)
    }

    pub(super) fn show(&mut self, ui: &mut Ui) {
        Frame::new()
            .inner_margin(egui::Margin {
                top: 0,
                ..egui::Margin::same(12)
            })
            .show(ui, |ui| {
                let (step, position) = self.controls(ui);
                ui.add_space(4.);
                let area = ui.available_size().max(Vec2::splat(1.));
                let ppp = ui.pixels_per_point();
                let fit = self.fit(area, ppp);
                if let Some(step) = step {
                    self.zoom = Some((self.zoom.unwrap_or(fit) * step).clamp(fit.min(0.05), 8.));
                }
                let percent = (self.zoom.unwrap_or(fit) * 100.).round();
                let label = kept_text::keyed(
                    ui.ctx(),
                    ("image zoom", percent.to_bits()),
                    &TextStyle::Button.resolve(ui.style()),
                    || {
                        if percent < 1. {
                            "<1%".into()
                        } else {
                            format!("{percent}%")
                        }
                    },
                );
                if ui
                    .place(position, egui::Button::new(label))
                    .hover_text("Actual size")
                    .clicked()
                {
                    self.zoom = Some(1.);
                    ui.ctx().request_repaint();
                }
                let size = self.original * (self.zoom.unwrap_or(fit) / ppp);
                ScrollArea::both()
                    .id_salt(self.texture.id())
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        let (_, space) = ui.allocate_space(size.max(area));
                        let rect = Rect::from_center_size(space.center(), size);
                        let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
                        ui.painter()
                            .image(self.texture.id(), rect, uv, Color32::WHITE);
                    });
            });
    }
}
