//! Prepare styled text on the worker. Only lay out chunks near the viewport.
//! Markdown supplies text and styles only. No URL, image or HTML renderer is involved.
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Galley, ScrollArea, Ui};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use witty_preview::TextPreview;

use crate::chrome::medium;
use crate::galley_cache::{AtlasState, LayoutCache, LayoutKey};

const CHUNK: usize = 2048;

#[derive(Default)]
pub(super) struct Document {
    pub(super) chunks: Vec<LayoutJob>,
    pub(super) start: usize,
    pub(super) truncated: bool,
    heights: Vec<f32>,
    initial: bool,
    layouts: LayoutCache<Arc<Galley>, usize>,
}

impl Document {
    pub(super) fn new(source: &TextPreview, markdown: bool, line: Option<u32>) -> Self {
        let mut doc = Self {
            truncated: source.truncated,
            initial: true,
            ..Self::default()
        };
        if markdown {
            doc.markdown(&source.text);
        } else {
            let mono = FontId::monospace(13.5);
            let mut current = LayoutJob::default();
            for (i, row) in source.text.lines().enumerate() {
                let target = line.is_some_and(|n| n as usize == i + 1);
                if target || current.text.len() + row.len() > CHUNK {
                    doc.flush(&mut current);
                }
                if target {
                    doc.start = doc.chunks.len();
                }
                if !current.sections.is_empty() {
                    append(&mut current, "\n", &mono, false);
                }
                doc.write(&mut current, row, &mono, false);
            }
            doc.flush(&mut current);
        }
        doc
    }

    fn flush(&mut self, job: &mut LayoutJob) {
        if !job.sections.is_empty() {
            let lines = job.text.split('\n').count();
            self.heights
                .push(f32::from(u16::try_from(lines).unwrap_or(u16::MAX)) * 17.);
            self.chunks.push(std::mem::take(job));
        }
    }

    fn write(&mut self, job: &mut LayoutJob, mut text: &str, font: &FontId, italic: bool) {
        while job.text.len() + text.len() > CHUNK {
            let end = text.floor_char_boundary(CHUNK.saturating_sub(job.text.len()));
            append(job, &text[..end], font, italic);
            self.flush(job);
            text = &text[end..];
        }
        append(job, text, font, italic);
    }

    fn markdown(&mut self, text: &str) {
        let mut job = LayoutJob::default();
        let body = FontId::proportional(14.);
        let code = FontId::monospace(13.5);
        let mut font = body.clone();
        let mut italic = false;
        let mut styles = Vec::new();
        let mut lists = Vec::new();
        for event in Parser::new(text) {
            match event {
                Event::Start(tag) => {
                    styles.push((font.clone(), italic));
                    match tag {
                        Tag::Heading { level, .. } => {
                            font = medium(match level {
                                HeadingLevel::H1 => 23.,
                                HeadingLevel::H2 => 19.,
                                _ => 16.,
                            });
                        }
                        Tag::CodeBlock(_) => font = code.clone(),
                        Tag::Strong => font = medium(font.size),
                        Tag::Emphasis | Tag::BlockQuote(_) => italic = true,
                        Tag::List(first) => lists.push(first),
                        Tag::Item => {
                            self.flush(&mut job);
                            let prefix = if let Some(Some(n)) = lists.last_mut() {
                                let label = format!("{n}. ");
                                *n = n.saturating_add(1);
                                label
                            } else {
                                "• ".into()
                            };
                            append(&mut job, &prefix, &font, false);
                        }
                        _ => {}
                    }
                }
                Event::End(tag) => {
                    if let Some(previous) = styles.pop() {
                        (font, italic) = previous;
                    }
                    if matches!(tag, TagEnd::List(_)) {
                        lists.pop();
                    }
                    if matches!(
                        tag,
                        TagEnd::Paragraph
                            | TagEnd::Item
                            | TagEnd::Heading(_)
                            | TagEnd::CodeBlock
                            | TagEnd::HtmlBlock
                    ) {
                        self.flush(&mut job);
                    }
                }
                Event::Text(value) => self.write(&mut job, &value, &font, italic),
                Event::Code(value) | Event::Html(value) | Event::InlineHtml(value) => {
                    self.write(&mut job, &value, &code, false);
                }
                Event::SoftBreak => self.write(&mut job, " ", &font, italic),
                Event::HardBreak => self.write(&mut job, "\n", &font, italic),
                Event::Rule => {
                    append(&mut job, "—", &body, false);
                    self.flush(&mut job);
                }
                _ => {}
            }
        }
        self.flush(&mut job);
    }

    pub(super) fn show(&mut self, ui: &mut Ui) {
        if self.truncated {
            ui.weak("Showing the first 128 KiB");
        }
        if self.chunks.is_empty() {
            ui.weak("No text to show");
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
                font: FontId::proportional(14.),
                color: ui.visuals().text_color(),
                ppp: ui.pixels_per_point(),
                wrap_width: ui.available_width().max(1.),
            };
            let mut y = 0.;
            let origin = ui.min_rect().min;
            for (i, height) in self.heights.iter_mut().enumerate() {
                if y <= view.bottom() && y + *height > view.top() {
                    let galley = self.layouts.get_or_layout(i, key.clone(), || {
                        let mut job = self.chunks[i].clone();
                        job.wrap.max_width = key.wrap_width;
                        ui.painter().layout_job(job)
                    });
                    *height = galley.size().y.max(16.) + 4.;
                    ui.painter()
                        .galley(origin + egui::vec2(0., y), galley.clone(), key.color);
                }
                y += *height;
            }
            ui.set_min_height(y);
        });
        self.layouts.end_frame(|| AtlasState::of(ui.ctx()));
    }
}

fn append(job: &mut LayoutJob, text: &str, font: &FontId, italics: bool) {
    let mut format = TextFormat::simple(font.clone(), Color32::PLACEHOLDER);
    format.italics = italics;
    job.append(text, 0., format);
}
