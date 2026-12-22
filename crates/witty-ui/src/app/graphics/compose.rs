//! Materialize only the dependencies of a requested Kitty canvas. Each reference
//! is to an earlier version, so the same-frame copy cases in tests need no
//! special ordering in the pixel loop.
use egui::{Color32, ColorImage};
use witty_protocol::{FrameOp, FrameSource, ImageFormat, ImageSource, MAX_IMAGE_EDGE};

use super::{ImagePalette, decode};
#[cfg(test)]
mod tests;

const WORKING_BYTES: usize = 128 * 1024 * 1024;

pub(super) fn uses_palette(image: &ImageSource) -> bool {
    let indexed = |fmt| matches!(fmt, ImageFormat::Indexed | ImageFormat::IndexedAlpha);
    indexed(image.format)
        || image.animation.as_ref().is_some_and(|a| {
            a.ops.iter().any(
                |op| matches!(&op.source, FrameSource::Patch { format,.. } if indexed(*format)),
            )
        })
}

pub(super) fn compose(
    image: &ImageSource,
    node: u16,
    palette: Option<&ImagePalette>,
) -> Option<ColorImage> {
    bounded(image, node, palette, WORKING_BYTES)
}

fn bounded(
    image: &ImageSource,
    node: u16,
    palette: Option<&ImagePalette>,
    limit: usize,
) -> Option<ColorImage> {
    let animation = image.animation.as_ref()?;
    if ![image.width, image.height]
        .iter()
        .all(|x| (1..=MAX_IMAGE_EDGE).contains(x))
    {
        return None;
    }
    let size = [
        usize::try_from(image.width).ok()?,
        usize::try_from(image.height).ok()?,
    ];
    let bytes = size[0] * size[1] * 4;
    let target = usize::from(node);
    let ops = animation.ops.get(..target)?;
    let mut refs = vec![0_u16; target + 1];
    refs[target] = 1;
    for (index, op) in ops.iter().enumerate().rev() {
        if refs[index + 1] == 0 {
            continue;
        }
        let mut count = |n| {
            let slot = refs.get_mut(..=index)?.get_mut(usize::from(n))?;
            *slot += 1;
            Some(())
        };
        if let Some(base) = op.base {
            count(base)?;
        }
        if let FrameSource::Copy { node, .. } = &op.source {
            count(*node)?;
        }
    }

    let mut canvases = vec![None; target + 1];
    let mut free = limit;
    if refs[0] > 0 {
        canvases[0] = Some(decode::within(image, palette, free)?);
        free = free.checked_sub(bytes)?;
    }
    for (index, op) in ops.iter().enumerate() {
        if refs[index + 1] == 0 {
            continue;
        }
        let mut canvas = if let Some(n) = op.base {
            let n = usize::from(n);
            refs[n] -= 1;
            if refs[n] == 0 {
                canvases[n].take()?
            } else {
                free = free.checked_sub(bytes)?;
                canvases[n].as_ref()?.clone()
            }
        } else {
            free = free.checked_sub(bytes)?;
            let [red, green, blue, alpha] = op.background.to_be_bytes();
            ColorImage::filled(
                size,
                Color32::from_rgba_unmultiplied(red, green, blue, alpha),
            )
        };
        match &op.source {
            FrameSource::Patch {
                width,
                height,
                format,
                compressed,
                data,
            } => {
                let patch = ImageSource {
                    id: image.id,
                    width: *width,
                    height: *height,
                    format: *format,
                    compressed: *compressed,
                    data: data.clone(),
                    animation: None,
                };
                let decoded = decode::within(&patch, palette, free)?;
                apply(&mut canvas, &decoded, [0, 0, *width, *height], op)?;
            }
            FrameSource::Copy { node, rect } => {
                let n = usize::from(*node);
                apply(&mut canvas, canvases[n].as_ref()?, *rect, op)?;
                refs[n] -= 1;
                if refs[n] == 0 {
                    canvases[n] = None;
                    free += bytes;
                }
            }
        }
        canvases[index + 1] = Some(canvas);
    }
    canvases[target].take()
}

fn apply(canvas: &mut ColorImage, source: &ColorImage, rect: [u32; 4], op: &FrameOp) -> Option<()> {
    let [left, top, width, height] = rect.map(|x| x as usize);
    let [x, y] = op.at.map(|x| x as usize);
    if width == 0
        || height == 0
        || left.checked_add(width)? > source.width()
        || top.checked_add(height)? > source.height()
        || x.checked_add(width)? > canvas.width()
        || y.checked_add(height)? > canvas.height()
    {
        return None;
    }
    let stride = canvas.width();
    let dest = canvas.pixels_mut();
    for row in 0..height {
        let from = (top + row) * source.width() + left;
        let to = (y + row) * stride + x;
        let input = &source.pixels()[from..from + width];
        let output = &mut dest[to..to + width];
        if op.replace {
            output.copy_from_slice(input);
        } else {
            for (under, &over) in output.iter_mut().zip(input) {
                *under = blend(*under, over);
            }
        }
    }
    Some(())
}

// egui pixels are premultiplied in gamma space, so multiply only
// the destination by the source's uncovered fraction.
fn blend(under: Color32, over: Color32) -> Color32 {
    let uncovered = u16::from(255 - over.a());
    let channel = |bottom: u8, top: u8| {
        let part = (u16::from(bottom) * uncovered + 127) / 255;
        top.saturating_add(u8::try_from(part).unwrap_or(255))
    };
    Color32::from_rgba_premultiplied(
        channel(under.r(), over.r()),
        channel(under.g(), over.g()),
        channel(under.b(), over.b()),
        channel(under.a(), over.a()),
    )
}
