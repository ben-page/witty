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
                format: match s.format {
                    Format::Indexed => ImageFormat::Indexed,
                    Format::IndexedAlpha => ImageFormat::IndexedAlpha,
                    Format::Rgb => ImageFormat::Rgb,
                    Format::Rgba => ImageFormat::Rgba,
                    Format::Png => ImageFormat::Png,
                    Format::Jpeg => ImageFormat::Jpeg,
                    Format::Sixel => ImageFormat::Sixel,
                    Format::SixelOpaque => ImageFormat::SixelOpaque,
                },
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
