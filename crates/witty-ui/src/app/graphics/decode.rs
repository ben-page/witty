//! Decode one validated wire source on the window's worker. No path or network input.

use std::io::Cursor;

use egui::ColorImage;
use flate2::{Decompress, FlushDecompress, Status};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use witty_protocol::{ImageFormat, ImageSource, MAX_IMAGE_EDGE};

pub(super) fn with_palette(
    source: &ImageSource,
    palette: Option<&super::ImagePalette>,
) -> Option<ColorImage> {
    within(source, palette, usize::MAX)
}

/// Allow the animation compositor to charge the raster and any intermediate
/// buffers against the space remaining after its live canvases.
pub(super) fn within(
    source: &ImageSource,
    palette: Option<&super::ImagePalette>,
    available: usize,
) -> Option<ColorImage> {
    let (w, h) = (source.width, source.height);
    if !(1..=MAX_IMAGE_EDGE).contains(&w) || !(1..=MAX_IMAGE_EDGE).contains(&h) {
        return None;
    }
    let size = [usize::try_from(w).ok()?, usize::try_from(h).ok()?];
    let spare = available.checked_sub(size[0] * size[1] * 4)?;
    let bytes = source.data.as_ref();
    match source.format {
        ImageFormat::Rgb | ImageFormat::Rgba | ImageFormat::Indexed | ImageFormat::IndexedAlpha => {
            let channels = match source.format {
                ImageFormat::Rgb => 3,
                ImageFormat::Rgba => 4,
                ImageFormat::Indexed => 1,
                ImageFormat::IndexedAlpha => 2,
                _ => return None,
            };
            let len = size[0] * size[1] * channels;
            let inflated;
            let pixels = if source.compressed {
                spare.checked_sub(len + 1)?;
                inflated = inflate(bytes, len)?;
                &inflated[..len]
            } else {
                bytes
            };
            if pixels.len() != len {
                return None;
            }
            Some(match channels {
                3 => ColorImage::from_rgb(size, pixels),
                4 => ColorImage::from_rgba_unmultiplied(size, pixels),
                _ => indexed(size, pixels, channels, palette?),
            })
        }
        ImageFormat::Png | ImageFormat::Jpeg => encoded(source, size, spare),
        ImageFormat::Sixel | ImageFormat::SixelOpaque => {
            let mut image = super::sixel::decode(bytes, w, h)?;
            if source.format == ImageFormat::SixelOpaque {
                for pixel in image.pixels_mut() {
                    if *pixel == egui::Color32::TRANSPARENT {
                        *pixel = egui::Color32::BLACK;
                    }
                }
            }
            Some(image)
        }
    }
}

fn indexed(
    size: [usize; 2],
    pixels: &[u8],
    channels: usize,
    colors: &super::ImagePalette,
) -> ColorImage {
    let pixels = pixels
        .chunks_exact(channels)
        .map(|sample| {
            let witty_config::Rgb(r, g, b) = colors[usize::from(sample[0])];
            egui::Color32::from_rgba_unmultiplied(r, g, b, sample.get(1).copied().unwrap_or(255))
        })
        .collect();
    ColorImage::new(size, pixels)
}

fn inflate(bytes: &[u8], len: usize) -> Option<Vec<u8>> {
    // One spare byte distinguishes excess output from a missing checksum.
    let mut out = vec![0; len + 1];
    let mut d = Decompress::new(true);
    let status = d
        .decompress(bytes, &mut out, FlushDecompress::Finish)
        .ok()?;
    (status == Status::StreamEnd
        && d.total_in() == bytes.len() as u64
        && d.total_out() == len as u64)
        .then_some(out)
}

fn encoded(source: &ImageSource, size: [usize; 2], spare: usize) -> Option<ColorImage> {
    let (w, h) = (source.width, source.height);
    let bytes = source.data.as_ref();
    let inflated;
    let mut spare = spare;
    let bytes = if source.compressed {
        if source.format != ImageFormat::Png {
            return None;
        }
        let (len, body) = bytes.split_first_chunk::<4>()?;
        let len = usize::try_from(u32::from_be_bytes(*len)).ok()?;
        if !(24..=witty_protocol::MAX_IMAGE_BYTES).contains(&len) {
            return None;
        }
        spare = spare.checked_sub(len + 1)?;
        inflated = inflate(body, len)?;
        &inflated[..len]
    } else {
        bytes
    };
    let format = if source.format == ImageFormat::Png {
        // Reject a contradictory IHDR before allocating even a scanline.
        if bytes.get(16..20)? != w.to_be_bytes() || bytes.get(20..24)? != h.to_be_bytes() {
            return None;
        }
        image::ImageFormat::Png
    } else {
        image::ImageFormat::Jpeg
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(u64::try_from(spare.min(128 * 1024 * 1024)).ok()?);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    if decoder.dimensions() != (w, h)
        || decoder.total_bytes() > u64::from(w * h) * 8
        || decoder.total_bytes() > u64::try_from(spare).ok()?
    {
        return None;
    }
    let rgba = DynamicImage::from_decoder(decoder).ok()?.into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(size, &rgba))
}
