//! Frame buffers and pure pixel diffing.

use std::sync::Arc;
use std::time::Instant;

/// One captured frame, 4 bytes per pixel (`BGRx` or `RGBx`; only equality matters).
///
/// The fields are public, so a frame can be malformed: `stride < width * 4`, or
/// `data` too short to hold every row. Diffing treats a malformed frame exactly
/// like a size mismatch (see [`diff_bbox`] and [`region_differs`]); it never panics.
#[derive(Clone, Debug)]
pub struct Frame {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Bytes per row, including any padding.
    pub stride: u32,
    /// Pixel data, `stride * height` bytes. Shared: cloning a frame copies no pixels.
    pub data: Arc<[u8]>,
    /// When the frame arrived in this process.
    pub captured_at: Instant,
}

impl Frame {
    /// True if `stride >= width * 4` and `data` holds every row's pixel bytes.
    fn is_well_formed(&self) -> bool {
        let row_bytes = u64::from(self.width) * 4;
        if u64::from(self.stride) < row_bytes {
            return false;
        }
        if self.height == 0 {
            return true;
        }
        let needed = u64::from(self.height - 1) * u64::from(self.stride) + row_bytes;
        self.data.len() as u64 >= needed
    }

    /// The pixel bytes of row `y`, excluding stride padding (empty if out of range).
    fn row(&self, y: u32) -> &[u8] {
        let start = y as usize * self.stride as usize;
        self.data
            .get(start..start + self.width as usize * 4)
            .unwrap_or_default()
    }

    /// True if both frames have the same width and height.
    #[must_use]
    pub fn same_size(&self, other: &Frame) -> bool {
        self.width == other.width && self.height == other.height
    }

    /// True if both frames are well formed and have identical dimensions.
    fn comparable(&self, other: &Frame) -> bool {
        self.same_size(other) && self.is_well_formed() && other.is_well_formed()
    }
}

/// An axis-aligned pixel rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
}

impl Region {
    /// Area in pixels.
    #[must_use]
    pub fn area(&self) -> u64 {
        u64::from(self.w) * u64::from(self.h)
    }

    /// True if the two rectangles share at least one pixel (so never if either has no area).
    #[must_use]
    pub fn overlaps(&self, other: &Region) -> bool {
        self.area() > 0
            && other.area() > 0
            && self.x < other.x.saturating_add(other.w)
            && other.x < self.x.saturating_add(self.w)
            && self.y < other.y.saturating_add(other.h)
            && other.y < self.y.saturating_add(self.h)
    }

    /// Smallest rectangle containing both; edges saturate at `u32::MAX`.
    #[must_use]
    pub fn union(&self, other: &Region) -> Region {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self
            .x
            .saturating_add(self.w)
            .max(other.x.saturating_add(other.w));
        let bottom = self
            .y
            .saturating_add(self.h)
            .max(other.y.saturating_add(other.h));
        Region {
            x,
            y,
            w: right - x,
            h: bottom - y,
        }
    }
}

/// `WxH at (x, y)`, as in messages.
impl std::fmt::Display for Region {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{} at ({}, {})", self.w, self.h, self.x, self.y)
    }
}

/// Bounding box of pixels that differ; `None` if identical, if sizes differ,
/// or if either frame is malformed (see [`Frame`]). Strides may differ.
#[must_use]
pub fn diff_bbox(a: &Frame, b: &Frame) -> Option<Region> {
    if !a.comparable(b) {
        return None;
    }
    let mut bbox: Option<(u32, u32, u32, u32)> = None; // x0, y0, x1, y1 (inclusive)
    for y in 0..a.height {
        let (ra, rb) = (a.row(y), b.row(y));
        if ra == rb {
            continue;
        }
        let (pa, _) = ra.as_chunks::<4>();
        let (pb, _) = rb.as_chunks::<4>();
        let cols = || (0..a.width).zip(pa.iter().zip(pb));
        let first = cols().find(|(_, (p, q))| p != q).map(|(x, _)| x);
        let last = cols().rev().find(|(_, (p, q))| p != q).map(|(x, _)| x);
        if let (Some(f), Some(l)) = (first, last) {
            bbox = Some(match bbox {
                None => (f, y, l, y),
                Some((x0, y0, x1, _)) => (x0.min(f), y0, x1.max(l), y),
            });
        }
    }
    bbox.map(|(x0, y0, x1, y1)| Region {
        x: x0,
        y: y0,
        w: x1 - x0 + 1,
        h: y1 - y0 + 1,
    })
}

/// True if any pixel inside `r` differs. Sizes must match and both frames must
/// be well formed (see [`Frame`]), else true. `r` is clamped to the frame
/// bounds, so an empty or fully outside region never differs.
#[must_use]
pub fn region_differs(a: &Frame, b: &Frame, r: Region) -> bool {
    if !a.comparable(b) {
        return true;
    }
    let x0 = r.x.min(a.width) as usize * 4;
    let x1 = r.x.saturating_add(r.w).min(a.width) as usize * 4;
    let y1 = r.y.saturating_add(r.h).min(a.height);
    (r.y.min(a.height)..y1).any(|y| a.row(y).get(x0..x1) != b.row(y).get(x0..x1))
}

#[cfg(test)]
mod tests;
