//! Immutable animation canvases. Every reference points backwards, including edits
//! that read a rectangle from an earlier version of the same frame.
use super::{
    Arc, CapError, Deserialize, ImageBytes, ImageFormat, Serialize, WireVec, valid_raster,
};

/// A playback snapshot. Frame indices and operation indices are zero-based on the wire.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ImageAnimation<B = ImageBytes> {
    /// Frames in playback order, including the root.
    pub frames: WireVec<ImageFrame, 256>,
    /// Operations in dependency order. Operation i builds canvas i + 1.
    pub ops: WireVec<FrameOp<B>, 256>,
    /// Frame selected by the program.
    pub current: u16,
    /// 1 stops, 2 waits at the last frame for more data, 3 loops.
    pub state: u8,
    /// Kitty loop count. One means forever, larger values mean one fewer cycles.
    pub loops: u32,
    /// Changes on a seek even when the program selects the same frame.
    pub seek: u64,
    /// Changes on any edit to the animation or its playback controls.
    pub revision: u64,
}

/// One entry in the playback order.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageFrame {
    /// Canvas zero is the original image.
    pub node: u16,
    /// Display time in milliseconds, zero to skip during playback.
    pub gap_ms: u32,
}

/// The next immutable canvas, built by replacing or blending one rectangle.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FrameOp<B = ImageBytes> {
    /// Canvas to start from, or a solid background.
    pub base: Option<u16>,
    /// Big-endian RGBA when no base canvas is specified.
    pub background: u32,
    /// Destination in pixels, from the top left.
    pub at: [u32; 2],
    /// Replace pixels instead of blending over them.
    pub replace: bool,
    /// Pixels to apply to the destination.
    pub source: FrameSource<B>,
}

/// A transmitted patch or a region from an earlier canvas.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum FrameSource<B = ImageBytes> {
    /// Direct Kitty frame data.
    Patch {
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
        /// Encoded pixel format.
        format: ImageFormat,
        /// Whether zlib wraps the source, as for a root image.
        compressed: bool,
        /// Shared bytes of the patch.
        data: B,
    },
    /// Copy a rectangle, taking a snapshot before any later edits.
    Copy {
        /// Earlier canvas.
        node: u16,
        /// Source left, top, width and height in pixels.
        rect: [u32; 4],
    },
}

impl<B: AsRef<[u8]>> ImageAnimation<B> {
    pub(super) fn checked_size(&self, w: u32, h: u32) -> Result<usize, CapError> {
        let invalid = || CapError::BadNumber {
            field: "image animation",
        };
        if !(1..=3).contains(&self.state)
            || self.loops == 0
            || usize::from(self.current) >= self.frames.len()
            || self
                .frames
                .iter()
                .any(|f| usize::from(f.node) > self.ops.len())
        {
            return Err(invalid());
        }
        let fits = |x: u32, y: u32, width: u32, height: u32| {
            width > 0 && height > 0 && x.saturating_add(width) <= w && y.saturating_add(height) <= h
        };
        let mut size = 32 + 8 * self.frames.len() + 64 * self.ops.len();
        for (index, op) in self.ops.iter().enumerate() {
            if op.base.is_some_and(|id| usize::from(id) > index) {
                return Err(invalid());
            }
            let (width, height) = match &op.source {
                FrameSource::Patch {
                    width,
                    height,
                    format,
                    compressed,
                    data,
                } => {
                    let bytes = data.as_ref();
                    if !fits(0, 0, *width, *height)
                        || bytes.is_empty()
                        || matches!(
                            format,
                            ImageFormat::Jpeg | ImageFormat::Sixel | ImageFormat::SixelOpaque
                        )
                        || !valid_raster(*format, *compressed, *width, *height, bytes)
                    {
                        return Err(invalid());
                    }
                    size += bytes.len();
                    (*width, *height)
                }
                FrameSource::Copy {
                    node,
                    rect: [x, y, width, height],
                } => {
                    if usize::from(*node) > index || !fits(*x, *y, *width, *height) {
                        return Err(invalid());
                    }
                    (*width, *height)
                }
            };
            if !fits(op.at[0], op.at[1], width, height) {
                return Err(invalid());
            }
        }
        Ok(size)
    }
}

impl ImageAnimation<&[u8]> {
    pub(super) fn into_owned(self) -> ImageAnimation {
        let ops = self
            .ops
            .into_iter()
            .map(|op| FrameOp {
                base: op.base,
                background: op.background,
                at: op.at,
                replace: op.replace,
                source: match op.source {
                    FrameSource::Copy { node, rect } => FrameSource::Copy { node, rect },
                    FrameSource::Patch {
                        width,
                        height,
                        format,
                        compressed,
                        data,
                    } => FrameSource::Patch {
                        width,
                        height,
                        format,
                        compressed,
                        data: ImageBytes(Arc::from(data)),
                    },
                },
            })
            .collect();
        ImageAnimation {
            frames: self.frames,
            ops: WireVec::cut(ops),
            current: self.current,
            state: self.state,
            loops: self.loops,
            seek: self.seek,
            revision: self.revision,
        }
    }
}
