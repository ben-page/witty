//! Decode one validated wire source on the window's worker. No path or network input.

use std::io::Cursor;

use egui::ColorImage;
use flate2::{Decompress, FlushDecompress, Status};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use witty_protocol::{ImageFormat, ImageSource, MAX_IMAGE_EDGE};

pub(super) fn decode(source: &ImageSource) -> Option<ColorImage> {
    let (w, h) = (source.width, source.height);
    if !(1..=MAX_IMAGE_EDGE).contains(&w) || !(1..=MAX_IMAGE_EDGE).contains(&h) {
        return None;
    }
    let size = [usize::try_from(w).ok()?, usize::try_from(h).ok()?];
    let bytes = source.data.as_ref();
    match source.format {
        ImageFormat::Rgb | ImageFormat::Rgba => {
            let rgb = source.format == ImageFormat::Rgb;
            let len = size[0] * size[1] * if rgb { 3 } else { 4 };
            let inflated;
            let pixels = if source.compressed {
                inflated = inflate(bytes, len)?;
                &inflated[..len]
            } else {
                bytes
            };
            if pixels.len() != len {
                return None;
            }
            Some(if rgb {
                ColorImage::from_rgb(size, pixels)
            } else {
                ColorImage::from_rgba_unmultiplied(size, pixels)
            })
        }
        ImageFormat::Png | ImageFormat::Jpeg => {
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
            limits.max_alloc = Some(128 * 1024 * 1024);
            reader.limits(limits);
            let decoder = reader.into_decoder().ok()?;
            if decoder.dimensions() != (w, h) || decoder.total_bytes() > u64::from(w * h) * 8 {
                return None;
            }
            let rgba = DynamicImage::from_decoder(decoder).ok()?.into_rgba8();
            Some(ColorImage::from_rgba_unmultiplied(size, &rgba))
        }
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
