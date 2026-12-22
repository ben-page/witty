//! A bounded, self-contained snapshot of visible image placements and their backing bytes.

use std::{collections::HashMap, fmt, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{WireVec, refusal, too_large};
use crate::CapError;

mod animation;
pub use animation::{FrameOp, FrameSource, ImageAnimation, ImageFrame};

#[cfg(test)]
mod tests;

/// Largest source or transfer, before image decoding.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// Total encoded source budget of one terminal.
pub const MAX_TERMINAL_IMAGE_BYTES: usize = 32 * 1024 * 1024;
/// Upper bound for either axis of a decoded raster.
pub const MAX_IMAGE_EDGE: u32 = 4096;
/// Maximum simultaneously visible distinct image sources.
pub const MAX_IMAGE_SOURCES: usize = 4096;
/// Maximum visible placements in one snapshot.
pub const MAX_IMAGE_PLACEMENTS: usize = 16384;

/// Shared bytes of one encoded image. Clones retain the same allocation.
#[derive(Clone, PartialEq, Eq)]
pub struct ImageBytes(Arc<[u8]>);

impl ImageBytes {
    /// Takes a shared image buffer.
    ///
    /// # Errors
    /// Returns an error above the source byte limit.
    pub fn try_new(bytes: Arc<[u8]>) -> Result<Self, CapError> {
        check_len(bytes.len())?;
        Ok(Self(bytes))
    }

    /// Whether two sources share the same allocation.
    #[must_use]
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for ImageBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ImageBytes").field(&self.0.len()).finish()
    }
}

impl AsRef<[u8]> for ImageBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Serialize for ImageBytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0)
    }
}

/// Encoded format of the bytes before window-local decoding.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// Packed eight-bit RGB.
    Rgb,
    /// Packed eight-bit RGBA.
    Rgba,
    /// PNG file bytes.
    Png,
    /// JPEG file bytes.
    Jpeg,
    /// Sixel payload after the DCS final byte.
    Sixel,
    /// Sixel DCS body with opaque black background.
    SixelOpaque,
    /// One palette index per pixel, resolved by the window.
    Indexed,
    /// Each palette index followed by an alpha byte.
    IndexedAlpha,
}

/// One immutable source, identified within one terminal. The decoder borrows its bytes until the
/// aggregate budget has been checked.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ImageSource<B = ImageBytes> {
    /// Nonzero generation, never reused for a replacement.
    pub id: u64,
    /// Pixel encoding.
    pub format: ImageFormat,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// A zlib stream wraps packed pixels, or a PNG after its four-byte big-endian size.
    pub compressed: bool,
    /// Bytes after decoding the terminal transport's base64.
    pub data: B,
    /// Optional animation operations on the original raster.
    pub animation: Option<Box<ImageAnimation<B>>>,
}

/// One visible placement. Clip its destination rectangle to the viewport.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImagePlacement {
    /// Source generation.
    pub source: u64,
    /// Top in viewport rows, possibly above the viewport.
    pub row: i32,
    /// Left in viewport columns.
    pub col: i32,
    /// Width in cells.
    pub cols: u16,
    /// Height in cells.
    pub rows: u16,
    /// Paint order within the image layer.
    pub z: i32,
    /// Source rectangle in pixels (left, top, width, height), or the entire raster.
    pub crop: Option<[u32; 4]>,
    /// Horizontal and vertical inset from the top left cell, in pixels.
    pub offset: [u16; 2],
    /// Exact destination in physical pixels for native or pixel-sized placements.
    pub dest_px: Option<[u32; 2]>,
}

/// All visible images for one terminal. An empty snapshot clears earlier placements.
#[derive(Serialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageSnapshot {
    /// Each referenced source exactly once.
    pub sources: WireVec<ImageSource, MAX_IMAGE_SOURCES>,
    /// Visible placements, in creation order.
    pub placements: WireVec<ImagePlacement, MAX_IMAGE_PLACEMENTS>,
}

fn check_len(len: usize) -> Result<(), CapError> {
    if len > MAX_IMAGE_BYTES {
        return Err(too_large("image bytes", MAX_IMAGE_BYTES, len));
    }
    Ok(())
}

fn valid_raster(format: ImageFormat, compressed: bool, w: u32, h: u32, bytes: &[u8]) -> bool {
    match format {
        ImageFormat::Indexed => compressed || usize::try_from(w * h) == Ok(bytes.len()),
        ImageFormat::IndexedAlpha => compressed || usize::try_from(w * h * 2) == Ok(bytes.len()),
        ImageFormat::Rgb | ImageFormat::Rgba => {
            let channels = if format == ImageFormat::Rgb { 3 } else { 4 };
            compressed || usize::try_from(w * h * channels) == Ok(bytes.len())
        }
        ImageFormat::Png if compressed => {
            bytes.split_first_chunk::<4>().is_some_and(|(len, body)| {
                !body.is_empty()
                    && usize::try_from(u32::from_be_bytes(*len))
                        .is_ok_and(|len| (24..=MAX_IMAGE_BYTES).contains(&len))
            })
        }
        ImageFormat::Png => {
            bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
                && bytes.get(16..20) == Some(w.to_be_bytes().as_slice())
                && bytes.get(20..24) == Some(h.to_be_bytes().as_slice())
        }
        ImageFormat::Jpeg => !compressed && bytes.starts_with(&[0xff, 0xd8]),
        ImageFormat::Sixel | ImageFormat::SixelOpaque => !compressed,
    }
}

fn validate<B: AsRef<[u8]>>(
    sources: &[ImageSource<B>],
    placements: &[ImagePlacement],
) -> Result<(), CapError> {
    let mut sizes = HashMap::new();
    let mut total = 0;
    for source in sources {
        let (w, h) = (source.width, source.height);
        let bytes = source.data.as_ref();
        if source.id == 0
            || !(1..=MAX_IMAGE_EDGE).contains(&w)
            || !(1..=MAX_IMAGE_EDGE).contains(&h)
            || sizes.insert(source.id, (w, h, false)).is_some()
        {
            return Err(CapError::BadNumber {
                field: "image dimensions or id",
            });
        }
        let mut size = bytes.len();
        if let Some(animation) = &source.animation {
            size += animation.checked_size(w, h)?;
        }
        check_len(size)?;
        total += size;
        if total > MAX_TERMINAL_IMAGE_BYTES {
            return Err(too_large(
                "terminal image bytes",
                MAX_TERMINAL_IMAGE_BYTES,
                total,
            ));
        }
        let valid = valid_raster(source.format, source.compressed, w, h, bytes);
        if bytes.is_empty() || !valid {
            return Err(CapError::BadText {
                field: "image source",
            });
        }
    }
    for p in placements {
        let Some((w, h, used)) = sizes.get_mut(&p.source) else {
            return Err(CapError::BadNumber {
                field: "missing image",
            });
        };
        *used = true;
        let bad_crop = p.crop.is_some_and(|[x, y, width, height]| {
            width == 0
                || height == 0
                || x.saturating_add(width) > *w
                || y.saturating_add(height) > *h
        });
        if p.cols == 0
            || p.rows == 0
            || bad_crop
            || p.dest_px
                .is_some_and(|size| size.iter().any(|v| *v == 0 || *v > u32::from(u16::MAX)))
            || p.row.unsigned_abs() > u32::from(u16::MAX)
            || p.col.unsigned_abs() > u32::from(u16::MAX)
        {
            return Err(CapError::BadNumber {
                field: "image placement",
            });
        }
    }
    if sizes.values().any(|v| !v.2) {
        return Err(CapError::BadNumber {
            field: "unplaced image",
        });
    }
    Ok(())
}

impl ImageSnapshot {
    pub(crate) fn validate(&self) -> Result<(), CapError> {
        validate(&self.sources, &self.placements)
    }
}

impl<'de> Deserialize<'de> for ImageSnapshot {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // Borrow directly from the frame. No pixel data is copied until all lengths and references agree.
        type Borrowed<'a> = WireVec<ImageSource<&'a [u8]>, MAX_IMAGE_SOURCES>;
        let (sources, placements): (Borrowed<'de>, WireVec<ImagePlacement, MAX_IMAGE_PLACEMENTS>) =
            Deserialize::deserialize(d)?;
        validate(&sources, &placements).map_err(refusal)?;
        let sources = sources
            .into_iter()
            .map(|s| ImageSource {
                data: ImageBytes(Arc::from(s.data)),
                id: s.id,
                format: s.format,
                width: s.width,
                height: s.height,
                compressed: s.compressed,
                animation: s.animation.map(|a| Box::new(a.into_owned())),
            })
            .collect();
        Ok(Self {
            sources: WireVec::cut(sources),
            placements,
        })
    }
}
