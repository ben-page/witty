//! A single decoder and texture budget per window. Pixel conversion lives in `decode`,
//! sixel in `sixel`. Only an on-screen image can submit work. A stalled decoder delays
//! other pictures, never a frame or a PTY. Neither channel can queue a second picture.
mod decode;
mod sixel;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use crossbeam_channel::{Receiver, Sender, bounded};
use egui::{ColorImage, Context, TextureHandle, TextureId};
use witty_protocol::ImageSource;

const BUDGET: usize = 128 * 1024 * 1024;
type Reply = (Weak<ImageSource>, Option<ColorImage>);

struct Worker {
    submit: Sender<Arc<ImageSource>>,
    ready: Receiver<Reply>,
}

impl Worker {
    fn new(ctx: Context) -> Option<Self> {
        let (submit, jobs) = bounded::<Arc<ImageSource>>(1);
        let (done, ready) = bounded(1);
        std::thread::Builder::new()
            .name("inline-images".into())
            .spawn(move || {
                for source in jobs {
                    let decoded = std::panic::catch_unwind(|| decode::decode(&source))
                        .ok()
                        .flatten();
                    let key = Arc::downgrade(&source);
                    drop(source);
                    if done.try_send((key, decoded)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some(Self { submit, ready })
    }
}

struct Cached {
    // Keeps the allocation's address unique without retaining its payload.
    source: Weak<ImageSource>,
    texture: Option<TextureHandle>,
    bytes: usize,
    seen: u64,
}

#[derive(Default)]
pub(super) struct Graphics {
    cache: HashMap<usize, Cached>,
    bytes: usize,
    worker: Option<Worker>,
    busy: bool,
    pass: u64,
    pinned: usize,
}

impl Graphics {
    pub(super) fn begin(&mut self, ctx: &Context) {
        self.pass = self.pass.wrapping_add(1);
        self.pinned = 0;
        self.cache.retain(|_, entry| {
            if entry.source.strong_count() == 0 {
                self.bytes -= entry.bytes;
                false
            } else {
                true
            }
        });
        if self.busy
            && let Some(worker) = &self.worker
        {
            match worker.ready.try_recv() {
                Ok((key, image)) => {
                    self.busy = false;
                    self.finish(ctx, key, image);
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.busy = false;
                    self.worker = None;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {}
            }
        }
    }

    fn finish(&mut self, ctx: &Context, source: Weak<ImageSource>, image: Option<ColorImage>) {
        if source.strong_count() == 0 {
            return;
        }
        let edge = ctx.input(|i| i.max_texture_side);
        let image = image.filter(|i| i.width() <= edge && i.height() <= edge);
        let bytes = image.as_ref().map_or(0, |i| i.pixels().len() * 4);
        if !self.reserve(bytes) {
            return;
        }
        let texture = image
            .map(|image| ctx.load_texture("terminal image", image, egui::TextureOptions::LINEAR));
        self.bytes += bytes;
        self.cache.insert(
            source.as_ptr() as usize,
            Cached {
                source,
                texture,
                bytes,
                seen: self.pass.wrapping_sub(1),
            },
        );
    }

    fn reserve(&mut self, bytes: usize) -> bool {
        if self.pinned + bytes > BUDGET {
            return false;
        }
        while self.bytes + bytes > BUDGET {
            let victim = self
                .cache
                .iter()
                .filter(|(_, e)| e.seen != self.pass && e.bytes > 0)
                .min_by_key(|(_, e)| e.seen)
                .map(|(&k, _)| k);
            let Some(old) = victim.and_then(|k| self.cache.remove(&k)) else {
                return false;
            };
            self.bytes -= old.bytes;
        }
        true
    }

    fn texture(&mut self, ctx: &Context, source: &Arc<ImageSource>) -> Option<TextureId> {
        if let Some(cached) = self.cache.get_mut(&(Arc::as_ptr(source) as usize)) {
            if cached.seen != self.pass {
                self.pinned += cached.bytes;
                cached.seen = self.pass;
            }
            return cached.texture.as_ref().map(TextureHandle::id);
        }
        if self.busy || self.pinned + (source.width * source.height * 4) as usize > BUDGET {
            return None;
        }
        if self.worker.is_none() {
            self.worker = Worker::new(ctx.clone());
        }
        if let Some(worker) = &self.worker {
            self.busy = worker.submit.try_send(Arc::clone(source)).is_ok();
        }
        None
    }

    pub(super) fn paint(
        &mut self,
        layer: &witty_render::ImageLayer,
        painter: &egui::Painter,
        origin: egui::Pos2,
        cell_px: (f32, f32),
    ) {
        layer.paint(painter, origin, cell_px, |s| self.texture(painter.ctx(), s));
    }
}
