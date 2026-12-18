//! Inspect dimensions before allocating pixels, and transfer only bounded thumbnails.
use super::{Problem, Task, files};
use image::{ImageFormat, ImageReader, Limits};
use std::io::Cursor;
use witty_core::git::local::{EDGE, Image, Target};

pub(super) fn read(task: &Task<'_>, target: &Target) -> Result<[Option<Image>; 2], Problem> {
    let [before, after] = files::pair(task, target)?;
    Ok([
        before.as_deref().map(decode).transpose()?,
        after.as_deref().map(decode).transpose()?,
    ])
}
fn decode(data: &[u8]) -> Result<Image, Problem> {
    let invalid = || {
        Problem::new(
            "Choose a valid PNG or JPEG image up to 8192 pixels per edge and 16 megapixels.",
        )
    };
    let Ok(format @ (ImageFormat::Png | ImageFormat::Jpeg)) = image::guess_format(data) else {
        return Err(invalid());
    };
    let reader = || {
        let mut r = ImageReader::with_format(Cursor::new(data), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(96 * 1024 * 1024);
        r.limits(limits);
        r
    };
    let (w, h) = reader().into_dimensions().map_err(|_| invalid())?;
    if w == 0 || h == 0 || w.max(h) > 8192 || w.saturating_mul(h) > 16_000_000 {
        return Err(invalid());
    }
    let decoded = reader().decode().map_err(|_| invalid())?;
    let small = if w.max(h) > EDGE {
        decoded.thumbnail(EDGE, EDGE)
    } else {
        decoded
    };
    Ok(Image {
        size: [w, h],
        thumb: [small.width(), small.height()],
        rgba: small.into_rgba8().into_raw(),
    })
}
