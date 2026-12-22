//! Kitty graphics direct transfers and placements. No operation opens a file or shared memory.
use super::{
    Ctx, INVALID, ImageFormat, ImagePlacement, ImageSource, MAX_EDGE, MAX_SOURCE, MAX_TOTAL,
    TOO_BIG, install, png_size,
};
use crate::ReplyKind;
use base64::{Engine, engine::general_purpose::STANDARD};

#[derive(Debug, Default)]
struct Command {
    action: u8,
    medium: u8,
    format: u32,
    compression: u8,
    more: u8,
    quiet: u8,
    id: u32,
    placement: u32,
    width: u32,
    height: u32,
    size: usize,
    cols: u16,
    rows: u16,
    fixed: u8,
    virtual_placement: u8,
    z: i32,
    delete: u8,
    crop: [u32; 4],
    offset: [u16; 2],
    unsupported: bool,
}

#[derive(Debug)]
pub(super) struct Transfer {
    command: Command,
    pub(super) data: Vec<u8>,
}

impl Command {
    fn parse(header: &str) -> Option<Self> {
        let mut c = Self::default();
        for field in header.split(',').filter(|f| !f.is_empty()) {
            let (key, value) = field.split_once('=')?;
            let ch = || {
                if value.len() == 1 {
                    value.as_bytes().first().copied()
                } else {
                    None
                }
            };
            match key {
                "a" => c.action = ch()?,
                "t" => c.medium = ch()?,
                "f" => c.format = value.parse().ok()?,
                "o" => c.compression = ch()?,
                "m" => c.more = value.parse().ok()?,
                "q" => c.quiet = value.parse().ok()?,
                "i" => c.id = value.parse().ok()?,
                "p" => c.placement = value.parse().ok()?,
                "s" => c.width = value.parse().ok()?,
                "v" => c.height = value.parse().ok()?,
                "S" => c.size = value.parse().ok()?,
                "c" => c.cols = value.parse().ok()?,
                "r" => c.rows = value.parse().ok()?,
                "C" => c.fixed = value.parse().ok()?,
                "U" => c.virtual_placement = value.parse().ok()?,
                "z" => c.z = value.parse().ok()?,
                "d" => c.delete = ch()?,
                "x" => c.crop[0] = value.parse().ok()?,
                "y" => c.crop[1] = value.parse().ok()?,
                "w" => c.crop[2] = value.parse().ok()?,
                "h" => c.crop[3] = value.parse().ok()?,
                "X" => c.offset[0] = value.parse().ok()?,
                "Y" => c.offset[1] = value.parse().ok()?,
                _ => c.unsupported = true,
            }
        }
        Some(c)
    }

    fn reply(&self, ctx: &mut Ctx<'_>, result: Result<(), &'static str>) {
        if self.id == 0
            || self.quiet >= 2
            || (self.quiet == 1 && result.is_ok())
            || self.action == b'd'
        {
            return;
        }
        let p = if self.placement == 0 {
            String::new()
        } else {
            format!(",p={}", self.placement)
        };
        let status = result.err().unwrap_or("OK");
        ctx.reply(
            ReplyKind::Status,
            format!("\x1b_Gi={}{p};{status}\x1b\\", self.id).as_bytes(),
        );
    }

    fn rect(
        &self,
        src: &ImageSource,
        cell: Option<(u16, u16)>,
    ) -> Result<(u32, ImagePlacement), &'static str> {
        let [x, y, width, height] = self.crop;
        let width = if width == 0 {
            src.width.saturating_sub(x)
        } else {
            width
        };
        let height = if height == 0 {
            src.height.saturating_sub(y)
        } else {
            height
        };
        let width = width.min(src.width.saturating_sub(x));
        let height = height.min(src.height.saturating_sub(y));
        if width == 0
            || height == 0
            || cell.is_some_and(|(cw, ch)| self.offset[0] >= cw || self.offset[1] >= ch)
        {
            return Err(INVALID);
        }
        let crop = (self.crop != [0; 4]).then_some([x, y, width, height]);
        let (cols, rows) = match (self.cols, self.rows) {
            (0, 0) => {
                let (cw, ch) = cell.ok_or("EINVAL:unknown cell size")?;
                let cols = (width + u32::from(self.offset[0])).div_ceil(u32::from(cw));
                let rows = (height + u32::from(self.offset[1])).div_ceil(u32::from(ch));
                (
                    u16::try_from(cols).map_err(|_| TOO_BIG)?,
                    u16::try_from(rows).map_err(|_| TOO_BIG)?,
                )
            }
            (cols, 0) => {
                let (cw, ch) = cell.ok_or(INVALID)?;
                let rows = (u64::from(cols) * u64::from(cw) * u64::from(height))
                    .div_ceil(u64::from(width) * u64::from(ch));
                (cols, u16::try_from(rows).map_err(|_| TOO_BIG)?)
            }
            (0, rows) => {
                let (cw, ch) = cell.ok_or(INVALID)?;
                let cols = (u64::from(rows) * u64::from(ch) * u64::from(width))
                    .div_ceil(u64::from(height) * u64::from(cw));
                (u16::try_from(cols).map_err(|_| TOO_BIG)?, rows)
            }
            pair => pair,
        };
        if u32::from(rows) > MAX_EDGE || u32::from(cols) > MAX_EDGE {
            return Err(TOO_BIG);
        }
        let mut rect = ImagePlacement {
            cols,
            rows,
            crop,
            offset: self.offset,
            z: self.z,
            ..Default::default()
        };
        if self.cols == 0 && self.rows == 0 {
            rect.dest_px = Some([width, height]);
        } else if self.virtual_placement == 0
            && let Some(cell) = cell
        {
            fit(&mut rect, cell, [width, height]).ok_or(TOO_BIG)?;
        }
        Ok((self.placement, rect))
    }

    fn finish(&self, ctx: &mut Ctx<'_>, data: Vec<u8>) -> Result<(), &'static str> {
        if data.is_empty() || (self.size != 0 && data.len() != self.size) {
            return Err(INVALID);
        }
        let (format, width, height) = match self.format {
            24 => (ImageFormat::Rgb, self.width, self.height),
            0 | 32 => (ImageFormat::Rgba, self.width, self.height),
            100 if self.compression == 0 => {
                let (w, h) = png_size(&data).ok_or(INVALID)?;
                (ImageFormat::Png, w, h)
            }
            _ => return Err(INVALID),
        };
        if !(1..=MAX_EDGE).contains(&width) || !(1..=MAX_EDGE).contains(&height) {
            return Err(INVALID);
        }
        let compressed = self.compression == b'z';
        if !compressed && format != ImageFormat::Png {
            let channels = if format == ImageFormat::Rgb { 3 } else { 4 };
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
        };
        let rect = if self.action == b'T' {
            Some(self.rect(&src, ctx.state.cell_pixels)?)
        } else {
            None
        };
        if rect.is_none() && self.id == 0 {
            return Ok(());
        }
        self.show(ctx, Some(src), rect)
    }

    fn show(
        &self,
        ctx: &mut Ctx<'_>,
        source: Option<ImageSource>,
        placement: Option<(u32, ImagePlacement)>,
    ) -> Result<(), &'static str> {
        if self.virtual_placement == 0 {
            return install(ctx, self.id, source, placement, self.fixed == 0);
        }
        let (number, mut rect) = placement.ok_or(INVALID)?;
        if self.id == 0 || self.virtual_placement != 1 {
            return Err(INVALID);
        }
        let g = &ctx.state.graphics;
        if g.virtuals.len() + g.placements.len() >= super::MAX_PLACEMENTS {
            return Err(TOO_BIG);
        }
        install(ctx, self.id, source, None, false)?;
        let g = &mut ctx.state.graphics;
        let id = *g
            .named
            .get(&(ctx.state.screens.kind(), self.id))
            .ok_or(INVALID)?;
        rect.source = id;
        g.virtuals.insert((id, number), rect);
        ctx.screen().grid.mark_all();
        Ok(())
    }

    fn delete(&self, ctx: &mut Ctx<'_>) {
        let screens = &ctx.state.screens;
        let kind = screens.kind();
        let g = &mut ctx.state.graphics;
        let id = g.named.get(&(kind, self.id)).copied();
        let all = matches!(self.delete, 0 | b'a' | b'A');
        if !all && !matches!(self.delete, b'i' | b'I') {
            return;
        }
        g.placements.retain(|p| {
            if all {
                return screens
                    .locate(p.at)
                    .is_none_or(|pt| pt.row + i64::from(p.rect.rows) <= 0);
            }
            Some(p.rect.source) != id || (self.placement != 0 && p.number != self.placement)
        });
        if !all {
            g.virtuals.retain(|(src, number), _| {
                Some(*src) != id || (self.placement != 0 && *number != self.placement)
            });
        }
        if self.delete.is_ascii_uppercase() {
            g.named.retain(|(screen, _), source| {
                *screen != kind
                    || (!all && Some(*source) != id)
                    || g.virtuals
                        .range((*source, 0)..=(*source, u32::MAX))
                        .next()
                        .is_some()
                    || g.placements.iter().any(|p| p.rect.source == *source)
            });
        }
        g.collect(screens);
        ctx.screen().grid.mark_all();
    }
}

impl Transfer {
    fn append(&mut self, ctx: &mut Ctx<'_>, chunk: &str) -> Result<(), &'static str> {
        let c = &self.command;
        if c.unsupported
            || !matches!(c.medium, 0 | b'd')
            || !matches!(c.compression, 0 | b'z')
            || c.fixed > 1
            || c.more > 1
        {
            return Err(INVALID);
        }
        match c.action {
            b'd' if chunk.is_empty() => {
                c.delete(ctx);
                return Ok(());
            }
            b'p' if chunk.is_empty() => {
                let g = &ctx.state.graphics;
                let src = g
                    .named
                    .get(&(ctx.state.screens.kind(), c.id))
                    .and_then(|id| g.sources.get(id))
                    .ok_or("ENOENT:no such image")?;
                let rect = c.rect(src, ctx.state.cell_pixels)?;
                return c.show(ctx, None, Some(rect));
            }
            0 | b'q' | b't' | b'T' => {}
            _ => return Err(INVALID),
        }
        if chunk.len() > 4096 || c.size > MAX_SOURCE || c.width > MAX_EDGE || c.height > MAX_EDGE {
            return Err(TOO_BIG);
        }
        STANDARD
            .decode_vec(chunk, &mut self.data)
            .map_err(|_| INVALID)?;
        if self.data.len() > MAX_SOURCE
            || (c.more == 1 && self.data.len() + ctx.state.graphics.retained_bytes() > MAX_TOTAL)
        {
            return Err(TOO_BIG);
        }
        if c.more == 1 {
            return Ok(());
        }
        c.finish(ctx, std::mem::take(&mut self.data))
    }
}

pub(crate) fn kitty(ctx: &mut Ctx<'_>, data: &[u8]) {
    let Ok(body) = std::str::from_utf8(data) else {
        return;
    };
    let (header, chunk) = body.split_once(';').unwrap_or((body, ""));
    let previous = ctx.state.graphics.pending.take();
    let Some(command) = Command::parse(header) else {
        return;
    };
    let mut transfer = if let Some(mut transfer) = previous
        && header
            .split(',')
            .all(|s| s.starts_with("m=") || s.starts_with("q="))
    {
        transfer.command.more = command.more;
        transfer
    } else {
        if matches!(command.action, 0 | b't' | b'T' | b'q') {
            ctx.state.graphics.prepare_transfer(&ctx.state.screens);
        }
        Transfer {
            command,
            data: Vec::new(),
        }
    };
    let result = transfer.append(ctx, chunk);
    if result.is_ok() && transfer.command.more == 1 {
        ctx.state.graphics.pending = Some(transfer);
    } else {
        transfer.command.reply(ctx, result);
    }
}

/// Fit a Kitty image inside its cell rectangle, preserving the source aspect ratio.
pub(super) fn fit(rect: &mut ImagePlacement, cell: (u16, u16), size: [u32; 2]) -> Option<()> {
    let [width, height] = size.map(u64::from);
    let room_x = u64::from(rect.cols) * u64::from(cell.0) - u64::from(rect.offset[0]);
    let room_y = u64::from(rect.rows) * u64::from(cell.1) - u64::from(rect.offset[1]);
    let draw_x = room_x.min((room_y * width / height).max(1));
    let draw_y = room_y.min((room_x * height / width).max(1));
    rect.dest_px = Some([
        u16::try_from(draw_x).ok()?.into(),
        u16::try_from(draw_y).ok()?.into(),
    ]);
    rect.offset[0] = rect.offset[0].checked_add(u16::try_from((room_x - draw_x) / 2).ok()?)?;
    rect.offset[1] = rect.offset[1].checked_add(u16::try_from((room_y - draw_y) / 2).ok()?)?;
    Some(())
}
