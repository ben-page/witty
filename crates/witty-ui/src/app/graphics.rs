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
use witty_protocol::{ImageFormat, ImageSource};

const BUDGET: usize = 128 * 1024 * 1024;
type ImagePalette = [witty_config::Rgb; 256];
type Job = (Arc<ImageSource>, Option<Box<ImagePalette>>);
type Reply = (
    Weak<ImageSource>,
    Option<ColorImage>,
    Option<Box<ImagePalette>>,
);

struct Worker {
    submit: Sender<Job>,
    ready: Receiver<Reply>,
}

impl Worker {
    fn new(ctx: Context) -> Option<Self> {
        let (submit, jobs) = bounded::<Job>(1);
        let (done, ready) = bounded(1);
        std::thread::Builder::new()
            .name("inline-images".into())
            .spawn(move || {
                for (source, palette) in jobs {
                    let decoded = std::panic::catch_unwind(|| {
                        decode::with_palette(&source, palette.as_deref())
                    })
                    .ok()
                    .flatten();
                    let key = Arc::downgrade(&source);
                    drop(source);
                    if done.try_send((key, decoded, palette)).is_err() {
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
    palette: Option<Box<ImagePalette>>,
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

/// Resolve indexed colors lazily. Ordinary text, RGB pictures and hidden placements
/// do not need a table. The cache retains only the palette used for each indexed source.
#[derive(Clone, Copy)]
pub(in crate::app) struct ImageView<'a> {
    pub(in crate::app) view: &'a crate::term_view::TermView,
    pub(in crate::app) scheme: &'a witty_config::ColorScheme,
    pub(in crate::app) chrome: &'a crate::chrome::ChromeColors,
}

impl ImageView<'_> {
    fn palette(&self) -> ImagePalette {
        let (hover, _) = crate::chrome::link_colors(self.chrome, self.scheme.background);
        self.view.grid.image_palette(self.scheme, hover)
    }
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
                Ok((key, image, palette)) => {
                    self.busy = false;
                    self.finish(ctx, key, image, palette);
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.busy = false;
                    self.worker = None;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {}
            }
        }
    }

    fn finish(
        &mut self,
        ctx: &Context,
        source: Weak<ImageSource>,
        image: Option<ColorImage>,
        palette: Option<Box<ImagePalette>>,
    ) {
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
                palette,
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

    fn texture(
        &mut self,
        ctx: &Context,
        source: &Arc<ImageSource>,
        palette: Option<&ImagePalette>,
    ) -> Option<TextureId> {
        let key = Arc::as_ptr(source) as usize;
        if self
            .cache
            .get(&key)
            .is_some_and(|entry| entry.palette.as_deref() != palette)
            && let Some(old) = self.cache.remove(&key)
        {
            self.bytes -= old.bytes;
            if old.seen == self.pass {
                self.pinned -= old.bytes;
            }
        }
        if let Some(cached) = self.cache.get_mut(&key) {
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
            self.busy = worker
                .submit
                .try_send((Arc::clone(source), palette.copied().map(Box::new)))
                .is_ok();
        }
        None
    }

    pub(super) fn paint(
        &mut self,
        images: Option<ImageView<'_>>,
        painter: &egui::Painter,
        key: witty_render::ViewKey,
        grid: egui::Rect,
        origin: egui::Pos2,
        cell_px: (f32, f32),
    ) {
        let layer = images.as_ref().and_then(|v| v.view.images.as_deref());
        let palette = std::cell::OnceCell::new();
        witty_render::TermCallback { key }.enqueue(painter, grid, layer, origin, cell_px, |s| {
            let colors = if matches!(s.format, ImageFormat::Indexed | ImageFormat::IndexedAlpha) {
                let view = images.as_ref()?;
                Some(palette.get_or_init(|| view.palette()))
            } else {
                None
            };
            self.texture(painter.ctx(), s, colors)
        });
    }
}
