//! Decode a SIXEL body in the window's image worker. Keep grammar, work limits and
//! fixtures in sync with the VT engine's SIXEL extent calculation.

use egui::{Color32, ColorImage};
use witty_protocol::{MAX_IMAGE_BYTES, MAX_IMAGE_EDGE};

#[cfg(test)]
mod tests;

// Charge only painted pixels. Transparent runs advance in constant time. Four full-size
// rasters allow overpainting without letting a stream of short repeats monopolize a worker.
const MAX_WRITES: u32 = 4 * MAX_IMAGE_EDGE * MAX_IMAGE_EDGE;

pub(super) fn decode(mut body: &[u8], width: u32, height: u32) -> Option<ColorImage> {
    if body.len() > MAX_IMAGE_BYTES
        || !(1..=MAX_IMAGE_EDGE).contains(&width)
        || !(1..=MAX_IMAGE_EDGE).contains(&height)
    {
        return None;
    }
    let size = [usize::try_from(width).ok()?, usize::try_from(height).ok()?];
    let mut image = ColorImage::filled(size, Color32::TRANSPARENT);
    let mut palette = default_palette();
    let mut ink = palette[3];
    let (mut x, mut y) = (0_u32, 0_u32);
    let mut writes = MAX_WRITES;
    let mut has_data = false;
    let mut has_raster = false;
    while let Some(&command) = body.split_off_first() {
        match command {
            b'\r' | b'\n' | b'\t' | b' ' => (),
            b'$' => x = 0,
            b'-' => {
                x = 0;
                y += 6;
            }
            b'"' if !has_data && !has_raster => {
                has_raster = true;
                // The terminal passes the exact pixel size including any raster padding.
                number(&mut body)?;
                parameter(&mut body)?;
                if body.starts_with(b";")
                    && (parameter(&mut body)? > width || parameter(&mut body)? > height)
                {
                    return None;
                }
            }
            b'#' => ink = select(&mut body, &mut palette)?,
            b'!' | b'?'..=b'~' => {
                let (count, symbol) = if command == b'!' {
                    (number(&mut body)?, *body.split_off_first()?)
                } else {
                    (1, command)
                };
                if !(b'?'..=b'~').contains(&symbol) || count == 0 || count > width - x {
                    return None;
                }
                let bits = symbol - b'?';
                writes = writes.checked_sub(count * bits.count_ones())?;
                paint(&mut image, x, y, count, bits, ink)?;
                has_data = true;
                x += count;
            }
            _ => return None,
        }
    }
    has_data.then_some(image)
}

fn paint(
    image: &mut ColorImage,
    x: u32,
    y: u32,
    count: u32,
    mut bits: u8,
    ink: Color32,
) -> Option<()> {
    let [width, height] = image.resolution();
    while bits != 0 {
        let row = usize::try_from(y + bits.trailing_zeros()).ok()?;
        if row >= height {
            return None;
        }
        let start = row * width + usize::try_from(x).ok()?;
        let end = start + usize::try_from(count).ok()?;
        image.pixels_mut().get_mut(start..end)?.fill(ink);
        bits &= bits - 1;
    }
    Some(())
}

fn select(data: &mut &[u8], palette: &mut [Color32; 256]) -> Option<Color32> {
    let color = palette.get_mut(usize::try_from(number(data)?).ok()?)?;
    if data.starts_with(b";") {
        let space = parameter(data)?;
        let (a, b, c) = (parameter(data)?, parameter(data)?, parameter(data)?);
        if b > 100 || c > 100 {
            return None;
        }
        *color = match space {
            1 if a <= 360 => hls(a, b, c)?,
            2 if a <= 100 => rgb(a, b, c, 100)?,
            _ => return None,
        };
    }
    Some(*color)
}

fn rgb(red: u32, green: u32, blue: u32, scale: u32) -> Option<Color32> {
    let channel = |value| u8::try_from((value * 255 + scale / 2) / scale).ok();
    Some(Color32::from_rgb(
        channel(red)?,
        channel(green)?,
        channel(blue)?,
    ))
}

fn hls(hue: u32, lightness: u32, saturation: u32) -> Option<Color32> {
    // DEC starts at blue. Rotate to red and compute HSL in hundredths of a percent.
    let angle = (hue + 240) % 360;
    let chroma = (100 - (2 * lightness).abs_diff(100)) * saturation;
    let middle = chroma * (60 - (angle % 120).abs_diff(60)) / 60;
    let low = 100 * lightness - chroma / 2;
    let (red, green, blue) = match angle / 60 {
        0 => (chroma, middle, 0),
        1 => (middle, chroma, 0),
        2 => (0, chroma, middle),
        3 => (0, middle, chroma),
        4 => (middle, 0, chroma),
        _ => (chroma, 0, middle),
    };
    rgb(low + red, low + green, low + blue, 10_000)
}

fn default_palette() -> [Color32; 256] {
    // VT330/VT340 Programmer Pocket Guide, VT340 Default Color Map, p. 65.
    let mut palette = [Color32::BLACK; 256];
    palette[..16].copy_from_slice(&[
        Color32::BLACK,
        Color32::from_rgb(51, 51, 204),
        Color32::from_rgb(204, 33, 33),
        Color32::from_rgb(51, 204, 51),
        Color32::from_rgb(204, 51, 204),
        Color32::from_rgb(51, 204, 204),
        Color32::from_rgb(204, 204, 51),
        Color32::from_gray(135),
        Color32::from_gray(66),
        Color32::from_rgb(84, 84, 153),
        Color32::from_rgb(153, 66, 66),
        Color32::from_rgb(84, 153, 84),
        Color32::from_rgb(153, 84, 153),
        Color32::from_rgb(84, 153, 153),
        Color32::from_rgb(153, 153, 84),
        Color32::from_gray(204),
    ]);
    palette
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
