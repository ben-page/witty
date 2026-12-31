//! A single decoder and texture budget per window. Pixel conversion lives in `decode`,
//! sixel in `sixel`, timeline logic in `playback` and worker compositing in `compose`.
//! `snapshot` takes one picture out for the side preview or the clipboard.
//! Only an on-screen image can submit work. A stalled decoder delays
//! other pictures, never a frame or a PTY. Neither channel can queue a second picture.
mod compose;
mod decode;
mod playback;
mod sixel;
mod snapshot;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded};
use egui::{ColorImage, Context, TextureHandle, TextureId};
pub(super) use snapshot::Snapshot;
use witty_protocol::ImageSource;

const BUDGET: usize = 128 * 1024 * 1024;
type ImagePalette = [witty_config::Rgb; 256];
// Ceiling of one second divided by 30. Only animation changes share this
// deadline. An unchanged grid or a static picture needs no periodic wakeup.
const FRAME_INTERVAL: Duration = Duration::from_nanos(33_333_334);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Key {
    Still(usize),
    // The source generation is local to a terminal. Weak layer identity
    // remains stable across edits to the same animation.
    Moving(usize, u64),
}

impl Key {
    fn still(source: &Arc<ImageSource>) -> Self {
        Self::Still(Arc::as_ptr(source) as usize)
    }
}

#[derive(Default)]
struct Player {
    owner: Weak<()>,
    latest: Weak<ImageSource>,
    clock: playback::Playback,
    sample: playback::Sample,
    indexed: bool,
    seen: u64,
}

#[derive(Clone, Copy)]
struct Target {
    key: Key,
    node: u16,
    indexed: bool,
}

struct Pending {
    key: Key,
    source: Weak<ImageSource>,
    node: u16,
    palette: Option<Box<ImagePalette>>,
}

impl Pending {
    fn new(key: Key, source: &Arc<ImageSource>, node: u16, palette: Option<&ImagePalette>) -> Self {
        Self {
            key,
            source: Arc::downgrade(source),
            node,
            palette: palette.copied().map(Box::new),
        }
    }
}

type Job = (Arc<ImageSource>, Pending);
type Reply = (Pending, Option<ColorImage>);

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
                for (source, request) in jobs {
                    let decoded = std::panic::catch_unwind(|| {
                        let palette = request.palette.as_deref();
                        match request.key {
                            Key::Still(_) => decode::with_palette(&source, palette),
                            Key::Moving(..) => compose::compose(&source, request.node, palette),
                        }
                    })
                    .ok()
                    .flatten();
                    drop(source);
                    if done.try_send((request, decoded)).is_err() {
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
    node: u16,
    bytes: usize,
    seen: u64,
}

#[derive(Default)]
pub(super) struct Graphics {
    cache: HashMap<Key, Cached>,
    players: HashMap<Key, Player>,
    previous: Option<Key>,
    pending: Option<Pending>,
    now: Duration,
    next_upload: Duration,
    bytes: usize,
    worker: Option<Worker>,
    busy: bool,
    disabled: bool,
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
        self.now = ctx.input(|input| Duration::try_from_secs_f64(input.time).unwrap_or_default());
        self.players.retain(|_, p| {
            p.owner.strong_count() > 0 && (p.seen == self.pass || p.latest.strong_count() > 0)
        });
        self.pass = self.pass.wrapping_add(1);
        self.pinned = 0;
        self.cache.retain(|key, entry| {
            let live = match key {
                Key::Still(_) => entry.source.strong_count() != 0,
                Key::Moving(..) => self.players.contains_key(key),
            };
            if !live {
                self.bytes -= entry.bytes;
            }
            live
        });
        if self.busy
            && let Some(worker) = &self.worker
        {
            match worker.ready.try_recv() {
                Ok((request, image)) => {
                    self.busy = false;
                    self.finish(ctx, request, image);
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.busy = false;
                    self.worker = None;
                    self.disabled = true;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {}
            }
        }
        if !self.busy
            && let Some(request) = self.pending.take()
            && !self.disabled
            && (matches!(request.key, Key::Still(_)) || self.players.contains_key(&request.key))
            && let Some(source) = request.source.upgrade()
        {
            if self.worker.is_none() {
                self.worker = Worker::new(ctx.clone());
                self.disabled = self.worker.is_none();
            }
            if let Some(worker) = &self.worker {
                self.previous = Some(request.key);
                self.busy = worker.submit.try_send((source, request)).is_ok();
                self.disabled = !self.busy;
            }
        }
    }

    fn finish(&mut self, ctx: &Context, request: Pending, image: Option<ColorImage>) {
        let Pending {
            key,
            source,
            node,
            palette,
        } = request;
        if source.strong_count() == 0
            || matches!(key, Key::Moving(..)) && !self.players.contains_key(&key)
        {
            return;
        }
        let edge = ctx.input(|i| i.max_texture_side);
        let image = image.filter(|i| i.width() <= edge && i.height() <= edge);
        if image.is_none()
            && matches!(key, Key::Moving(..))
            && let Some(old) = self.cache.get_mut(&key)
        {
            // Hold the last good image and suppress retries of the same failed frame.
            old.node = node;
            old.palette = palette;
            old.source = source;
            return;
        }
        let bytes = image.as_ref().map_or(0, |i| i.pixels().len() * 4);
        let old = self.cache.remove(&key);
        if let Some(old) = &old {
            self.bytes -= old.bytes;
        }
        if !self.reserve(bytes) {
            return;
        }
        let texture = image.map(|pixels| {
            if let Key::Moving(..) = key {
                self.next_upload = self.now.saturating_add(FRAME_INTERVAL);
            }
            let options = egui::TextureOptions::LINEAR;
            if let Some(mut texture) = old.and_then(|entry| entry.texture) {
                texture.set(pixels, options);
                texture
            } else {
                ctx.load_texture("terminal image", pixels, options)
            }
        });
        self.bytes += bytes;
        self.cache.insert(
            key,
            Cached {
                source,
                palette,
                node,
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

    fn target(
        &mut self,
        ctx: &Context,
        source: &Arc<ImageSource>,
        owner: Option<Weak<()>>,
    ) -> Option<Target> {
        let Some(animation) = source.animation.as_ref() else {
            return Some(Target {
                key: Key::still(source),
                node: 0,
                indexed: compose::uses_palette(source),
            });
        };
        let owner = owner?;
        let key = Key::Moving(owner.as_ptr() as usize, source.id);
        let player = self.players.entry(key).or_default();
        if player.latest.as_ptr() != Arc::as_ptr(source) {
            player.owner = owner;
            player.latest = Arc::downgrade(source);
            player.indexed = compose::uses_palette(source);
            player.sample = player.clock.sample(animation, self.now);
        } else if player.seen != self.pass
            && player.sample.wake.is_some_and(|wake| wake <= self.now)
        {
            player.sample = player.clock.sample(animation, self.now);
        }
        if player.seen != self.pass
            && !self.disabled
            && let Some(wake) = player.sample.wake
        {
            ctx.request_repaint_after(wake.saturating_sub(self.now).max(FRAME_INTERVAL));
        }
        player.seen = self.pass;
        Some(Target {
            key,
            node: player.sample.node?,
            indexed: player.indexed,
        })
    }

    // Rotate the start of the total order after each dispatch. Collect just
    // one candidate from the visible placements, regardless of paint order.
    fn preferred(&self, key: Key) -> bool {
        let rank = |candidate| {
            (
                self.previous.is_some_and(|prev| candidate <= prev),
                candidate,
            )
        };
        self.pending
            .as_ref()
            .is_none_or(|other| rank(key) < rank(other.key))
    }

    fn texture(
        &mut self,
        ctx: &Context,
        source: &Arc<ImageSource>,
        target: Target,
        palette: Option<&ImagePalette>,
    ) -> Option<TextureId> {
        let Target { key, node, .. } = target;
        let mut previous = None;
        let mut held = 0;
        if let Some(cached) = self.cache.get_mut(&key) {
            if cached.seen != self.pass {
                self.pinned += cached.bytes;
                cached.seen = self.pass;
            }
            held = cached.bytes;
            previous = cached.texture.as_ref().map(TextureHandle::id);
            if cached.source.as_ptr() == Arc::as_ptr(source)
                && cached.node == node
                && cached.palette.as_deref() == palette
            {
                return previous;
            }
        }
        if self.disabled || self.busy || !self.preferred(key) {
            return previous;
        }
        if matches!(key, Key::Moving(..)) && self.now < self.next_upload {
            ctx.request_repaint_after(self.next_upload.saturating_sub(self.now));
            return previous;
        }
        if self.pinned - held + (source.width * source.height * 4) as usize <= BUDGET {
            if self.pending.is_none() {
                ctx.request_repaint();
            }
            self.pending = Some(Pending::new(key, source, node, palette));
        }
        previous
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
            let owner = s
                .animation
                .as_ref()
                .and_then(|_| layer.map(witty_render::ImageLayer::identity));
            let target = self.target(painter.ctx(), s, owner)?;
            let colors = if target.indexed {
                let view = images.as_ref()?;
                Some(palette.get_or_init(|| view.palette()))
            } else {
                None
            };
            self.texture(painter.ctx(), s, target, colors)
        });
    }
}
