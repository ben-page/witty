//! Read Markdown as styled text only. Links and images contribute their labels,
//! HTML stays literal, and nothing resolves a URL or opens another file.
use egui::{Color32, FontId, TextFormat};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

use super::{Chunk, Document, Kind};
use crate::chrome::medium;

fn prose(quoted: bool) -> TextFormat {
    let size = if quoted { 14. } else { 15. };
    let mut format = TextFormat::simple(FontId::proportional(size), Color32::PLACEHOLDER);
    format.line_height = Some(size * 1.55);
    format
}

fn heading(level: HeadingLevel) -> TextFormat {
    let (size, leading) = match level {
        HeadingLevel::H1 => (25.5, 30.6),
        HeadingLevel::H2 => (18.5, 24.),
        HeadingLevel::H3 => (17., 23.),
        _ => (15., 22.),
    };
    let mut format = TextFormat::simple(medium(size), Color32::PLACEHOLDER);
    format.line_height = Some(leading);
    format
}

struct List {
    next: Option<u64>,
    parent_indent: f32,
}

impl List {
    fn mark(&mut self, chunk: &mut Chunk) {
        let (label, width) = if let Some(n) = self.next {
            self.next = Some(n.saturating_add(1));
            let label = format!("{n}.");
            let digits = u16::try_from(label.len() - 1).unwrap_or(u16::MAX);
            (label, 10. + 9. * f32::from(digits.max(2)))
        } else {
            ("•".into(), 22.)
        };
        chunk.list_indent = self.parent_indent + width;
        chunk.marker = Some(label);
    }
}

struct Reader {
    chunk: Chunk,
    format: TextFormat,
    styles: Vec<TextFormat>,
    lists: Vec<List>,
}

impl Reader {
    fn start(&mut self, doc: &mut Document, tag: &Tag<'_>) {
        self.styles.push(self.format.clone());
        match tag {
            Tag::Heading { level, .. } => {
                doc.flush(&mut self.chunk, false);
                self.chunk.kind = Kind::Heading;
                self.format = heading(*level);
            }
            Tag::Strong => self.format.font_id = medium(self.format.font_id.size),
            Tag::Emphasis => self.format.italics = true,
            Tag::BlockQuote(_) => {
                doc.flush(&mut self.chunk, false);
                self.chunk.quotes = self.chunk.quotes.saturating_add(1);
                self.format = prose(true);
            }
            Tag::List(next) => {
                doc.flush(&mut self.chunk, false);
                self.lists.push(List {
                    next: *next,
                    parent_indent: self.chunk.list_indent,
                });
            }
            Tag::Item => {
                if let Some(list) = self.lists.last_mut() {
                    list.mark(&mut self.chunk);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, doc: &mut Document, tag: TagEnd) {
        if let Some(previous) = self.styles.pop() {
            self.format = previous;
        }
        match tag {
            TagEnd::List(_) => {
                if let Some(list) = self.lists.pop() {
                    self.chunk.list_indent = list.parent_indent;
                }
            }
            TagEnd::BlockQuote(_) => {
                doc.flush(&mut self.chunk, false);
                self.chunk.quotes = self.chunk.quotes.saturating_sub(1);
            }
            TagEnd::Heading(_) => {
                doc.flush(&mut self.chunk, false);
                self.chunk.kind = Kind::Prose;
            }
            TagEnd::Paragraph | TagEnd::HtmlBlock | TagEnd::Item => {
                doc.flush(&mut self.chunk, false);
                self.chunk.marker = None;
            }
            _ => {}
        }
    }
}

impl Document {
    pub(super) fn markdown(&mut self, text: &str) {
        let mut reader = Reader {
            chunk: Chunk {
                kind: Kind::Prose,
                ..Chunk::default()
            },
            format: prose(false),
            styles: Vec::new(),
            lists: Vec::new(),
        };
        let mut events = Parser::new(text);
        while let Some(event) = events.next() {
            match event {
                Event::Start(Tag::CodeBlock(_)) => {
                    self.flush(&mut reader.chunk, false);
                    let mut code = String::new();
                    for event in events.by_ref() {
                        match event {
                            Event::End(TagEnd::CodeBlock) => break,
                            Event::Text(value) => code.push_str(&value),
                            _ => {}
                        }
                    }
                    reader.chunk.kind = Kind::Code;
                    self.rows(&mut reader.chunk, &code, None);
                    reader.chunk.kind = Kind::Prose;
                }
                Event::Start(tag) => reader.start(self, &tag),
                Event::End(tag) => reader.end(self, tag),
                Event::Text(value) => self.write(&mut reader.chunk, &value, &reader.format),
                Event::Code(value) | Event::Html(value) | Event::InlineHtml(value) => {
                    let mut code =
                        TextFormat::simple(FontId::monospace(13.5), Color32::PLACEHOLDER);
                    code.line_height = reader.format.line_height;
                    self.write(&mut reader.chunk, &value, &code);
                }
                Event::SoftBreak => self.write(&mut reader.chunk, " ", &reader.format),
                Event::HardBreak => self.write(&mut reader.chunk, "\n", &reader.format),
                Event::Rule => {
                    self.flush(&mut reader.chunk, false);
                    self.write(&mut reader.chunk, "—", &reader.format);
                    self.flush(&mut reader.chunk, false);
                }
                _ => {}
            }
        }
        self.flush(&mut reader.chunk, false);
    }
}
