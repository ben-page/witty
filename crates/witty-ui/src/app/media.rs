//! Ctrl arms a file once. Its card survives releasing Ctrl and moving onto
//! the card, but never a change to the hover generation (including the cells).
//! `card` draws the preview and its button.
mod card;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crossbeam_channel::{Receiver, Sender, bounded};
use egui::{Context, Event, Key, Pos2, Rect, TextureHandle, Ui, vec2};
use witty_preview::{FileKind, FileReader, MediaPreview, PreviewCache};
use witty_protocol::LinkTargetView;

use super::ClientApp;
use crate::galley_cache::LayoutCache;
use crate::key_mode::InputOwner;
use crate::links::push_shown;

const TIMEOUT: Duration = Duration::from_secs(2);

type Reply = (u64, Option<Arc<MediaPreview>>);

/// Single worker, started lazily. The window only submits a job when the previous
/// answer has been drained. Until then the current card is the entire queue.
/// A slow mount cannot delay ordinary hover checks, opens or window shutdown.
struct Worker {
    jobs: Sender<(u64, String)>,
    replies: Receiver<Reply>,
    busy: bool,
}

impl Worker {
    fn spawn(files: Arc<dyn FileReader>, ctx: Context) -> Self {
        let (jobs, rx) = bounded::<(u64, String)>(1);
        let (tx, replies) = bounded(1);
        let started = std::thread::Builder::new()
            .name("witty-media".into())
            .spawn(move || {
                let mut cache = PreviewCache::default();
                for (generation, path) in rx {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        files.preview(path.as_ref(), &mut cache).ok().flatten()
                    }))
                    .unwrap_or_else(|_| {
                        tracing::warn!("media preview failed");
                        cache = PreviewCache::default();
                        None
                    });
                    if tx.send((generation, result)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        if let Err(e) = started {
            tracing::warn!(error=%e,"media worker unavailable");
        }
        Self {
            jobs,
            replies,
            busy: false,
        }
    }
}

#[derive(Default)]
pub(super) struct Media {
    worker: Option<Worker>,
    card: Option<Card>,
    held: Option<Key>,
}

struct Card {
    generation: u64,
    anchor: Rect,
    rect: Rect,
    deadline: f64,
    submitted: bool,
    path: String,
    label: String,
    enabled: bool,
    focused: bool,
    details: String,
    thumbnail: Option<TextureHandle>,
    facts: witty_preview::FileFacts,
    layouts: LayoutCache<Arc<egui::Galley>, u8>,
}

impl Media {
    pub(super) fn lose_focus(&mut self) {
        self.held = None;
        self.card = None;
    }

    fn current(&self, generation: u64) -> bool {
        self.card
            .as_ref()
            .is_some_and(|c| c.generation == generation)
    }

    pub(super) fn receive(
        &mut self,
        ctx: &Context,
        generation: u64,
        preview: Option<Arc<MediaPreview>>,
        now: f64,
    ) {
        let Some(card) = self.card.as_mut().filter(|c| c.generation == generation) else {
            return;
        };
        let Some(preview) = preview else { return };
        if preview.facts != card.facts {
            return;
        }
        card.details = card::details(&preview, SystemTime::now());
        card.layouts = LayoutCache::default();
        // A slow decoder can still give us the size and modification time.
        if now < card.deadline
            && let Some(t) = &preview.thumbnail
        {
            let [w, h] = t.size;
            if (1..=240).contains(&w) && (1..=180).contains(&h) && w * h * 4 == t.rgba.len() {
                card.thumbnail = Some(ctx.load_texture(
                    "media-thumbnail",
                    egui::ColorImage::from_rgba_unmultiplied(t.size, &t.rgba),
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
    }

    #[cfg(test)]
    pub(super) fn thumbnail_size(&self) -> Option<[usize; 2]> {
        Some(self.card.as_ref()?.thumbnail.as_ref()?.resolution())
    }

    fn poll(&mut self, ctx: &Context, path: &str, now: f64) {
        let Some(worker) = self.worker.as_mut() else {
            return;
        };
        if let Ok((generation, preview)) = worker.replies.try_recv() {
            worker.busy = false;
            self.receive(ctx, generation, preview, now);
        }
        let (Some(card), Some(worker)) = (&mut self.card, &mut self.worker) else {
            return;
        };
        if !card.submitted && now < card.deadline && !worker.busy {
            worker.busy = worker
                .jobs
                .try_send((card.generation, path.to_owned()))
                .is_ok();
            card.submitted = true;
        }
    }
}

impl ClientApp {
    pub(super) fn over_media_card(&self, pos: Pos2) -> bool {
        self.media.card.as_ref().is_some_and(|card| {
            card.generation == self.links.generation() && card.rect.contains(pos)
        })
    }

    fn activate_media(&mut self) {
        if let Some(hover) = self.links.hover().cloned() {
            self.open_link(&hover);
        }
        self.drop_link_hover();
    }

    pub(super) fn media_key(&mut self, ev: &Event) -> bool {
        let Event::Key {
            key,
            pressed,
            modifiers,
            repeat,
            ..
        } = ev
        else {
            return false;
        };
        if self.media.held == Some(*key) {
            if !pressed {
                self.media.held = None;
                return true;
            }
            if *repeat {
                return true;
            }
            self.media.held = None;
        }
        if !pressed
            || *repeat
            || !modifiers.is_none()
            || !matches!(self.input_owner(), InputOwner::Terminal(_))
            || egui::Popup::is_any_open(&self.ctx)
        {
            return false;
        }
        let Some(card) = self
            .media
            .card
            .as_mut()
            .filter(|c| c.generation == self.links.generation())
        else {
            return false;
        };
        match key {
            Key::Escape => self.drop_link_hover(),
            Key::Tab if card.enabled => card.focused = true,
            Key::Enter | Key::Space if card.enabled && card.focused => self.activate_media(),
            _ => return false,
        }
        self.media.held = Some(*key);
        true
    }

    pub(super) fn draw_media_card(&mut self, ui: &Ui) -> Option<Rect> {
        let generation = self.links.generation();
        if !self.media.current(generation) {
            self.media.card = None;
        }
        let hover = self.links.hover()?;
        let facts = hover.facts.as_ref()?;
        if !matches!(
            facts.kind,
            FileKind::Image | FileKind::Audio | FileKind::Video
        ) {
            return None;
        }
        let LinkTargetView::File { path, .. } = &hover.link.target else {
            return None;
        };
        let now = ui.input(|i| i.time);
        if self.media.card.is_none() {
            if !hover.armed {
                return None;
            }
            let pos = ui.input(|i| i.pointer.hover_pos())?;
            let cell = self.cell(hover.term, pos)?;
            let pane = self.drawn_of(hover.term)?;
            let size = vec2(self.cell_px.0 / self.ppp, self.cell_px.1 / self.ppp);
            let origin =
                pane.min + vec2(f32::from(cell.col) * size.x, f32::from(cell.row) * size.y);
            let mut shown = String::new();
            push_shown(
                &mut shown,
                &crate::home_path::shorten(path, self.profiles.home.as_deref()),
            );
            let enabled = self.refused_for_desktop(hover).is_none();
            let mut label = String::from("Open");
            if !enabled {
                label = "Desktop opening unavailable".into();
            } else if let Some(app) = &hover.app {
                label.push_str(" in ");
                push_shown(&mut label, &app.name);
            }
            self.media.card = Some(Card {
                generation,
                anchor: Rect::from_min_size(origin, size),
                rect: Rect::NOTHING,
                deadline: now + TIMEOUT.as_secs_f64(),
                submitted: false,
                path: shown,
                label,
                enabled,
                focused: false,
                details: facts.mime.clone().unwrap_or_default(),
                thumbnail: None,
                facts: facts.clone(),
                layouts: LayoutCache::default(),
            });
            self.media
                .worker
                .get_or_insert_with(|| Worker::spawn(Arc::clone(&self.files), self.ctx.clone()));
        }
        self.media.poll(&self.ctx, path, now);
        let card = self.media.card.as_mut()?;
        let clicked = card.show(ui);
        let rect = card.rect;
        if clicked {
            self.activate_media();
        }
        Some(rect)
    }
}
