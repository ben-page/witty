//! The tray icon's images, embedded and decoded to the pixels the tray's model holds.

use std::io::Cursor;

use anyhow::Context;

/// The tray icon, full colour, at each size it is sent in; the needs-you count is painted into these (#356).
const ICONS: [(u32, &[u8]); 3] = [
    (
        22,
        include_bytes!("../../../assets/icons/hicolor/22x22/apps/witty.png"),
    ),
    (
        24,
        include_bytes!("../../../assets/icons/hicolor/24x24/apps/witty.png"),
    ),
    (
        32,
        include_bytes!("../../../assets/icons/hicolor/32x32/apps/witty.png"),
    ),
];

/// `png` as a square RGBA pixmap (R G B A per pixel, row by row), as the tray's model holds pixels.
fn rgba_pixmap(png: &[u8]) -> anyhow::Result<(u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(Cursor::new(png));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let mut rgba = vec![0; reader.output_buffer_size().context("image too large")?];
    let info = reader.next_frame(&mut rgba)?;
    anyhow::ensure!(
        info.color_type == png::ColorType::Rgba && info.width == info.height,
        "the icon is not a square RGBA image"
    );
    rgba.truncate(info.buffer_size());
    Ok((info.width, rgba))
}

/// The embedded icons, decoded once; an icon that does not decode is left out (logged).
pub(crate) fn icon_pixmaps() -> Vec<(u32, Vec<u8>)> {
    ICONS
        .iter()
        .filter_map(|(size, png)| {
            rgba_pixmap(png)
                .inspect_err(
                    |e| tracing::warn!(error = %e, size, "an embedded icon did not decode"),
                )
                .ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_icons_decode_to_rgba() {
        let icons = icon_pixmaps();
        assert_eq!(
            icons.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
            [22, 24, 32]
        );
        for (size, rgba) in &icons {
            assert_eq!(rgba.len(), (size * size * 4) as usize);
            let centre = ((size / 2 * size + size / 2) * 4) as usize;
            assert_eq!(
                rgba[centre + 3],
                255,
                "{size} px: opaque at its centre (alpha last; the tray converts to the item's order)"
            );
        }
    }
}
