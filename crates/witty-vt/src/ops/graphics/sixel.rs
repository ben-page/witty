//! Measure the encoded SIXEL body before placing it on the screen.
//! Keep these checks and fixtures in sync with the window's SIXEL rasterizer.

#[cfg(test)]
mod tests;

use super::{
    Ctx, ImageFormat, ImagePlacement, ImageSource, MAX_EDGE, MAX_SOURCE, MAX_TOTAL, install,
};
// Limit repeated painting of the same rectangle to four full-size rasters' worth of work.
const MAX_WRITES: u32 = 4 * MAX_EDGE * MAX_EDGE;

const REGISTERS: u16 = 256;

#[derive(Clone, Debug)]
pub(super) struct Settings {
    registers: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            registers: REGISTERS,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Transfer {
    transparent: bool,
    aspect: u32,
    pub(super) data: Vec<u8>,
}

/// XTSMGRAPHICS. Like xterm, geometry follows the window and is read-only.
pub(crate) fn report(ctx: &mut Ctx<'_>, params: &crate::parser::Params) {
    let item = params.value(0);
    let action = params.value(1);
    let g = &mut ctx.state.graphics;
    let value = match (item, action) {
        (1, 1) => format!("0;{}", g.sixel_settings.registers),
        (1, 4) => format!("0;{REGISTERS}"),
        (1, 2 | 3) => {
            let n = if action == 2 {
                REGISTERS
            } else {
                params.value(2)
            };
            if (1..=REGISTERS).contains(&n) && params.len() <= 3 {
                g.sixel_settings.registers = n;
                g.sixel_palette.0.retain(|id, _| u16::from(*id) < n);
                format!("0;{n}")
            } else {
                "3".to_owned()
            }
        }
        (2, 1) => {
            let Some((w, h)) = ctx.state.text_pixels() else {
                return;
            };
            format!("0;{};{}", w.min(MAX_EDGE), h.min(MAX_EDGE))
        }
        (2, 4) => format!("0;{MAX_EDGE};{MAX_EDGE}"),
        (2, 2 | 3) => "3".to_owned(),
        (1 | 2, _) => "2".to_owned(),
        _ => "1".to_owned(),
    };
    ctx.reply(
        crate::ReplyKind::TextAreaSize,
        format!("\x1b[?{item};{value}S").as_bytes(),
    );
}

/// The last definition of each register, in the sender's RGB or HLS units.
/// The default private mode never allocates a register bank in the engine.
#[derive(Clone, Debug, Default)]
pub(super) struct Palette(std::collections::BTreeMap<u8, [u32; 4]>);

impl Palette {
    /// Make the raster self-contained for a window joining after later palette edits.
    /// Re-select the default register after replaying the definitions.
    fn prefix(&self, data: Vec<u8>) -> Option<Vec<u8>> {
        use std::io::Write;
        if self.0.is_empty() {
            return Some(data);
        }
        let mut bytes = Vec::new();
        for (id, [space, a, b, c]) in &self.0 {
            write!(bytes, "#{id};{space};{a};{b};{c}").ok()?;
        }
        bytes.extend_from_slice(b"#3");
        if bytes.len() + data.len() > MAX_SOURCE {
            return None;
        }
        bytes.extend(data);
        Some(bytes)
    }
}

#[cfg(test)]
fn dimensions(data: &[u8]) -> Option<(u32, u32)> {
    measure(data, None, REGISTERS, &mut 1)
}

fn measure(
    mut data: &[u8],
    mut palette: Option<&mut Palette>,
    registers: u16,
    aspect: &mut u32,
) -> Option<(u32, u32)> {
    if data.len() > MAX_SOURCE {
        return None;
    }
    let (mut x, mut y) = (0_u32, 0_u32);
    let (mut width, mut height) = (0, 0);
    let mut writes = MAX_WRITES;
    let mut has_data = false;
    let mut has_raster = false;
    while let Some(&command) = data.split_off_first() {
        match command {
            b'\r' | b'\n' | b'\t' | b' ' => (),
            b'$' => x = 0,
            b'-' => {
                x = 0;
                y += 6;
            }
            b'"' if !has_data && !has_raster => {
                has_raster = true;
                // VT340 raster attributes override the DCS macro. Round the vertical
                // scale to the nearest integer and leave the decoded raster unscaled.
                let pan = number(&mut data)?;
                let pad = parameter(&mut data)?;
                *aspect = pan.checked_add(pad / 2)?.checked_div(pad)?.max(1);
                if data.starts_with(b";") {
                    width = parameter(&mut data)?;
                    height = parameter(&mut data)?;
                }
            }
            b'#' => color(&mut data, palette.as_deref_mut(), registers)?,
            b'!' | b'?'..=b'~' => {
                let (count, symbol) = if command == b'!' {
                    (number(&mut data)?, *data.split_off_first()?)
                } else {
                    (1, command)
                };
                if !(b'?'..=b'~').contains(&symbol) || count == 0 || count > MAX_EDGE - x {
                    return None;
                }
                has_data = true;
                x += count;
                width = width.max(x);
                let bits = symbol - b'?';
                if bits != 0 {
                    height = height.max(y + u8::BITS - bits.leading_zeros());
                    writes = writes.checked_sub(count * bits.count_ones())?;
                }
            }
            _ => return None,
        }
    }
    (has_data && width <= MAX_EDGE && (1..=MAX_EDGE).contains(&height)).then_some((width, height))
}

fn color(data: &mut &[u8], palette: Option<&mut Palette>, registers: u16) -> Option<()> {
    let id = u8::try_from(number(data)?).ok()?;
    if u16::from(id) >= registers {
        return None;
    }
    if data.starts_with(b";") {
        let space = parameter(data)?;
        let limit = match space {
            1 => 360, // HLS hue
            2 => 100, // RGB red
            _ => return None,
        };
        let (a, b, c) = (parameter(data)?, parameter(data)?, parameter(data)?);
        if a > limit || b > 100 || c > 100 {
            return None;
        }
        if let Some(palette) = palette {
            palette.0.insert(id, [space, a, b, c]);
        }
    }
    Some(())
}

fn parameter(data: &mut &[u8]) -> Option<u32> {
    *data = data.strip_prefix(b";")?;
    number(data)
}

fn number(data: &mut &[u8]) -> Option<u32> {
    let mut value = 0_u32;
    let before = data.len();
    while let [digit @ b'0'..=b'9', rest @ ..] = *data {
        value = value
            .checked_mul(10)?
            .checked_add(u32::from(*digit - b'0'))?;
        *data = rest;
    }
    (data.len() < before).then_some(value)
}

pub(crate) fn start_sixel(ctx: &mut Ctx<'_>, transparent: bool, macro_id: u16) {
    ctx.state.graphics.prepare_transfer(&ctx.state.screens);
    let aspect = match macro_id {
        2 => 5,
        3 | 4 => 3,
        7..=9 => 1,
        _ => 2,
    };
    ctx.state.graphics.sixel = Some(Transfer {
        transparent,
        aspect,
        data: Vec::new(),
    });
}

pub(crate) fn sixel_byte(ctx: &mut Ctx<'_>, byte: u8) {
    let g = &mut ctx.state.graphics;
    let full = g.retained_bytes() >= MAX_TOTAL;
    if let Some(Transfer { data, .. }) = &mut g.sixel {
        if full || data.len() >= MAX_SOURCE {
            g.sixel = None;
        } else {
            data.push(byte);
        }
    }
}

pub(crate) fn end_sixel(ctx: &mut Ctx<'_>, complete: bool) {
    let Some(Transfer {
        transparent,
        mut aspect,
        data,
    }) = ctx.state.graphics.sixel.take()
    else {
        return;
    };
    if !complete {
        return;
    }
    let shared = !ctx.state.modes.dec(crate::DecMode::SixelPrivatePalette);
    let mut palette = shared.then(|| ctx.state.graphics.sixel_palette.clone());
    let Some((width, height)) = measure(
        &data,
        palette.as_mut(),
        ctx.state.graphics.sixel_settings.registers,
        &mut aspect,
    ) else {
        return;
    };
    let Some(display_height) = height.checked_mul(aspect).filter(|h| *h <= MAX_EDGE) else {
        return;
    };
    let Some((cw, ch)) = ctx.state.cell_pixels else {
        return;
    };
    let (Ok(cols), Ok(rows)) = (
        u16::try_from(width.div_ceil(cw.into())),
        u16::try_from(display_height.div_ceil(ch.into())),
    ) else {
        return;
    };
    let data = if shared {
        let Some(bytes) = ctx.state.graphics.sixel_palette.prefix(data) else {
            return;
        };
        bytes
    } else {
        data
    };
    let fixed = ctx.state.modes.dec(crate::DecMode::SixelDisplay);
    let right = ctx.state.modes.dec(crate::DecMode::SixelCursorRight);
    let screen = ctx.screen();
    let cursor = screen.cursor;
    if fixed {
        screen.cursor.move_to(0, 0);
    }
    let src = ImageSource {
        id: 0,
        width,
        height,
        format: if transparent {
            ImageFormat::Sixel
        } else {
            ImageFormat::SixelOpaque
        },
        compressed: false,
        data: data.into(),
        animation: None,
    };
    let rect = ImagePlacement {
        dest_px: Some([width, display_height]),
        cols,
        rows,
        ..ImagePlacement::default()
    };
    let result = install(ctx, 0, Some(src), Some((0, rect)), !fixed);
    if let Some(palette) = palette.filter(|_| result.is_ok()) {
        ctx.state.graphics.sixel_palette = palette;
    }
    if fixed {
        ctx.screen().cursor = cursor;
    } else if !right && result.is_ok() {
        ctx.screen().cursor.move_to_col(cursor.col());
    }
}
