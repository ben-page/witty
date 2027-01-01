//! The armed card's lines, placement and interactive button.
use std::fmt::Write;
use std::sync::Arc;
use std::time::SystemTime;

use egui::{Color32, Galley, TextStyle, Ui, vec2};
use witty_preview::MediaPreview;

use super::Card;
use crate::galley_cache::{AtlasState, LayoutKey};
use crate::links::push_shown;

pub(super) fn details(info: &MediaPreview, now: SystemTime) -> String {
    let mut lines = Vec::new();
    let mut description = info.facts.mime.clone().unwrap_or_default();
    if let Some((w, h)) = info.dimensions {
        let _ = write!(description, " · {w} × {h}");
    }
    lines.push(description);
    for value in [&info.title, &info.artist].into_iter().flatten() {
        let mut line = String::new();
        push_shown(&mut line, value);
        lines.push(line);
    }
    let mut audio = Vec::new();
    if let Some(codec) = &info.codec {
        let mut name = String::new();
        push_shown(&mut name, codec);
        audio.push(name);
    }
    if let Some(d) = info.duration {
        audio.push(format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60));
    }
    if let Some(hz) = info.sample_rate {
        audio.push(format!("{hz} Hz"));
    }
    if let Some(kbps) = info.bitrate {
        audio.push(format!("{kbps} kb/s"));
    }
    if !audio.is_empty() {
        lines.push(audio.join(" · "));
    }
    let mut file = format!("{} bytes", info.bytes);
    if let Some(age) = info.modified.and_then(|t| now.duration_since(t).ok()) {
        let seconds = age.as_secs();
        let (step, unit) = match seconds {
            0..60 => (1, "s"),
            60..3600 => (60, "min"),
            3600..86400 => (3600, "h"),
            _ => (86400, "d"),
        };
        let _ = write!(file, " · modified {} {unit} ago", seconds / step);
    }
    lines.push(file);
    lines.join("\n")
}

impl Card {
    // A card can outlive the Ctrl press. Keep its text between frames and
    // reflow only for a new answer, width, colour, font or scale.
    fn line(&mut self, ui: &Ui, line: u8, width: f32) -> Arc<Galley> {
        let body = TextStyle::Body.resolve(ui.style());
        let (text, font, color) = match line {
            0 => (
                &self.path,
                crate::chrome::medium(body.size),
                ui.visuals().strong_text_color(),
            ),
            1 => (&self.details, body, ui.visuals().text_color()),
            _ => (
                &self.label,
                TextStyle::Button.resolve(ui.style()),
                Color32::PLACEHOLDER,
            ),
        };
        let key = LayoutKey {
            fetch: 0,
            font: font.clone(),
            color,
            wrap_width: width,
            ppp: ui.pixels_per_point(),
        };
        Arc::clone(self.layouts.get_or_layout(line, key, || {
            ui.painter().layout(text.clone(), font, color, width)
        }))
    }

    fn body(&mut self, ui: &mut Ui, width: f32) {
        ui.vertical_centered(|ui| {
            if let Some(t) = &self.thumbnail {
                ui.add(
                    egui::Image::from_texture(t)
                        .max_size(vec2(width.min(240.).min(ui.available_width()), 180.))
                        .fit_to_original_size(1.0),
                );
            } else if self.facts.kind == witty_preview::FileKind::Video {
                ui.label(crate::kept_text::text(
                    ui.ctx(),
                    "▶",
                    &egui::FontId::proportional(36.),
                ));
            }
        });
        for line in [0, 1] {
            ui.label(self.line(ui, line, ui.available_width()));
        }
    }

    pub(super) fn show(&mut self, ui: &Ui) -> bool {
        self.layouts.begin_frame(|| AtlasState::of(ui.ctx()));
        let bounds = ui.ctx().content_rect();
        let width = 260.0_f32.min(bounds.width() - 16.).max(1.);
        let below = bounds.bottom() - self.anchor.bottom() >= self.anchor.top() - bounds.top();
        let (at, corner, height) = if below {
            (
                self.anchor.left_bottom(),
                egui::Align2::LEFT_TOP,
                bounds.bottom() - self.anchor.bottom(),
            )
        } else {
            (
                self.anchor.left_top(),
                egui::Align2::LEFT_BOTTOM,
                self.anchor.top() - bounds.top(),
            )
        };
        // All cards are one area, whose scroll egui keeps.
        let opens = self.rect == egui::Rect::NOTHING;
        let shown = egui::Area::new(egui::Id::unique("witty-media-card"))
            .order(egui::Order::Foreground)
            .movable(false)
            .pivot(corner)
            .fixed_pos(at)
            .constrain_to(bounds)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style())
                    .show(ui, |ui| {
                        ui.set_width(width);
                        let max = (height - 60.).max(24.);
                        // Else its room is the card's height last frame, and it grows by a button a frame when the
                        // thumbnail comes.
                        ui.set_max_height(max);
                        let mut area = egui::ScrollArea::vertical().max_height(max);
                        if opens {
                            area = area.vertical_scroll_offset(0.0);
                        }
                        area.show(ui, |ui| self.body(ui, width));
                        let button_width = (width - ui.spacing().button_padding.x * 2.).max(1.);
                        let label = self.line(ui, 2, button_width);
                        // A pointer press cannot carry over to a new target.
                        let open = ui
                            .push_id(self.generation, |ui| {
                                ui.add_enabled(self.enabled, egui::Button::new(label))
                            })
                            .inner;
                        if self.focused {
                            open.request_focus();
                        }
                        // The keyboard router handles Enter and Space, respecting
                        // the IME and modes before the button sees them.
                        open.clicked_by(egui::PointerButton::Primary)
                    })
                    .inner
            });
        self.layouts.end_frame(|| AtlasState::of(ui.ctx()));
        self.rect = shown.response.rect;
        shown.inner
    }
}
