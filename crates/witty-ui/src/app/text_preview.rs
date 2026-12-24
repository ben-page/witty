//! One read-only preview beside the active terminal tab. A new click replaces
//! the previous panel and drops its reply channel, including any late answer.
//! `document` prepares text and Markdown off the UI thread and lays out visible chunks.
mod document;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::chrome::ChromeColors;
use crate::galley_cache::{AtlasState, LayoutCache, LayoutKey};
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};
use egui::text::{LayoutJob, TextWrapping};
use egui::{Color32, Context, Frame, Galley, Panel, TextStyle, Ui};
use witty_platform::OpenPlan;
use witty_preview::{FileKind, FileReader};
use witty_protocol::LinkTargetView;

use super::ClientApp;
use crate::links::{Hover, push_shown};
use document::Document;

const TIMEOUT: Duration = Duration::from_secs(3);
type Answer = Result<Document, &'static str>;

struct Read {
    path: String,
    line: Option<u32>,
    reply: Sender<Answer>,
}

impl Read {
    fn load(&self, files: &dyn FileReader) -> Answer {
        let path = Path::new(&self.path);
        let source = files
            .text_preview(path)
            .map_err(|_| "Couldn’t read this file.")?
            .ok_or("This file is missing or no longer contains UTF-8 text.")?;
        let markdown = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| {
                ["md", "markdown", "mdown", "mkd"]
                    .iter()
                    .any(|s| ext.eq_ignore_ascii_case(s))
            });
        // A line number refers to the source, including blank lines and markup.
        Ok(Document::new(
            &source,
            markdown && self.line.is_none(),
            self.line,
        ))
    }
}

/// One active read and at most one pending path per window, even on a stuck mount.
struct Worker {
    jobs: Sender<Read>,
    pending: Receiver<Read>,
}

impl Worker {
    fn spawn(files: Arc<dyn FileReader>, ctx: Context) -> Option<Self> {
        let (jobs, pending) = bounded::<Read>(1);
        let rx = pending.clone();
        std::thread::Builder::new()
            .name("witty-text-preview".into())
            .spawn(move || {
                for read in rx {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        read.load(&*files)
                    }))
                    .unwrap_or(Err("Couldn’t prepare this preview."));
                    if read.reply.send(result).is_ok() {
                        ctx.request_repaint();
                    }
                }
            })
            .ok()?;
        Some(Self { jobs, pending })
    }
}

#[derive(Default)]
pub(super) struct Preview {
    worker: Option<Worker>,
    panel: Option<Box<Side>>,
}

struct Side {
    hover: Hover,
    header: LayoutCache<Arc<Galley>, Label>,
    title: String,
    path: String,
    enabled: bool,
    editor: String,
    settings: witty_config::LinksSettings,
    content: Content,
}

enum Content {
    Loading {
        reply: Receiver<Answer>,
        deadline: f64,
    },
    Ready(Answer),
}

impl ClientApp {
    pub(super) fn previews_text(&self, hover: &Hover) -> bool {
        self.settings.get().links.open_text_file_previews
            && hover
                .facts
                .as_ref()
                .is_some_and(|f| f.kind == FileKind::Text)
    }

    pub(super) fn preview_text(&mut self, hover: Hover) {
        let LinkTargetView::File { path, line, .. } = &hover.link.target else {
            return;
        };
        let (reply, rx) = bounded(1);
        let read = Read {
            path: path.to_string(),
            line: *line,
            reply,
        };
        let mut shown = String::new();
        push_shown(
            &mut shown,
            &crate::home_path::shorten(path, self.profiles.home.as_deref()),
        );
        let mut title = String::new();
        let name = Path::new(path.as_str())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path);
        push_shown(&mut title, name);
        if let Some(line) = line {
            use std::fmt::Write;
            let _ = write!(title, " · line {line}");
        }
        let worker = &mut self.text_preview.worker;
        if worker.is_none() {
            *worker = Worker::spawn(Arc::clone(&self.files), self.ctx.clone());
        }
        if let Some(worker) = worker {
            let _ = worker.pending.try_recv();
            let _ = worker.jobs.try_send(read);
        }
        self.text_preview.panel = Some(Box::new(Side {
            header: LayoutCache::default(),
            title,
            path: shown,
            enabled: self.refused_for_desktop(&hover).is_none(),
            editor: self.editor_label(&hover),
            settings: self.settings.get().links.clone(),
            hover,
            content: Content::Loading {
                reply: rx,
                deadline: self.ctx.input(|i| i.time) + TIMEOUT.as_secs_f64(),
            },
        }));
        self.drop_link_hover();
        self.ctx.request_repaint();
    }

    fn editor_label(&self, hover: &Hover) -> String {
        let mut label = String::from("Open in ");
        match self.text_plan(hover) {
            Some(OpenPlan::InTab { name, .. } | OpenPlan::Detached { name, .. }) => {
                push_shown(&mut label, &name);
            }
            _ => push_shown(
                &mut label,
                hover.app.as_ref().map_or("editor", |app| &app.name),
            ),
        }
        label
    }

    pub(super) fn draw_text_preview(&mut self, ui: &mut Ui) {
        let Some(mut side) = self.text_preview.panel.take() else {
            return;
        };
        let term = side.hover.term;
        if !self.mirror.in_workspace(term) {
            return;
        }
        if !self
            .mirror
            .active_tab()
            .is_some_and(|tab| crate::command::tab_terms(tab).any(|t| t == term))
            && !self.mirror.shown_scratch().is_some_and(|s| s.term == term)
        {
            self.text_preview.panel = Some(side);
            return;
        }
        if side.settings != self.settings.get().links {
            side.header = LayoutCache::default();
            side.enabled = self.refused_for_desktop(&side.hover).is_none();
            side.editor = self.editor_label(&side.hover);
            side.settings = self.settings.get().links.clone();
        }
        let max = (ui.available_width() * 0.7).max(1.);
        let action = Panel::right("text-preview")
            .resizable(true)
            .default_size((ui.available_width() * 0.42).clamp(300., 580.))
            .size_range(240_f32.min(max)..=max)
            .frame(Frame::new().fill(self.chrome.well))
            .show(ui, |ui| side.show(ui, &self.chrome))
            .inner;
        match action {
            Action::Close => {
                self.ctx.request_repaint();
                return;
            }
            Action::Open => self.open_link(&side.hover),
            Action::None => {}
        }
        self.text_preview.panel = Some(side);
    }
}

enum Action {
    None,
    Close,
    Open,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Label {
    Title,
    Path,
    Editor,
    Close,
}

impl Side {
    fn label(&mut self, ui: &Ui, label: Label) -> Arc<Galley> {
        let (text, style, color) = match label {
            Label::Title => (
                self.title.as_str(),
                TextStyle::Body,
                ui.visuals().strong_text_color(),
            ),
            Label::Path => (
                self.path.as_str(),
                TextStyle::Body,
                ui.visuals().weak_text_color(),
            ),
            Label::Editor => (
                self.editor.as_str(),
                TextStyle::Button,
                Color32::PLACEHOLDER,
            ),
            Label::Close => ("×", TextStyle::Button, Color32::PLACEHOLDER),
        };
        let font = style.resolve(ui.style());
        let width = match label {
            Label::Editor => ui.available_width() * 0.6,
            Label::Close => f32::INFINITY,
            _ => ui.available_width(),
        }
        .max(1.);
        let key = LayoutKey {
            fetch: 0,
            wrap_width: width,
            ppp: ui.pixels_per_point(),
            font: font.clone(),
            color,
        };
        self.header
            .get_or_layout(label, key, || {
                let mut job = LayoutJob::simple(text.to_owned(), font, color, width);
                if label != Label::Path {
                    job.wrap = TextWrapping::truncate_at_width(width);
                }
                ui.painter().layout_job(job)
            })
            .clone()
    }

    fn header(&mut self, ui: &mut Ui) -> Action {
        self.header.begin_frame(|| AtlasState::of(ui.ctx()));
        let mut action = Action::None;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(self.label(ui, Label::Close))
                    .on_hover_text("Close preview")
                    .clicked()
                {
                    action = Action::Close;
                }
                if ui
                    .add_enabled(
                        self.enabled,
                        egui::Button::new(self.label(ui, Label::Editor)),
                    )
                    .on_disabled_hover_text(
                        "Desktop opening unavailable. Set an editor in Terminal settings.",
                    )
                    .clicked()
                {
                    action = Action::Open;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(self.label(ui, Label::Title));
                });
            });
        });
        ui.label(self.label(ui, Label::Path));
        self.header.end_frame(|| AtlasState::of(ui.ctx()));
        action
    }

    fn show(&mut self, ui: &mut Ui, colors: &ChromeColors) -> Action {
        let action = Frame::new()
            .inner_margin(egui::Margin {
                bottom: 8,
                ..egui::Margin::same(12)
            })
            .show(ui, |ui| self.header(ui))
            .inner;
        if let Content::Loading { reply, deadline } = &self.content {
            let remaining = deadline - ui.input(|i| i.time);
            self.content = Content::Ready(match reply.try_recv() {
                Ok(answer) => answer,
                Err(TryRecvError::Disconnected) => Err("Preview unavailable."),
                Err(TryRecvError::Empty) if remaining <= 0. => {
                    Err("Reading this file took too long.")
                }
                Err(TryRecvError::Empty) => {
                    ui.ctx()
                        .request_repaint_after(Duration::from_secs_f64(remaining));
                    ui.indent("loading", |ui| ui.label("Loading…"));
                    return action;
                }
            });
        }
        match &mut self.content {
            Content::Ready(Ok(doc)) => doc.show(ui, colors),
            Content::Ready(Err(e)) => {
                ui.indent("error", |ui| ui.label(*e));
            }
            Content::Loading { .. } => {}
        }
        action
    }
}
