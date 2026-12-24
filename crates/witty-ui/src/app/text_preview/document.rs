//! Prepare styled text on the worker. Only lay out chunks near the viewport.
//! The `markdown` module preserves block boundaries, including across chunks.
mod markdown;

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Galley, Rect, ScrollArea, Ui, vec2};
use witty_preview::TextPreview;

use crate::chrome::ChromeColors;
use crate::galley_cache::{AtlasState, LayoutCache, LayoutKey};

const CHUNK: usize = 2048;
const CODE_X: f32 = 14.;
const CODE_Y: f32 = 12.;

#[derive(Default)]
pub(super) struct Document {
    pub(super) chunks: Vec<Chunk>,
    pub(super) start: usize,
    pub(super) truncated: bool,
    // Scan heights without touching the text of offscreen chunks.
    heights: Vec<f32>,
    markdown: bool,
    initial: bool,
    layouts: LayoutCache<Layout, usize>,
}

#[derive(Default, PartialEq, Clone, Copy)]
enum Kind {
    #[default]
    Source,
    Prose,
    Heading,
    Code,
}

#[derive(Default)]
pub(super) struct Chunk {
    pub(super) job: LayoutJob,
    pub(super) marker: Option<String>,
    kind: Kind,
    list_indent: f32,
    quotes: u16,
    continued: bool,
    continues: bool,
    gap: f32,
}

struct Layout {
    text: Arc<Galley>,
    marker: Option<Arc<Galley>>,
}

impl Document {
    pub(super) fn new(source: &TextPreview, markdown: bool, line: Option<u32>) -> Self {
        let mut doc = Self {
            truncated: source.truncated,
            markdown,
            initial: true,
            ..Self::default()
        };
        if markdown {
            doc.markdown(&source.text);
        } else {
            doc.rows(&mut Chunk::default(), &source.text, line);
        }
        doc
    }

    // Source and fenced code both break at line boundaries where possible.
    fn rows(&mut self, chunk: &mut Chunk, text: &str, line: Option<u32>) {
        let mut format = TextFormat::simple(FontId::monospace(13.5), Color32::PLACEHOLDER);
        if chunk.kind == Kind::Code {
            format.line_height = Some(21.6);
        }
        for (i, row) in text.lines().enumerate() {
            let target = line.is_some_and(|n| n as usize == i + 1);
            if target || chunk.job.text.len() + row.len() >= CHUNK {
                self.flush(chunk, true);
            }
            if target {
                self.start = self.chunks.len();
            }
            if !chunk.job.sections.is_empty() {
                chunk.job.append("\n", 0., format.clone());
            }
            self.write(chunk, row, &format);
        }
        self.flush(chunk, false);
    }

    fn write(&mut self, chunk: &mut Chunk, mut text: &str, format: &TextFormat) {
        while chunk.job.text.len() + text.len() > CHUNK {
            let end = text.floor_char_boundary(CHUNK - chunk.job.text.len());
            chunk.job.append(&text[..end], 0., format.clone());
            self.flush(chunk, true);
            text = &text[end..];
        }
        chunk.job.append(text, 0., format.clone());
    }

    fn flush(&mut self, chunk: &mut Chunk, continues: bool) {
        if chunk.job.sections.is_empty() {
            return;
        }
        let mut done = std::mem::replace(
            chunk,
            Chunk {
                kind: chunk.kind,
                list_indent: chunk.list_indent,
                quotes: chunk.quotes,
                continued: continues,
                ..Chunk::default()
            },
        );
        done.continues = continues;
        done.gap = done.gap_after(self.chunks.last());
        let lines = u16::try_from(done.job.text.split('\n').count()).unwrap_or(u16::MAX);
        let leading = done.job.sections[0].format.line_height.unwrap_or(17.);
        self.heights
            .push(done.gap + done.top() + f32::from(lines) * leading + done.bottom());
        self.chunks.push(done);
    }

    pub(super) fn show(&mut self, ui: &mut Ui, colors: &ChromeColors) {
        let gutter = if self.markdown {
            ui.painter()
                .rect_filled(ui.available_rect_before_wrap(), 0., colors.field);
            (ui.available_width() * 0.055).clamp(12., 22.)
        } else {
            12.
        };
        if self.truncated || self.chunks.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(gutter);
                ui.weak(if self.truncated {
                    "Showing the first 128 KiB"
                } else {
                    "No text to show"
                });
            });
        }
        if self.chunks.is_empty() {
            return;
        }
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]);
        if std::mem::take(&mut self.initial) {
            scroll = scroll.vertical_scroll_offset(self.heights[..self.start].iter().sum());
        }
        self.layouts.begin_frame(|| AtlasState::of(ui.ctx()));
        scroll.show_viewport(ui, |ui, view| {
            let key = LayoutKey {
                fetch: 0,
                font: FontId::proportional(15.),
                // Inline code is baked into the galley. Text colors are applied at paint time.
                color: colors.well,
                ppp: ui.pixels_per_point(),
                wrap_width: (ui.available_width() - 2. * gutter).max(1.),
            };
            let mut y = if self.markdown { gutter } else { 0. };
            let origin = ui.min_rect().min;
            for (i, height) in self.heights.iter_mut().enumerate() {
                if y > view.bottom() || y + *height <= view.top() {
                    y += *height;
                    continue;
                }
                let chunk = &self.chunks[i];
                let indent =
                    (chunk.list_indent + 14. * f32::from(chunk.quotes)).min(key.wrap_width * 0.55);
                let pos = origin + vec2(gutter + indent, y + chunk.gap);
                let area = Rect::from_min_size(pos, vec2(key.wrap_width - indent, 0.));
                let layout = self.layouts.get_or_layout(i, key.clone(), || {
                    chunk.layout(ui, area.width(), colors.well)
                });
                *height = chunk.gap + chunk.paint(ui, colors, area, layout);
                y += *height;
            }
            ui.set_min_height(y + gutter);
        });
        self.layouts.end_frame(|| AtlasState::of(ui.ctx()));
    }
}

impl Chunk {
    fn gap_after(&self, previous: Option<&Self>) -> f32 {
        let Some(prev) = previous else { return 0. };
        if self.continued || self.kind == Kind::Source {
            0.
        } else if self.kind == Kind::Heading {
            21.
        } else if self.quotes > prev.quotes {
            16.
        } else if self.list_indent > 0. && prev.list_indent > 0. {
            5.
        } else {
            10.
        }
    }

    fn top(&self) -> f32 {
        if self.kind == Kind::Code && !self.continued {
            CODE_Y
        } else {
            0.
        }
    }

    fn bottom(&self) -> f32 {
        match self.kind {
            Kind::Code if !self.continues => CODE_Y,
            Kind::Source => 4.,
            _ => 0.,
        }
    }

    fn layout(&self, ui: &Ui, width: f32, fill: Color32) -> Layout {
        let mut job = self.job.clone();
        let pad = if self.kind == Kind::Code { CODE_X } else { 0. };
        job.wrap.max_width = (width - 2. * pad).max(1.);
        if matches!(self.kind, Kind::Prose | Kind::Heading) {
            for section in &mut job.sections {
                let format = &mut section.format;
                if format.font_id.family == egui::FontFamily::Monospace {
                    format.background = fill;
                    format.background_margin = egui::Margin::symmetric(4, 1);
                    format.background_corner_radius = 4.into();
                }
            }
        }
        Layout {
            text: ui.painter().layout_job(job),
            marker: self.marker.as_ref().map(|label| {
                ui.painter().layout_no_wrap(
                    label.clone(),
                    FontId::proportional(14.),
                    Color32::PLACEHOLDER,
                )
            }),
        }
    }

    fn paint(&self, ui: &Ui, colors: &ChromeColors, mut area: Rect, layout: &Layout) -> f32 {
        let height = self.top() + layout.text.size().y.max(16.) + self.bottom();
        let mut pos = area.min + vec2(0., self.top());
        if self.kind == Kind::Code {
            area.max.y += height;
            let top = if self.continued { 0 } else { 7 };
            let bottom = if self.continues { 0 } else { 7 };
            let corners = egui::CornerRadius {
                nw: top,
                ne: top,
                sw: bottom,
                se: bottom,
            };
            ui.painter().rect_filled(area, corners, colors.well);
            pos.x += CODE_X;
        }
        if let Some(marker) = &layout.marker {
            let offset = vec2(-marker.size().x - 6., (23. - marker.size().y) * 0.5);
            ui.painter()
                .galley(area.min + offset, marker.clone(), colors.dim);
        }
        let color = match self.kind {
            Kind::Heading => colors.strong,
            Kind::Prose if self.quotes > 0 => colors.dim,
            _ => colors.text,
        };
        ui.painter().galley(pos, layout.text.clone(), color);
        height
    }
}
