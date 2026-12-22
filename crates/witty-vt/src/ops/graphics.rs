//! Retained, encoded images. Terminal geometry and replies cannot depend on a window decoding a source.

mod iterm;
mod kitty;
pub(super) mod motion;
mod placeholders;
#[cfg(test)]
mod pressure;
mod sixel;
pub(crate) use iterm::iterm;
pub(crate) use sixel::{end_sixel, sixel_byte, start_sixel};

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

/// An immutable source. A replacement always has a fresh generation.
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
    /// A zlib layer wraps the raw pixels.
    pub compressed: bool,
    /// Transport-decoded source bytes.
    pub data: Arc<[u8]>,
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
    /// Visible placements in creation order.
    pub placements: Vec<ImagePlacement>,
}

#[derive(Debug)]
struct Placed {
    destination: Option<Point>,
    at: Position,
    number: u32,
    rect: ImagePlacement,
}

#[derive(Debug, Default)]
pub(crate) struct Graphics {
    generation: u64,
    sources: HashMap<u64, ImageSource>,
    named: HashMap<(ScreenKind, u32), u64>,
    virtuals: BTreeMap<(u64, u32), ImagePlacement>,
    placements: Vec<Placed>,
    pending: Option<kitty::Transfer>,
    iterm: Option<iterm::Transfer>,
    sixel: Option<(bool, Vec<u8>)>,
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
            + self.sixel.as_ref().map_or(0, |(_, data)| data.len())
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
            if seen.insert(src.id) {
                snapshot.sources.push(src.clone());
            }
            if let Ok(row) = i32::try_from(top) {
                snapshot.placements.push(ImagePlacement {
                    row,
                    col: i32::from(point.col),
                    ..p.rect
                });
            }
        }
        placeholders::visible(state, &mut snapshot, &mut seen);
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
        let mut used: HashSet<_> = self.named.values().copied().collect();
        used.extend(self.placements.iter().map(|p| p.rect.source));
        self.virtuals.retain(|(id, _), _| used.contains(id));
        self.sources.retain(|id, s| {
            if used.contains(id) {
                true
            } else {
                self.bytes -= s.data.len();
                false
            }
        });
    }

    fn remove(&mut self, id: u64) {
        self.named.retain(|_, value| *value != id);
        self.virtuals.retain(|(src, _), _| *src != id);
        self.placements.retain(|p| p.rect.source != id);
        if let Some(source) = self.sources.remove(&id) {
            self.bytes -= source.data.len();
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
    let old = g.named.get(&key).copied();
    if g.placements.len() + g.virtuals.len() >= MAX_PLACEMENTS
        || g.sources.len() >= MAX_SOURCES
        || source
            .as_ref()
            .is_some_and(|s| g.retained_bytes() + s.data.len() > MAX_TOTAL)
    {
        g.collect(screens);
    }
    if placement.is_some() && g.placements.len() + g.virtuals.len() >= MAX_PLACEMENTS {
        return Err(TOO_BIG);
    }
    let id = if let Some(mut src) = source.take() {
        let replaced = old
            .and_then(|id| g.sources.get(&id))
            .map_or(0, |s| s.data.len());
        if src.data.len() > MAX_SOURCE
            || g.retained_bytes() - replaced + src.data.len() > MAX_TOTAL
            || (old.is_none() && g.sources.len() >= MAX_SOURCES)
        {
            return Err(TOO_BIG);
        }
        let id = g.generation.checked_add(1).ok_or(TOO_BIG)?;
        if let Some(previous) = old {
            g.remove(previous);
        }
        g.generation = id;
        src.id = id;
        g.bytes += src.data.len();
        g.sources.insert(id, src);
        if number != 0 {
            g.named.insert(key, id);
        }
        id
    } else {
        old.ok_or("ENOENT:no such image")?
    };
    if let Some((number, mut rect)) = placement {
        if number != 0 {
            g.placements
                .retain(|p| p.rect.source != id || p.number != number);
        }
        rect.source = id;
        g.placements.push(Placed {
            at,
            number,
            rect,
            destination: None,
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

/// XTSMGRAPHICS reads: report the current grid clipped to the supported raster size.
pub(crate) fn report(ctx: &mut Ctx<'_>, item: u16, action: u16) {
    let value = match (item, action) {
        (1, 1 | 4) => "0;256".to_owned(),
        (2, 1) => {
            let Some((w, h)) = ctx.state.text_pixels() else {
                return;
            };
            format!("0;{};{}", w.min(MAX_EDGE), h.min(MAX_EDGE))
        }
        (2, 4) => format!("0;{MAX_EDGE};{MAX_EDGE}"),
        (1 | 2, _) => "2".to_owned(),
        _ => "1".to_owned(),
    };
    ctx.reply(
        crate::ReplyKind::TextAreaSize,
        format!("\x1b[?{item};{value}S").as_bytes(),
    );
}

/// The alternate screen's sources are private to its session.
pub(super) fn clear_alternate(ctx: &mut Ctx<'_>) {
    let g = &mut ctx.state.graphics;
    g.named
        .retain(|(kind, _), _| *kind != ScreenKind::Alternate);
    g.placements
        .retain(|p| p.at.screen() != ScreenKind::Alternate);
    g.collect(&ctx.state.screens);
}

/// Erasing any part of a placement removes it. Bounds are inclusive in screen order.
pub(super) fn erase(ctx: &mut Ctx<'_>, region: impl FnOnce(u16, u16) -> ((u16, u16), (u16, u16))) {
    let cursor = ctx.state.screens.active().cursor;
    let (first, last) = region(cursor.row(), cursor.col());
    erase_region(ctx.state, first, last);
}

pub(super) fn erase_region(
    state: &mut crate::state::State,
    (first, left): (u16, u16),
    (last, right): (u16, u16),
) {
    let g = &mut state.graphics;
    let before = g.placements.len();
    if before == 0 {
        return;
    }
    let screens = &state.screens;
    let (first, last) = (i64::from(first), i64::from(last));
    g.placements.retain(|p| {
        let Some(at) = screens.locate(p.at) else {
            return true;
        };
        let top = at.row.max(first);
        let bottom = (at.row + i64::from(p.rect.rows) - 1).min(last);
        if top > bottom {
            return true;
        }
        let end = at.col.saturating_add(p.rect.cols - 1);
        let first_misses = top == first && end < left;
        let last_misses = bottom == last && at.col > right;
        if top == bottom {
            first_misses || last_misses
        } else {
            top + 1 == bottom && first_misses && last_misses
        }
    });
    if before != g.placements.len() {
        g.collect(screens);
        state.screens.active_mut().grid.mark_all();
    }
}
