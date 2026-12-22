//! Retained, encoded images. Terminal geometry and replies cannot depend on a window decoding a source.

mod animation;
pub use animation::{FrameOp, FrameSource, ImageAnimation, ImageFrame};
mod iterm;
mod mask;
pub(super) use mask::{erase, erase_region};
mod kitty;
pub(super) mod motion;
mod placeholders;
#[cfg(test)]
mod pressure;
mod quota;
mod relative;
mod sixel;
pub(crate) use iterm::iterm;
pub(crate) use sixel::{end_sixel, report, sixel_byte, start_sixel};

use super::Ctx;
use crate::{Point, Position, ScreenKind, state::Screens};
pub(crate) use kitty::kitty;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

const MAX_SOURCE: usize = 16 * 1024 * 1024;
const MAX_TOTAL: usize = 32 * 1024 * 1024;
const MAX_EDGE: u32 = 4096;
const MAX_SOURCES: usize = 4096;
const MAX_PLACEMENTS: usize = 16384;
const INVALID: &str = "EINVAL:invalid image";
const TOO_BIG: &str = "E2BIG:image limit exceeded";

/// Format of the source awaiting decoding by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    /// A palette index per pixel, resolved against the window's current scheme.
    Indexed,
    /// A palette index and an alpha byte per pixel.
    IndexedAlpha,
    /// Packed eight-bit RGB.
    Rgb,
    /// Packed eight-bit RGBA.
    Rgba,
    /// PNG file.
    Png,
    /// JPEG file.
    Jpeg,
    /// Sixel DCS body.
    Sixel,
    /// Sixel DCS body with opaque black background.
    SixelOpaque,
}

/// Immutable root pixels. A new upload changes the generation, frame edits change the animation revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageSource {
    /// Generation unique within this terminal.
    pub id: u64,
    /// Pixel width.
    pub width: u32,
    /// Pixel height.
    pub height: u32,
    /// Encoding.
    pub format: ImageFormat,
    /// A zlib layer wraps the source. For compressed PNG only, the declared
    /// uncompressed length is stored as four big-endian bytes before the stream.
    pub compressed: bool,
    /// Transport-decoded source bytes.
    pub data: Arc<[u8]>,
    /// Optional composition history and playback controls shared with this snapshot.
    pub animation: Option<Arc<ImageAnimation>>,
}

/// One image positioned relative to the viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImagePlacement {
    /// Generation of the source.
    pub source: u64,
    /// Top viewport row, negative when partially above the viewport.
    pub row: i32,
    /// Left viewport column.
    pub col: i32,
    /// Destination width in cells.
    pub cols: u16,
    /// Destination height in cells.
    pub rows: u16,
    /// Stacking order.
    pub z: i32,
    /// Source rectangle in pixels (left, top, width, height).
    pub crop: Option<[u32; 4]>,
    /// Pixel inset in the first cell.
    pub offset: [u16; 2],
    /// Exact destination in physical pixels for native or pixel-sized placements.
    pub dest_px: Option<[u32; 2]>,
}

/// All visible placements and each of their sources once.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImageSnapshot {
    /// Source bytes shared with the terminal.
    pub sources: Vec<ImageSource>,
    /// Back-to-front by z-index and then Kitty image ID.
    pub placements: Vec<ImagePlacement>,
}

#[derive(Debug)]
struct Placed {
    destination: Option<Point>,
    mask: mask::Mask,
    at: Position,
    number: u64,
    rect: ImagePlacement,
}

#[derive(Debug, Default)]
pub(crate) struct Graphics {
    generation: u64,
    assigned: u32,
    anonymous: u64,
    numbers: HashMap<u64, u32>,
    sources: HashMap<u64, ImageSource>,
    named: HashMap<(ScreenKind, u32), u64>,
    virtuals: BTreeMap<(u64, u64), ImagePlacement>,
    placements: Vec<Placed>,
    relative: Vec<relative::Relative>,
    scratch: relative::Origins,
    pending: Option<kitty::Transfer>,
    iterm: Option<iterm::Transfer>,
    sixel: Option<sixel::Transfer>,
    sixel_settings: sixel::Settings,
    sixel_palette: sixel::Palette,
    bytes: usize,
}

impl Graphics {
    pub(super) fn has_placements(&self) -> bool {
        !self.placements.is_empty()
    }

    pub(crate) fn cancel_kitty(&mut self) {
        self.pending = None;
    }

    fn retained_bytes(&self) -> usize {
        self.bytes
            + self
                .sixel
                .as_ref()
                .map_or(0, |transfer| transfer.data.len())
            + self.iterm.as_ref().map_or(0, iterm::Transfer::len)
            + self.pending.as_ref().map_or(0, |p| p.data.len())
    }
    pub(crate) fn reset(&mut self) {
        *self = Self {
            generation: self.generation,
            ..Self::default()
        };
    }

    pub(crate) fn visible(&self, state: &crate::state::State, offset: usize) -> ImageSnapshot {
        let screens = &state.screens;
        let mut snapshot = ImageSnapshot::default();
        let mut seen = HashSet::new();
        let height = i64::from(screens.active().grid.size().rows());
        let scroll = i64::try_from(offset).unwrap_or(i64::MAX);
        for p in &self.placements {
            let Some((point, false)) = screens.locate_past(p.at) else {
                continue;
            };
            let top = point.row.saturating_add(scroll);
            if top >= height || top <= -i64::from(p.rect.rows) {
                continue;
            }
            let Some(src) = self.sources.get(&p.rect.source) else {
                continue;
            };
            if let Ok(row) = i32::try_from(top) {
                p.mask.visible(
                    ImagePlacement {
                        row,
                        col: point.col.into(),
                        ..p.rect
                    },
                    src,
                    state,
                    &mut snapshot,
                    &mut seen,
                );
            }
        }
        let origins = self.origins(state, scroll, true);
        for p in &self.relative {
            let Some([x, y]) = p.position(&origins) else {
                continue;
            };
            if y >= height
                || y <= -i64::from(p.rect.rows)
                || x >= i64::from(screens.active().grid.size().cols())
                || x <= -i64::from(p.rect.cols)
            {
                continue;
            }
            let Some(src) = self.sources.get(&p.rect.source) else {
                continue;
            };
            let (Ok(col), Ok(row)) = (i32::try_from(x), i32::try_from(y)) else {
                continue;
            };
            p.mask.visible(
                ImagePlacement { row, col, ..p.rect },
                src,
                state,
                &mut snapshot,
                &mut seen,
            );
        }
        placeholders::visible(state, &mut snapshot, &mut seen);
        if snapshot.placements.len() > 1 {
            let clients: HashMap<_, _> = self
                .named
                .iter()
                .map(|(&(_, client), &id)| (id, client))
                .collect();
            snapshot
                .placements
                .sort_by_key(|p| (p.z, clients.get(&p.source).copied().unwrap_or(0)));
        }
        snapshot
    }

    /// Chunk limits apply before install can reclaim expired images. When a full-size transfer
    /// might no longer fit, collect once at its header, never on each chunk or sixel byte.
    fn prepare_transfer(&mut self, screens: &Screens) {
        if self.sources.len() > self.named.len() && self.retained_bytes() > MAX_TOTAL - MAX_SOURCE {
            self.collect(screens);
        }
    }

    /// Discard expired anchors and release unnamed sources after their last placement.
    pub(super) fn collect(&mut self, screens: &Screens) {
        self.placements
            .retain(|p| screens.get(p.at.screen()).grid.locate(p.at.at()).is_some());
        self.virtuals
            .retain(|(id, _), _| self.sources.contains_key(id));
        self.prune(&[]);
        let mut used: HashSet<_> = self.named.values().copied().collect();
        used.extend(self.placements.iter().map(|p| p.rect.source));
        used.extend(self.relative.iter().map(|p| p.rect.source));
        self.virtuals.retain(|(id, _), _| used.contains(id));
        self.numbers.retain(|id, _| used.contains(id));
        self.sources.retain(|id, s| {
            if used.contains(id) {
                true
            } else {
                self.bytes -= s.charge();
                false
            }
        });
    }

    fn remove(&mut self, id: u64) {
        self.named.retain(|_, value| *value != id);
        self.numbers.remove(&id);
        self.virtuals.retain(|(src, _), _| *src != id);
        self.placements.retain(|p| p.rect.source != id);
        self.relative.retain(|p| p.rect.source != id);
        if let Some(source) = self.sources.remove(&id) {
            self.bytes -= source.charge();
        }
    }
}

/// Install a new source, reuse an existing one, or both install and display atomically.
fn install(
    ctx: &mut Ctx<'_>,
    number: u32,
    mut source: Option<ImageSource>,
    placement: Option<(u32, ImagePlacement)>,
    advance: bool,
) -> Result<(), &'static str> {
    let screens = &ctx.state.screens;
    let key = (screens.kind(), number);
    let cursor = screens.active().cursor;
    let at = screens
        .position_at(Point {
            row: cursor.row().into(),
            col: cursor.col(),
        })
        .ok_or(INVALID)?;
    let g = &mut ctx.state.graphics;
    if g.count() >= MAX_PLACEMENTS
        || g.sources.len() >= MAX_SOURCES
        || source
            .as_ref()
            .is_some_and(|s| g.retained_bytes() + s.charge() > MAX_TOTAL)
    {
        g.collect(screens);
    }
    let old = g.named.get(&key).copied();
    if let Some((pid, _)) = placement
        && !g.room_for_placement(old, pid, source.is_some())
    {
        return Err(TOO_BIG);
    }
    let id = if let Some(mut src) = source.take() {
        let id = g.generation.checked_add(1).ok_or(TOO_BIG)?;
        g.retire_for_source(screens.kind(), old, src.charge())?;
        if old.is_some() && !g.relative.is_empty() {
            g.collect(screens);
        }
        g.generation = id;
        src.id = id;
        g.bytes += src.charge();
        g.sources.insert(id, src);
        if number != 0 {
            g.named.insert(key, id);
        }
        id
    } else {
        old.ok_or("ENOENT:no such image")?
    };
    if let Some((number, mut rect)) = placement {
        let number = g.placement_key(id, number);
        rect.source = id;
        g.placements.push(Placed {
            at,
            number,
            rect,
            destination: None,
            mask: mask::Mask::default(),
        });
        if advance {
            for _ in 1..rect.rows {
                motion::linefeed(ctx);
            }
            let screen = ctx.screen();
            let col = cursor
                .col()
                .saturating_add(rect.cols)
                .min(screen.grid.size().cols() - 1);
            screen.cursor.move_to_col(col);
        }
    }
    if old.is_some() || placement.is_some() {
        ctx.screen().grid.mark_all();
    }
    Ok(())
}

fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return None;
    }
    let width = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
    Some((width, height))
}

/// The alternate screen's sources are private to its session.
pub(super) fn clear_alternate(ctx: &mut Ctx<'_>) {
    let g = &mut ctx.state.graphics;
    let ids: HashSet<_> = g
        .named
        .iter()
        .filter(|((kind, _), _)| *kind == ScreenKind::Alternate)
        .map(|(_, &id)| id)
        .collect();
    g.virtuals.retain(|(id, _), _| !ids.contains(id));
    g.named
        .retain(|(kind, _), _| *kind != ScreenKind::Alternate);
    g.placements
        .retain(|p| p.at.screen() != ScreenKind::Alternate);
    g.collect(&ctx.state.screens);
}
