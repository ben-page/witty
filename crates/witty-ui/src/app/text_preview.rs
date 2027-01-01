//! One read-only preview beside the active terminal tab: a file, or an image a
//! program drew, which has no path. A new click replaces
//! the previous panel and drops its reply channel, including any late answer.
//! `worker` reads files and checks browser eligibility off the UI thread.
//! `picture` fits and zooms a decoded PNG or JPEG.
//! `document` prepares text and Markdown and lays out visible chunks.
mod document;
mod picture;
mod worker;
use worker::Worker;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::link_worker::{Job, OPEN_TIMEOUT, Open, Origin};
use crate::chrome::ChromeColors;
use crate::galley_cache::{AtlasState, LayoutCache, LayoutKey};
use crate::hover::Hover as _;
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};
use egui::text::{LayoutJob, TextWrapping};
use egui::{Color32, Frame, Galley, Panel, TextStyle, Ui};
use witty_platform::{Desktop, FileStamp, OpenPlan};
use witty_preview::FileKind;
use witty_protocol::{LinkTargetView, TerminalId};

use super::ClientApp;
use super::graphics::Snapshot;
use crate::links::{Hover, push_shown};
use document::Document;

const TIMEOUT: Duration = Duration::from_secs(3);
type Answer = Result<Loaded, &'static str>;

struct Browser {
    stamp: FileStamp,
    handler: String,
    warning: String,
}

enum Loaded {
    Text {
        doc: Document,
        browser: Option<Box<Browser>>,
    },
    Image(picture::Picture),
}

struct Read {
    source: Source,
    reply: Sender<Answer>,
}

/// What the worker prepares.
enum Source {
    Text { path: String, line: Option<u32> },
    Image { path: String },
    Inline(Snapshot),
}

pub(super) struct Preview {
    desktop: Arc<dyn Desktop>,
    worker: Option<Worker>,
    panel: Option<Box<Side>>,
}

impl Preview {
    pub(super) fn new(desktop: Arc<dyn Desktop>) -> Self {
        Self {
            desktop,
            worker: None,
            panel: None,
        }
    }

    #[cfg(test)]
    pub(super) fn is_open(&self) -> bool {
        self.panel.is_some()
    }

    #[cfg(test)]
    pub(super) fn is_loading(&self) -> bool {
        self.panel
            .as_ref()
            .is_some_and(|side| matches!(side.content, Content::Loading { .. }))
    }

    /// Waits for the open preview's worker.
    #[cfg(test)]
    pub(super) fn finish_loading(&mut self) {
        let side = self.panel.as_mut().expect("an open preview");
        if let Content::Loading { reply, .. } = &side.content {
            let answer = reply.recv_timeout(Duration::from_secs(10));
            side.content = Content::Ready(answer.expect("the worker's answer"));
        }
    }
}

/// What the panel shows.
enum Subject {
    File(Box<Hover>),
    Inline(TerminalId, Snapshot),
}

impl Subject {
    fn term(&self) -> TerminalId {
        match self {
            Self::File(hover) => hover.term,
            Self::Inline(term, _) => *term,
        }
    }

    fn file(&self) -> Option<&Hover> {
        match self {
            Self::File(hover) => Some(hover),
            Self::Inline(..) => None,
        }
    }
}

struct Side {
    subject: Subject,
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
    pub(super) fn previews_file(&self, hover: &Hover) -> bool {
        let links = &self.settings.get().links;
        hover.facts.as_ref().is_some_and(|facts| match facts.kind {
            FileKind::Text => links.open_text_file_previews,
            FileKind::Image => {
                links.open_image_file_previews
                    && matches!(facts.mime.as_deref(), Some("image/png" | "image/jpeg"))
            }
            _ => false,
        })
    }

    pub(super) fn preview_file(&mut self, hover: Hover) {
        let LinkTargetView::File { path, line, .. } = &hover.link.target else {
            return;
        };
        let image = is_image(&hover);
        let line = line.filter(|_| !image);
        let source = if image {
            Source::Image {
                path: path.to_string(),
            }
        } else {
            Source::Text {
                path: path.to_string(),
                line,
            }
        };
        let mut shown = String::new();
        let display = if witty_preview::html_path(Path::new(path.as_str())) {
            std::borrow::Cow::Borrowed(path.as_str())
        } else {
            crate::home_path::shorten(path, self.profiles.home.as_deref())
        };
        push_shown(&mut shown, &display);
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
        let content = self.prepare_preview(source);
        self.text_preview.panel = Some(Box::new(Side {
            header: LayoutCache::default(),
            title,
            path: shown,
            enabled: self.refused_for_desktop(&hover).is_none(),
            editor: self.editor_label(&hover),
            settings: self.settings.get().links.clone(),
            subject: Subject::File(Box::new(hover)),
            content,
        }));
        self.drop_link_hover();
        self.ctx.request_repaint();
    }

    /// Shows an image drawn in `term`. It has no file, so there is nothing to open elsewhere.
    pub(super) fn preview_image(&mut self, term: TerminalId, image: Snapshot) {
        if let Some(side) = &self.text_preview.panel
            && let Subject::Inline(shown_in, shown) = &side.subject
            && *shown_in == term
            && shown.same(&image)
        {
            return;
        }
        let content = self.prepare_preview(Source::Inline(image.clone()));
        self.text_preview.panel = Some(Box::new(Side {
            header: LayoutCache::default(),
            title: "Terminal image".into(),
            path: String::new(),
            enabled: false,
            editor: String::new(),
            settings: self.settings.get().links.clone(),
            subject: Subject::Inline(term, image),
            content,
        }));
        self.drop_link_hover();
        self.ctx.request_repaint();
    }

    /// Hands `source` to the worker, in place of one still waiting.
    fn prepare_preview(&mut self, source: Source) -> Content {
        let (reply, rx) = bounded(1);
        let worker = &mut self.text_preview.worker;
        if worker.is_none() {
            *worker = Worker::spawn(
                Arc::clone(&self.files),
                self.text_preview.desktop.clone(),
                self.ctx.clone(),
            );
        }
        if let Some(worker) = worker {
            let _ = worker.pending.try_recv();
            let _ = worker.jobs.try_send(Read { source, reply });
        }
        Content::Loading {
            reply: rx,
            deadline: self.ctx.input(|i| i.time) + TIMEOUT.as_secs_f64(),
        }
    }

    pub(super) fn editor_label(&self, hover: &Hover) -> String {
        if is_image(hover) {
            return "Open externally".into();
        }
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
        let term = side.subject.term();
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
        if side.settings != self.settings.get().links
            && let Some(hover) = side.subject.file()
        {
            side.header = LayoutCache::default();
            side.enabled = self.refused_for_desktop(hover).is_none();
            side.editor = self.editor_label(hover);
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
            Action::Open => {
                if let Some(hover) = side.subject.file() {
                    self.open_link(hover);
                }
            }
            Action::Copy => match &side.subject {
                Subject::File(hover) => self.copy_path(hover),
                Subject::Inline(_, image) => self.copy_image(image.clone()),
            },
            Action::Browser => {
                if let Some(browser) = side.content.browser()
                    && let Some(hover) = side.subject.file()
                    && let LinkTargetView::File { path, .. } = &hover.link.target
                {
                    self.link_worker.send(Job::Open {
                        open: Open::Browser {
                            path: path.to_string(),
                            stamp: browser.stamp,
                            handler: browser.handler.clone(),
                            deadline: Instant::now() + OPEN_TIMEOUT,
                        },
                        origin: Origin::Link,
                    });
                }
            }
            Action::None => {}
        }
        self.text_preview.panel = Some(side);
    }
}

fn is_image(hover: &Hover) -> bool {
    hover
        .facts
        .as_ref()
        .is_some_and(|f| f.kind == FileKind::Image)
}

enum Action {
    None,
    Close,
    Open,
    Copy,
    Browser,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Label {
    Title,
    Path,
    Editor,
    Copy,
    Browser,
    Warning,
    Close,
}

impl Content {
    fn browser(&self) -> Option<&Browser> {
        match self {
            Content::Ready(Ok(Loaded::Text { browser, .. })) => browser.as_deref(),
            _ => None,
        }
    }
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
            Label::Copy => (
                match self.subject {
                    Subject::File(_) => "Copy path",
                    Subject::Inline(..) => "Copy image",
                },
                TextStyle::Button,
                Color32::PLACEHOLDER,
            ),
            Label::Browser => ("Open in browser", TextStyle::Button, Color32::PLACEHOLDER),
            Label::Warning => (
                self.content.browser().map_or("", |b| b.warning.as_str()),
                TextStyle::Body,
                ui.visuals().weak_text_color(),
            ),
            Label::Close => ("×", TextStyle::Button, Color32::PLACEHOLDER),
        };
        let font = style.resolve(ui.style());
        let width = match label {
            Label::Editor => ui.available_width() * 0.6,
            Label::Close | Label::Copy => f32::INFINITY,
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
                if !matches!(label, Label::Path | Label::Warning) {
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
                    .hover_text("Close preview")
                    .clicked()
                {
                    action = Action::Close;
                }
                if let Some(image) = self.subject.file().map(is_image)
                    && ui
                        .add_enabled(
                            self.enabled,
                            egui::Button::new(self.label(ui, Label::Editor)),
                        )
                        .disabled_hover_text(if image {
                            "Desktop opening unavailable."
                        } else {
                            "Desktop opening unavailable. Set an editor in Terminal settings."
                        })
                        .clicked()
                {
                    action = Action::Open;
                }
                if ui.button(self.label(ui, Label::Copy)).clicked() {
                    action = Action::Copy;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(self.label(ui, Label::Title));
                });
            });
        });
        if self.subject.file().is_some() {
            ui.label(self.label(ui, Label::Path));
        }
        if self.content.browser().is_some() {
            ui.horizontal_wrapped(|ui| {
                if ui.button(self.label(ui, Label::Browser)).clicked() {
                    action = Action::Browser;
                }
                ui.label(self.label(ui, Label::Warning));
            });
        }
        self.header.end_frame(|| AtlasState::of(ui.ctx()));
        action
    }

    fn poll(&mut self, ui: &Ui) {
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
                    return;
                }
            });
        }
    }

    fn show(&mut self, ui: &mut Ui, colors: &ChromeColors) -> Action {
        self.poll(ui);
        let action = Frame::new()
            .inner_margin(egui::Margin {
                bottom: 8,
                ..egui::Margin::same(12)
            })
            .show(ui, |ui| self.header(ui))
            .inner;
        match &mut self.content {
            Content::Ready(Ok(Loaded::Text { doc, .. })) => doc.show(ui, colors),
            Content::Ready(Ok(Loaded::Image(picture))) => picture.show(ui),
            Content::Ready(Err(e)) => {
                ui.indent("error", |ui| ui.label(*e));
            }
            Content::Loading { .. } => {
                ui.indent("loading", |ui| ui.label("Loading…"));
            }
        }
        action
    }
}
