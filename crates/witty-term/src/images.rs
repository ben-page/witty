//! Map engine image placements to the wire without copying any source data.

use witty_protocol::{
    ImageBytes, ImageFormat, ImagePlacement, ImageSnapshot, ImageSource, WireVec,
};
use witty_vt::ImageFormat as Format;

pub(crate) fn to_wire(snapshot: witty_vt::ImageSnapshot) -> Option<Box<ImageSnapshot>> {
    if snapshot.placements.is_empty() {
        return None;
    }
    let sources = snapshot
        .sources
        .into_iter()
        .map(|s| {
            Some(ImageSource {
                id: s.id,
                format: format(s.format),
                animation: s.animation.as_deref().map(animation).transpose().ok()?,
                width: s.width,
                height: s.height,
                compressed: s.compressed,
                data: ImageBytes::try_new(s.data).ok()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let placements = snapshot
        .placements
        .into_iter()
        .map(|p| ImagePlacement {
            source: p.source,
            row: p.row,
            col: p.col,
            cols: p.cols,
            rows: p.rows,
            z: p.z,
            crop: p.crop,
            offset: p.offset,
            dest_px: p.dest_px,
        })
        .collect();
    Some(Box::new(ImageSnapshot {
        sources: WireVec::try_new(sources).ok()?,
        placements: WireVec::try_new(placements).ok()?,
    }))
}

fn format(f: Format) -> ImageFormat {
    match f {
        Format::Indexed => ImageFormat::Indexed,
        Format::IndexedAlpha => ImageFormat::IndexedAlpha,
        Format::Rgb => ImageFormat::Rgb,
        Format::Rgba => ImageFormat::Rgba,
        Format::Png => ImageFormat::Png,
        Format::Jpeg => ImageFormat::Jpeg,
        Format::Sixel => ImageFormat::Sixel,
        Format::SixelOpaque => ImageFormat::SixelOpaque,
    }
}

fn operation(op: &witty_vt::FrameOp) -> Result<witty_protocol::FrameOp, witty_protocol::CapError> {
    use witty_protocol::{FrameOp, FrameSource};
    use witty_vt::FrameSource as Source;
    Ok(FrameOp {
        base: op.base,
        background: op.background,
        at: op.at,
        replace: op.replace,
        source: match &op.source {
            Source::Patch {
                width,
                height,
                format: f,
                compressed,
                data,
            } => FrameSource::Patch {
                width: *width,
                height: *height,
                format: format(*f),
                compressed: *compressed,
                data: ImageBytes::try_new(data.clone())?,
            },
            Source::Copy { node, rect } => FrameSource::Copy {
                node: *node,
                rect: *rect,
            },
        },
    })
}

fn animation(
    a: &witty_vt::ImageAnimation,
) -> Result<Box<witty_protocol::ImageAnimation>, witty_protocol::CapError> {
    use witty_protocol::{ImageAnimation, ImageFrame};
    let frames = a
        .frames
        .iter()
        .map(|f| ImageFrame {
            node: f.node,
            gap_ms: f.gap_ms,
        })
        .collect();
    let ops = a.ops.iter().map(operation).collect::<Result<Vec<_>, _>>()?;
    Ok(Box::new(ImageAnimation {
        frames: WireVec::try_new(frames)?,
        ops: WireVec::try_new(ops)?,
        current: a.current,
        state: a.state,
        loops: a.loops,
        seek: a.seek,
        revision: a.revision,
    }))
}
