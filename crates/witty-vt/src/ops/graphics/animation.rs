//! Immutable frame history. Node 0 is the original encoded image, and node n
//! is the result of operation n-1. A later edit or deletion never mutates a
//! canvas another frame was based on. Windows replay the reachable operations.
use super::{ImageFormat, ImageSource, TOO_BIG};
use std::sync::Arc;

pub(super) const MAX_FRAMES: usize = 256;
const MAX_OPS: usize = 256;

/// A frame's current canvas and time before advancing to the next frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageFrame {
    /// Zero denotes the original image, otherwise a one-based operation index.
    pub node: u16,
    /// Milliseconds on screen. A gap of zero skips the frame during playback.
    pub gap_ms: u32,
}

/// Pixels supplied to a single composition operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameSource {
    /// Encoded pixels delivered with the frame command.
    Patch {
        /// Width of the patch in pixels.
        width: u32,
        /// Height of the patch in pixels.
        height: u32,
        /// RGB, RGBA or PNG.
        format: ImageFormat,
        /// Uses the same zlib convention as [`ImageSource::compressed`].
        compressed: bool,
        /// Encoded pixels shared across snapshots.
        data: Arc<[u8]>,
    },
    /// A rectangle from an earlier immutable canvas.
    Copy {
        /// Source node, with zero denoting the original image.
        node: u16,
        /// Left, top, width and height in source pixels.
        rect: [u32; 4],
    },
}

/// A full image-sized canvas obtained by painting one rectangle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameOp {
    /// Start from this earlier canvas, if any.
    pub base: Option<u16>,
    /// Initial RGBA color, most significant byte red, when no base is given.
    pub background: u32,
    /// Destination left and top in pixels.
    pub at: [u32; 2],
    /// Copy pixels directly when true, otherwise alpha blend.
    pub replace: bool,
    /// The pixels to paint.
    pub source: FrameSource,
}

/// A Kitty image's current frame list, canvas history and playback instructions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageAnimation {
    /// Ordered frame list, including the first displayable canvas.
    pub frames: Vec<ImageFrame>,
    /// Operations in dependency order, all referencing only earlier nodes.
    pub ops: Vec<FrameOp>,
    /// Zero-based frame selected by the application.
    pub current: u16,
    /// One stops, two plays through the frames loaded so far, three loops.
    pub state: u8,
    /// Kitty's loop parameter. One means infinite, larger values play one fewer times.
    pub loops: u32,
    /// Advances on each explicit seek, even when the selected index stays the same.
    pub seek: u64,
    /// Increases on each committed edit or control change for this source generation.
    pub revision: u64,
}

impl ImageSource {
    pub(super) fn charge(&self) -> usize {
        self.data.len() + self.animation.as_deref().map_or(0, ImageAnimation::charge)
    }
}

impl ImageAnimation {
    pub(super) fn initial() -> Self {
        Self {
            frames: vec![ImageFrame { node: 0, gap_ms: 0 }],
            ops: Vec::new(),
            current: 0,
            state: 1,
            loops: 1,
            seek: 0,
            revision: 0,
        }
    }

    pub(super) fn charge(&self) -> usize {
        let mut bytes = 32 + 8 * self.frames.len() + 64 * self.ops.len();
        for op in &self.ops {
            if let FrameSource::Patch { data, .. } = &op.source {
                bytes += data.len();
            }
        }
        bytes
    }

    /// Retain dependencies of every frame, including former versions still
    /// used by another frame. A pending edit can add at most one new operation.
    pub(super) fn compact(&mut self) -> Result<(), &'static str> {
        let mut keep = [false; MAX_OPS + 2];
        for frame in &self.frames {
            keep[usize::from(frame.node)] = true;
        }
        for (index, op) in self.ops.iter().enumerate().rev() {
            if !keep[index + 1] {
                continue;
            }
            if let Some(base) = op.base {
                keep[usize::from(base)] = true;
            }
            if let FrameSource::Copy { node, .. } = &op.source {
                keep[usize::from(*node)] = true;
            }
        }
        let mut ids = [0u16; MAX_OPS + 2];
        let mut next = 0u16;
        let mut old = 0;
        self.ops.retain_mut(|op| {
            old += 1;
            if !keep[old] {
                return false;
            }
            next += 1;
            ids[old] = next;
            op.base = op.base.map(|base| ids[usize::from(base)]);
            if let FrameSource::Copy { node, .. } = &mut op.source {
                *node = ids[usize::from(*node)];
            }
            true
        });
        if self.ops.len() > MAX_OPS {
            return Err(TOO_BIG);
        }
        for frame in &mut self.frames {
            frame.node = ids[usize::from(frame.node)];
        }
        Ok(())
    }
}
