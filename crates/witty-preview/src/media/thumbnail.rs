//! Decode a local image or an embedded cover on the preview worker.

use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::time::Instant;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use super::{TIMEOUT, Thumbnail};

const MAX_PIXELS: u64 = 50_000_000;
const CARD: (u32, u32) = (240, 180);

/// One pane holds at most 64 MiB of RGBA pixels, independently of the
/// thumbnail cache. Check the same open handle before and after decoding.
pub(crate) fn panel(file: &mut File, max_side: usize) -> Option<crate::ImagePreview> {
    use witty_platform::FileStamp;
    let side = u32::try_from(max_side.min(4096)).ok()?;
    if side == 0 {
        return None;
    }
    let before = FileStamp::of(&file.metadata().ok()?);
    let mut dimensions = None;
    let pixels = read(file, &mut dimensions, (side, side))?;
    if FileStamp::of(&file.metadata().ok()?) != before {
        return None;
    }
    Some(crate::ImagePreview {
        dimensions: dimensions?,
        pixels,
    })
}

pub(super) fn source_fits(len: u64) -> bool {
    len <= 64 * 1024 * 1024
}

fn fits(width: u32, height: u32) -> bool {
    (1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height)))
}

/// Use the already verified handle. A file growing during the read cannot
/// expand the allocation. The caller checks the stamp once more before caching.
pub(super) fn file(file: &mut File, dimensions: &mut Option<(u32, u32)>) -> Option<Thumbnail> {
    read(file, dimensions, CARD)
}

fn read(
    file: &mut File,
    dimensions: &mut Option<(u32, u32)>,
    bounds: (u32, u32),
) -> Option<Thumbnail> {
    let started = Instant::now();
    let len = file.metadata().ok()?.len();
    if !source_fits(len) {
        return None;
    }
    file.rewind().ok()?;
    let mut input = vec![0; usize::try_from(len).ok()?];
    file.read_exact(&mut input).ok()?;
    decode(&input, started, dimensions, bounds)
}

pub(super) fn bytes(input: &[u8]) -> Option<Thumbnail> {
    decode(input, Instant::now(), &mut None, CARD)
}

fn decode(
    input: &[u8],
    started: Instant,
    dimensions: &mut Option<(u32, u32)>,
    (max_width, max_height): (u32, u32),
) -> Option<Thumbnail> {
    if !source_fits(input.len() as u64) || started.elapsed() >= TIMEOUT {
        return None;
    }
    let format = image::guess_format(input).ok()?;
    match format {
        ImageFormat::Png => {
            // Reject huge rows before the PNG reader reserves its scanline buffers.
            let (w, h) = super::header::dimensions("image/png", input)?;
            if !fits(w, h) {
                return None;
            }
        }
        ImageFormat::Jpeg => {}
        _ => return None,
    }
    let mut reader = ImageReader::with_format(Cursor::new(input), format);
    let mut limits = Limits::default();
    // PNG supports up to four 16-bit channels. Check the actual decoder's
    // dimensions and output size before allocating its full frame.
    limits.max_alloc = Some(MAX_PIXELS * 8);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    // A JPEG application segment may push the size beyond the initial sniff.
    let (w, h) = decoder.dimensions();
    *dimensions = Some((w, h));
    if !fits(w, h) || decoder.total_bytes() > MAX_PIXELS * 8 || started.elapsed() >= TIMEOUT {
        return None;
    }
    let full = DynamicImage::from_decoder(decoder).ok()?;
    if started.elapsed() >= TIMEOUT {
        return None;
    }
    let small = if w > max_width || h > max_height {
        full.thumbnail(max_width, max_height)
    } else {
        full
    };
    let rgba = small.into_rgba8();
    (started.elapsed() < TIMEOUT).then(|| Thumbnail {
        size: [rgba.width() as usize, rgba.height() as usize],
        rgba: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests;
