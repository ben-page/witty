//! Validate encoded Kitty sources without decoding their raster in the terminal.
use super::super::ImageFormat;
use super::{Command, Ctx, INVALID, ImageSource, MAX_EDGE, MAX_SOURCE, TOO_BIG, png_size};
use flate2::{Decompress, FlushDecompress};

/// The first 24 bytes are enough to identify PNG and read both dimensions.
/// Bound even empty deflate blocks. The window checks the full stream and S
/// before decoding. Its input is the declared length in big endian and the
/// original zlib bytes, all charged to the terminal source limits.
fn compressed_header(data: &mut Vec<u8>, declared: usize) -> Result<(u32, u32), &'static str> {
    let mut header = [0; 24];
    if declared < header.len() {
        return Err(INVALID);
    }
    if data.len() > MAX_SOURCE - 4 || declared > MAX_SOURCE {
        return Err(TOO_BIG);
    }
    let mut decoder = Decompress::new(true);
    decoder
        .decompress(
            &data[..data.len().min(8192)],
            &mut header,
            FlushDecompress::None,
        )
        .map_err(|_| INVALID)?;
    if decoder.total_out() != 24 {
        return Err(INVALID);
    }
    let size = png_size(&header).ok_or(INVALID)?;
    let prefix = u32::try_from(declared).map_err(|_| TOO_BIG)?.to_be_bytes();
    data.reserve_exact(prefix.len());
    data.splice(0..0, prefix);
    Ok(size)
}

impl Command {
    pub(super) fn finish(&self, ctx: &mut Ctx<'_>, mut data: Vec<u8>) -> Result<(), &'static str> {
        let zipped_png = self.format == 100 && self.compression == b'z';
        if data.is_empty() || (!zipped_png && self.size != 0 && data.len() != self.size) {
            return Err(INVALID);
        }
        let (format, width, height) = match self.format {
            8 => (ImageFormat::Indexed, self.width, self.height),
            16 => (ImageFormat::IndexedAlpha, self.width, self.height),
            24 => (ImageFormat::Rgb, self.width, self.height),
            0 | 32 => (ImageFormat::Rgba, self.width, self.height),
            100 => {
                let (w, h) = if zipped_png {
                    compressed_header(&mut data, self.size)?
                } else {
                    png_size(&data).ok_or(INVALID)?
                };
                (ImageFormat::Png, w, h)
            }
            _ => return Err(INVALID),
        };
        if !(1..=MAX_EDGE).contains(&width) || !(1..=MAX_EDGE).contains(&height) {
            return Err(INVALID);
        }
        let compressed = self.compression == b'z';
        if !compressed && format != ImageFormat::Png {
            let channels = match format {
                ImageFormat::Indexed => 1,
                ImageFormat::IndexedAlpha => 2,
                ImageFormat::Rgb => 3,
                _ => 4,
            };
            if usize::try_from(width * height * channels) != Ok(data.len()) {
                return Err(INVALID);
            }
        }
        if self.action == b'q' {
            return Ok(());
        }
        let src = ImageSource {
            id: 0,
            width,
            height,
            format,
            compressed,
            data: data.into(),
            animation: None,
        };
        if self.action == b'f' {
            return self.patch(ctx, src);
        }
        let rect = if self.action == b'T' {
            Some(self.rect(&src, ctx.state.cell_pixels)?)
        } else {
            None
        };
        if rect.is_none() && self.id == 0 {
            return Ok(());
        }
        self.show(ctx, Some(src), rect)?;
        if self.number != 0 {
            let g = &mut ctx.state.graphics;
            g.numbers.insert(g.generation, self.number);
        }
        Ok(())
    }
}
