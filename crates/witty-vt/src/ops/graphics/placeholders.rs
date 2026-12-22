//! Kitty virtual placements are templates. A viewport's placeholder cells select rectangular
//! pieces of them. Erasing, overwriting and reflowing those cells moves or removes the image.

use std::collections::HashSet;

use super::{Graphics, ImagePlacement, ImageSnapshot, MAX_PLACEMENTS};
use crate::{Color, Row, state::State};

/// Index is the protocol value. Numeric code points from the Unicode 6.0 subset specified by
/// <https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders> (rowcolumn-diacritics.txt).
const MARKS: [u32; 297] = [
    0x305, 0x30d, 0x30e, 0x310, 0x312, 0x33d, 0x33e, 0x33f, 0x346, 0x34a, 0x34b, 0x34c, 0x350,
    0x351, 0x352, 0x357, 0x35b, 0x363, 0x364, 0x365, 0x366, 0x367, 0x368, 0x369, 0x36a, 0x36b,
    0x36c, 0x36d, 0x36e, 0x36f, 0x483, 0x484, 0x485, 0x486, 0x487, 0x592, 0x593, 0x594, 0x595,
    0x597, 0x598, 0x599, 0x59c, 0x59d, 0x59e, 0x59f, 0x5a0, 0x5a1, 0x5a8, 0x5a9, 0x5ab, 0x5ac,
    0x5af, 0x5c4, 0x610, 0x611, 0x612, 0x613, 0x614, 0x615, 0x616, 0x617, 0x657, 0x658, 0x659,
    0x65a, 0x65b, 0x65d, 0x65e, 0x6d6, 0x6d7, 0x6d8, 0x6d9, 0x6da, 0x6db, 0x6dc, 0x6df, 0x6e0,
    0x6e1, 0x6e2, 0x6e4, 0x6e7, 0x6e8, 0x6eb, 0x6ec, 0x730, 0x732, 0x733, 0x735, 0x736, 0x73a,
    0x73d, 0x73f, 0x740, 0x741, 0x743, 0x745, 0x747, 0x749, 0x74a, 0x7eb, 0x7ec, 0x7ed, 0x7ee,
    0x7ef, 0x7f0, 0x7f1, 0x7f3, 0x816, 0x817, 0x818, 0x819, 0x81b, 0x81c, 0x81d, 0x81e, 0x81f,
    0x820, 0x821, 0x822, 0x823, 0x825, 0x826, 0x827, 0x829, 0x82a, 0x82b, 0x82c, 0x82d, 0x951,
    0x953, 0x954, 0xf82, 0xf83, 0xf86, 0xf87, 0x135d, 0x135e, 0x135f, 0x17dd, 0x193a, 0x1a17,
    0x1a75, 0x1a76, 0x1a77, 0x1a78, 0x1a79, 0x1a7a, 0x1a7b, 0x1a7c, 0x1b6b, 0x1b6d, 0x1b6e, 0x1b6f,
    0x1b70, 0x1b71, 0x1b72, 0x1b73, 0x1cd0, 0x1cd1, 0x1cd2, 0x1cda, 0x1cdb, 0x1ce0, 0x1dc0, 0x1dc1,
    0x1dc3, 0x1dc4, 0x1dc5, 0x1dc6, 0x1dc7, 0x1dc8, 0x1dc9, 0x1dcb, 0x1dcc, 0x1dd1, 0x1dd2, 0x1dd3,
    0x1dd4, 0x1dd5, 0x1dd6, 0x1dd7, 0x1dd8, 0x1dd9, 0x1dda, 0x1ddb, 0x1ddc, 0x1ddd, 0x1dde, 0x1ddf,
    0x1de0, 0x1de1, 0x1de2, 0x1de3, 0x1de4, 0x1de5, 0x1de6, 0x1dfe, 0x20d0, 0x20d1, 0x20d4, 0x20d5,
    0x20d6, 0x20d7, 0x20db, 0x20dc, 0x20e1, 0x20e7, 0x20e9, 0x20f0, 0x2cef, 0x2cf0, 0x2cf1, 0x2de0,
    0x2de1, 0x2de2, 0x2de3, 0x2de4, 0x2de5, 0x2de6, 0x2de7, 0x2de8, 0x2de9, 0x2dea, 0x2deb, 0x2dec,
    0x2ded, 0x2dee, 0x2def, 0x2df0, 0x2df1, 0x2df2, 0x2df3, 0x2df4, 0x2df5, 0x2df6, 0x2df7, 0x2df8,
    0x2df9, 0x2dfa, 0x2dfb, 0x2dfc, 0x2dfd, 0x2dfe, 0x2dff, 0xa66f, 0xa67c, 0xa67d, 0xa6f0, 0xa6f1,
    0xa8e0, 0xa8e1, 0xa8e2, 0xa8e3, 0xa8e4, 0xa8e5, 0xa8e6, 0xa8e7, 0xa8e8, 0xa8e9, 0xa8ea, 0xa8eb,
    0xa8ec, 0xa8ed, 0xa8ee, 0xa8ef, 0xa8f0, 0xa8f1, 0xaab0, 0xaab2, 0xaab3, 0xaab7, 0xaab8, 0xaabe,
    0xaabf, 0xaac1, 0xfe20, 0xfe21, 0xfe22, 0xfe23, 0xfe24, 0xfe25, 0xfe26, 0x10a0f, 0x10a38,
    0x1d185, 0x1d186, 0x1d187, 0x1d188, 0x1d189, 0x1d1aa, 0x1d1ab, 0x1d1ac, 0x1d1ad, 0x1d242,
    0x1d243, 0x1d244,
];

fn color(c: Color) -> u32 {
    match c {
        Color::Default => 0,
        Color::Indexed(n) => u32::from(n),
        Color::Rgb(r, g, b) => u32::from_be_bytes([0, r, g, b]),
    }
}

#[derive(Clone, Copy)]
struct Tile {
    foreground: Color,
    underline: Color,
    row: u16,
    col: u16,
    byte: u8,
}

impl Tile {
    fn read(state: &State, line: &Row, col: usize, left: Option<Self>) -> Option<Self> {
        let cell = line.cells()[col];
        if cell.ch() != '\u{10eeee}' {
            return None;
        }
        let style = state.styles.get(cell.style());
        let foreground = style.fg;
        let underline = style.underline_color;
        let left = left.filter(|p| p.foreground == foreground && p.underline == underline);
        let mut marks = line
            .zero_width(col)
            .chars()
            .filter_map(|ch| u16::try_from(MARKS.binary_search(&u32::from(ch)).ok()?).ok());
        let row = marks
            .next()
            .or_else(|| left.map(|p| p.row))
            .unwrap_or_default();
        let left = left.filter(|p| p.row == row);
        let col = marks
            .next()
            .or_else(|| left.and_then(|p| p.col.checked_add(1)))
            .unwrap_or_default();
        let left = left.filter(|p| p.col.checked_add(1) == Some(col));
        let byte = if let Some(n) = marks.next() {
            u8::try_from(n).ok()?
        } else {
            left.map_or(0, |p| p.byte)
        };
        Some(Self {
            foreground,
            underline,
            row,
            col,
            byte,
        })
    }

    fn prototype(self, state: &State, g: &Graphics) -> Option<((u64, u64), ImagePlacement)> {
        let number = color(self.foreground) | (u32::from(self.byte) << 24);
        let id = *g.named.get(&(state.screens.kind(), number))?;
        let placement = u64::from(color(self.underline));
        let (&key, &prototype) = if placement == 0 {
            g.virtuals.range((id, 0)..=(id, u64::MAX)).next()?
        } else {
            g.virtuals.get_key_value(&(id, placement))?
        };
        (self.col < prototype.cols && self.row < prototype.rows).then_some((key, prototype))
    }
}

#[derive(Clone, Copy)]
struct Block {
    prototype: ImagePlacement,
    start: [u16; 2],
    left: u16,
    top: u16,
    cols: u16,
    rows: u16,
}

/// Intersect a placeholder run with the image after letterboxing and map it to source pixels.
pub(super) fn span(
    start: u16,
    count: u16,
    cell: u16,
    offset: u16,
    pixels: u32,
    source: u32,
) -> Option<(u16, u32, u32, u32)> {
    let begin = u32::from(start) * u32::from(cell);
    let end = begin + u32::from(count) * u32::from(cell);
    let origin = u32::from(offset);
    let first = begin.max(origin);
    let last = end.min(origin + pixels);
    if first >= last {
        return None;
    }
    let src_start =
        u32::try_from(u64::from(first - origin) * u64::from(source) / u64::from(pixels)).ok()?;
    let src_end =
        u32::try_from((u64::from(last - origin) * u64::from(source)).div_ceil(u64::from(pixels)))
            .ok()?;
    Some((
        u16::try_from(first - begin).ok()?,
        last - first,
        src_start,
        src_end - src_start,
    ))
}

impl Block {
    fn placement(
        self,
        width: u32,
        height: u32,
        cell: Option<(u16, u16)>,
    ) -> Option<ImagePlacement> {
        let mut prototype = self.prototype;
        let [x, y, w, h] = prototype.crop.unwrap_or([0, 0, width, height]);
        let (cw, ch) = cell.unwrap_or((1, 1));
        if prototype.offset[0] >= cw || prototype.offset[1] >= ch {
            return None;
        }
        super::kitty::fit(&mut prototype, (cw, ch), [w, h])?;
        let [px, py] = prototype.dest_px?;
        let (dx, dw, left, sw) = span(self.start[0], self.cols, cw, prototype.offset[0], px, w)?;
        let (dy, dh, top, sh) = span(self.start[1], self.rows, ch, prototype.offset[1], py, h)?;
        Some(ImagePlacement {
            col: self.left.into(),
            row: self.top.into(),
            cols: self.cols,
            rows: self.rows,
            crop: Some([x + left, y + top, sw, sh]),
            offset: [dx, dy],
            dest_px: cell.map(|_| [dw, dh]),
            ..prototype
        })
    }
}

pub(super) fn visible(state: &State, snapshot: &mut ImageSnapshot, seen: &mut HashSet<u64>) {
    let g = &state.graphics;
    if g.virtuals.is_empty() {
        return;
    }
    let grid = &state.screens.active().grid;
    let mut blocks: Vec<Block> = Vec::new();

    'rows: for row in 0..grid.size().rows() {
        let Some(line) = state.viewport.row(grid, row) else {
            continue;
        };
        let mut left = None;
        for col in 0..grid.size().cols() {
            left = Tile::read(state, line, usize::from(col), left);
            let Some(tile) = left else {
                continue;
            };
            let Some((_, p)) = tile.prototype(state, g) else {
                continue;
            };
            if let Some(block) = blocks.last_mut()
                && block.prototype == p
                && block.top == row
                && block.left + block.cols == col
                && block.start[0] + block.cols == tile.col
                && block.start[1] == tile.row
            {
                block.cols += 1;
                continue;
            }
            if blocks.len() + snapshot.placements.len() >= MAX_PLACEMENTS {
                break 'rows;
            }

            blocks.push(Block {
                prototype: p,
                start: [tile.col, tile.row],
                left: col,
                top: row,
                cols: 1,
                rows: 1,
            });
        }
    }
    let mut merged: Vec<Block> = Vec::new();
    for block in blocks {
        if let Some(prev) = merged.last_mut()
            && prev.prototype == block.prototype
            && prev.left == block.left
            && prev.cols == block.cols
            && prev.start[0] == block.start[0]
            && prev.start[1] + prev.rows == block.start[1]
            && prev.top + prev.rows == block.top
        {
            prev.rows += 1;
        } else {
            merged.push(block);
        }
    }
    for block in merged {
        let Some(src) = g.sources.get(&block.prototype.source) else {
            continue;
        };
        let Some(rect) = block.placement(src.width, src.height, state.cell_pixels) else {
            continue;
        };
        if seen.insert(src.id) {
            snapshot.sources.push(src.clone());
        }
        snapshot.placements.push(rect);
    }
}

/// Relative placements use the minimum x and y independently, regardless of how
/// the formatter split or cropped each run of placeholder cells.
pub(super) fn origins(state: &State, viewport: bool, out: &mut super::relative::Origins) {
    let g = &state.graphics;
    if g.virtuals.is_empty() {
        return;
    }
    let grid = &state.screens.active().grid;
    for row in 0..grid.size().rows() {
        let line = if viewport {
            let Some(line) = state.viewport.row(grid, row) else {
                continue;
            };
            line
        } else {
            &grid.rows()[usize::from(row)]
        };
        let mut left = None;
        for col in 0..grid.size().cols() {
            left = Tile::read(state, line, usize::from(col), left);
            if let Some((key, _)) = left.and_then(|tile| tile.prototype(state, g)) {
                let at = out.entry(key).or_insert([col.into(), row.into()]);
                at[0] = at[0].min(col.into());
                at[1] = at[1].min(row.into());
            }
        }
    }
}
