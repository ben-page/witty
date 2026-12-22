//! OSC 1337 inline images. Only direct, bounded PNG or JPEG data is accepted.
//! The filename is inert. A missing inline flag never requests a download.

use base64::{Engine, engine::general_purpose::STANDARD};

use super::{
    Ctx, ImageFormat, ImagePlacement, ImageSource, MAX_EDGE, MAX_SOURCE, MAX_TOTAL, install,
    png_size,
};

#[derive(Debug, Default)]
pub(super) struct Transfer {
    width: Unit,
    height: Unit,
    preserve: bool,
    size: Option<usize>,
    hint: Option<ImageFormat>,
    data: Vec<u8>,
    // FilePart may split the stream at any base64 character.
    tail: Vec<u8>,
    padded: bool,
}

#[derive(Clone, Copy, Debug, Default)]
enum Unit {
    #[default]
    Auto,
    Cells(u32),
    Pixels(u32),
    Percent(u32),
}

impl Unit {
    fn parse(value: &str) -> Option<Self> {
        if value == "auto" {
            return Some(Self::Auto);
        }
        let positive = |v: &str| v.parse::<u32>().ok().filter(|&n| n > 0);
        Some(if let Some(v) = value.strip_suffix("px") {
            Self::Pixels(positive(v)?)
        } else if let Some(v) = value.strip_suffix('%') {
            Self::Percent(positive(v)?)
        } else {
            Self::Cells(positive(value)?)
        })
    }

    fn pixels(self, cell: u16, cells: u16) -> Option<u64> {
        let cell = u64::from(cell);
        match self {
            Self::Auto => None,
            Self::Cells(n) => Some(u64::from(n) * cell),
            Self::Pixels(n) => Some(u64::from(n)),
            Self::Percent(n) => Some((u64::from(n) * u64::from(cells) * cell).div_ceil(100)),
        }
    }
}

impl Transfer {
    pub(super) fn len(&self) -> usize {
        self.data.len() + self.tail.len()
    }

    fn new(args: &[u8]) -> Option<Self> {
        if args.len() > 4096 {
            return None;
        }
        let (mut width, mut height, mut preserve, mut inline, mut size) =
            (None, None, None, None, None);
        let mut hint = None;
        for arg in std::str::from_utf8(args).ok()?.split(';') {
            let (key, value) = arg.split_once('=')?;
            match key {
                "inline" if inline.is_none() => inline = Some(value),
                "size" if size.is_none() => size = Some(value.parse::<usize>().ok()?),
                "width" if width.is_none() => width = Some(Unit::parse(value)?),
                "height" if height.is_none() => height = Some(Unit::parse(value)?),
                "preserveAspectRatio" if preserve.is_none() => {
                    preserve = Some(match value {
                        "0" => false,
                        "1" => true,
                        _ => return None,
                    });
                }
                "type" if hint.is_none() => {
                    hint = Some(match value {
                        "png" | "image/png" => ImageFormat::Png,
                        "jpg" | "jpeg" | "image/jpeg" => ImageFormat::Jpeg,
                        _ => return None,
                    });
                }
                "mode" if value == "regular" => (),
                "name" => (),
                _ => return None,
            }
        }
        if inline != Some("1") || size.is_some_and(|n| n == 0 || n > MAX_SOURCE) {
            return None;
        }
        Some(Self {
            width: width.unwrap_or_default(),
            height: height.unwrap_or_default(),
            preserve: preserve.unwrap_or(true),
            size,
            hint,
            ..Self::default()
        })
    }

    fn append(&mut self, mut part: &[u8], available: usize) -> Option<()> {
        if part.is_empty() || self.padded {
            return None;
        }
        let limit = self.size.unwrap_or(MAX_SOURCE).min(available);
        if !self.tail.is_empty() {
            let take = (4 - self.tail.len()).min(part.len());
            self.tail.extend_from_slice(&part[..take]);
            part = &part[take..];
            if self.tail.len() == 4 {
                let quartet = std::mem::take(&mut self.tail);
                self.decode(&quartet, limit)?;
            }
        }
        let (groups, tail) = part.split_at(part.len() / 4 * 4);
        if !groups.is_empty() {
            self.decode(groups, limit)?;
        }
        if self.padded && !tail.is_empty() {
            return None;
        }
        self.tail.extend_from_slice(tail);
        (self.len() <= available).then_some(())
    }

    fn decode(&mut self, groups: &[u8], limit: usize) -> Option<()> {
        let padding = usize::from(groups.ends_with(b"=")) + usize::from(groups.ends_with(b"=="));
        if self.padded || self.data.len() + groups.len() / 4 * 3 - padding > limit {
            return None;
        }
        STANDARD.decode_vec(groups, &mut self.data).ok()?;
        self.padded = padding != 0;
        Some(())
    }

    fn finish(self, ctx: &mut Ctx<'_>) -> Option<()> {
        if !self.tail.is_empty() || self.size.is_some_and(|n| n != self.data.len()) {
            return None;
        }
        let (format, (width, height)) = if self.data.ends_with(b"\0\0\0\0IEND\xaeB`\x82") {
            (ImageFormat::Png, png_size(&self.data)?)
        } else {
            (ImageFormat::Jpeg, jpeg_size(&self.data)?)
        };
        if self.hint.is_some_and(|hint| hint != format)
            || !(1..=MAX_EDGE).contains(&width)
            || !(1..=MAX_EDGE).contains(&height)
        {
            return None;
        }
        let rect = self.rect(ctx, u64::from(width), u64::from(height))?;
        let src = ImageSource {
            id: 0,
            width,
            height,
            format,
            compressed: false,
            data: self.data.into(),
            animation: None,
        };
        install(ctx, 0, Some(src), Some((0, rect)), true).ok()
    }

    fn rect(&self, ctx: &Ctx<'_>, w: u64, h: u64) -> Option<ImagePlacement> {
        let grid = ctx.state.screens.active().grid.size();
        // Two explicit cell dimensions with stretching need no host pixel metrics.
        let (cw, ch) = match (ctx.state.cell_pixels, self.width, self.height) {
            (Some(cell), _, _) => cell,
            (None, Unit::Cells(_), Unit::Cells(_)) if !self.preserve => (1, 1),
            _ => return None,
        };
        let width = self.width.pixels(cw, grid.cols());
        let height = self.height.pixels(ch, grid.rows());
        let (width, height) = match (width, height) {
            (None, None) => (w, h),
            (Some(x), Some(y)) if !self.preserve => (x, y),
            (Some(x), Some(y)) if x.checked_mul(h)? > y.checked_mul(w)? => {
                (y.checked_mul(w)?.div_ceil(h), y)
            }
            (Some(x), _) => (x, x.checked_mul(h)?.div_ceil(w)),
            (None, Some(y)) => (y.checked_mul(w)?.div_ceil(h), y),
        };
        let cols = width.div_ceil(u64::from(cw));
        let rows = height.div_ceil(u64::from(ch));
        if cols > u64::from(MAX_EDGE) || rows > u64::from(MAX_EDGE) {
            return None;
        }
        // Only cursor movement rounds up to whole cells. Retain the fitted
        // pixels whenever filling the last cell would stretch the image.
        let pixel_size = matches!(
            (self.width, self.height),
            (Unit::Auto, Unit::Auto) | (Unit::Pixels(_), _) | (_, Unit::Pixels(_))
        );
        let dest_px =
            if pixel_size || width != cols * u64::from(cw) || height != rows * u64::from(ch) {
                Some([
                    u16::try_from(width).ok()?.into(),
                    u16::try_from(height).ok()?.into(),
                ])
            } else {
                None
            };
        Some(ImagePlacement {
            dest_px,
            cols: u16::try_from(cols).ok()?,
            rows: u16::try_from(rows).ok()?,
            ..ImagePlacement::default()
        })
    }
}

// Read only the JPEG frame header. The window validates and decodes the image.
fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    let mut rest = data.strip_prefix(b"\xff\xd8")?.strip_suffix(b"\xff\xd9")?;
    loop {
        rest = rest.strip_prefix(b"\xff")?;
        while rest.starts_with(b"\xff") {
            rest = &rest[1..];
        }
        let &kind = rest.split_off_first()?;
        let length = usize::from(u16::from_be_bytes(rest.get(..2)?.try_into().ok()?));
        if length < 2 || matches!(kind, 0xda | 0xd9) {
            return None;
        }
        let segment = rest.split_off(..length)?;
        if matches!(kind, 0xc0..=0xc2) {
            let h = u16::from_be_bytes(segment.get(3..5)?.try_into().ok()?);
            let w = u16::from_be_bytes(segment.get(5..7)?.try_into().ok()?);
            return Some((w.into(), h.into()));
        }
    }
}

pub(crate) fn iterm(ctx: &mut Ctx<'_>, payload: &[u8]) {
    let previous = ctx.state.graphics.iterm.take();
    if payload.starts_with(b"File=") || payload.starts_with(b"MultipartFile=") {
        ctx.state.graphics.prepare_transfer(&ctx.state.screens);
    }
    let available = MAX_TOTAL.saturating_sub(ctx.state.graphics.retained_bytes());
    if let Some(file) = payload.strip_prefix(b"File=") {
        if let Some(at) = file.iter().position(|&b| b == b':')
            && let Some(mut image) = Transfer::new(&file[..at])
            && image.append(&file[at + 1..], available).is_some()
        {
            image.finish(ctx);
        }
    } else if let Some(args) = payload.strip_prefix(b"MultipartFile=") {
        ctx.state.graphics.iterm = Transfer::new(args);
    } else if let Some(part) = payload.strip_prefix(b"FilePart=") {
        ctx.state.graphics.iterm = previous.and_then(|mut image| {
            image.append(part, available)?;
            Some(image)
        });
    } else if payload == b"FileEnd"
        && let Some(image) = previous
    {
        image.finish(ctx);
    }
}
