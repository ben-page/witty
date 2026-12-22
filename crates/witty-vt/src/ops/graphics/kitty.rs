//! Kitty graphics direct transfers and placements. No operation opens a file or shared memory.
mod animation;
mod delete;
mod query;
mod source;
use super::{
    Ctx, INVALID, ImagePlacement, ImageSource, MAX_EDGE, MAX_SOURCE, MAX_TOTAL, TOO_BIG, install,
    png_size,
};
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
    number: u32,
    feature: u8,
    parent: u32,
    parent_placement: u32,
    delta: [i32; 2],
    hint: u32,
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
    offset: [u32; 2],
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
        let probe =
            header.split(',').any(|f| f.starts_with("e=")) && header.split(',').any(|f| f == "a=q");
        for field in header.split(',').filter(|f| !f.is_empty()) {
            let (key, value) = field.split_once('=')?;
            // A feature probe may ask about valid protocol values outside our narrower
            // geometry. Omit those fields without cancelling an in-flight transfer.
            if c.set(key, value).is_none() && (!probe || matches!(key, "a" | "e" | "i" | "I" | "q"))
            {
                return None;
            }
        }
        Some(c)
    }

    fn set(&mut self, key: &str, value: &str) -> Option<()> {
        let ch = || {
            if value.len() == 1 {
                value.as_bytes().first().copied()
            } else {
                None
            }
        };
        match key {
            "a" => self.action = ch()?,
            "t" => self.medium = ch()?,
            "f" => self.format = value.parse().ok()?,
            "o" => self.compression = ch()?,
            "m" => self.more = value.parse().ok()?,
            "q" => self.quiet = value.parse().ok()?,
            "i" => self.id = value.parse().ok()?,
            "I" => self.number = value.parse().ok()?,
            "e" => self.feature = ch()?,
            "P" => self.parent = value.parse().ok()?,
            "Q" => self.parent_placement = value.parse().ok()?,
            "H" => self.delta[0] = value.parse().ok()?,
            "V" => self.delta[1] = value.parse().ok()?,
            "N" => self.hint = value.parse().ok()?,
            "p" => self.placement = value.parse().ok()?,
            "s" => self.width = value.parse().ok()?,
            "v" => self.height = value.parse().ok()?,
            "S" => self.size = value.parse().ok()?,
            "c" => self.cols = value.parse().ok()?,
            "r" => self.rows = value.parse().ok()?,
            "C" => self.fixed = value.parse().ok()?,
            "U" => self.virtual_placement = value.parse().ok()?,
            "z" => self.z = value.parse().ok()?,
            "d" => self.delete = ch()?,
            "x" => self.crop[0] = value.parse().ok()?,
            "y" => self.crop[1] = value.parse().ok()?,
            "w" => self.crop[2] = value.parse().ok()?,
            "h" => self.crop[3] = value.parse().ok()?,
            "X" => self.offset[0] = value.parse().ok()?,
            "Y" => self.offset[1] = value.parse().ok()?,
            _ => self.unsupported = true,
        }
        Some(())
    }

    fn rect(
        &self,
        src: &ImageSource,
        cell: Option<(u16, u16)>,
    ) -> Result<(u32, ImagePlacement), &'static str> {
        let offset = [
            u16::try_from(self.offset[0]).map_err(|_| INVALID)?,
            u16::try_from(self.offset[1]).map_err(|_| INVALID)?,
        ];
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
            || cell.is_some_and(|(cw, ch)| offset[0] >= cw || offset[1] >= ch)
        {
            return Err(INVALID);
        }
        let crop = (self.crop != [0; 4]).then_some([x, y, width, height]);
        let (cols, rows) = match (self.cols, self.rows) {
            (0, 0) => {
                let (cw, ch) = cell.ok_or("EINVAL:unknown cell size")?;
                let cols = (width + u32::from(offset[0])).div_ceil(u32::from(cw));
                let rows = (height + u32::from(offset[1])).div_ceil(u32::from(ch));
                (
                    u16::try_from(cols).map_err(|_| TOO_BIG)?,
                    u16::try_from(rows).map_err(|_| TOO_BIG)?,
                )
            }
            (cols, 0) => {
                let (cw, ch) = cell.ok_or(INVALID)?;
                let pixels = u64::from(cols) * u64::from(cw) - u64::from(offset[0]);
                let rows = ((pixels * u64::from(height)).div_ceil(u64::from(width))
                    + u64::from(offset[1]))
                .div_ceil(u64::from(ch));
                (cols, u16::try_from(rows).map_err(|_| TOO_BIG)?)
            }
            (0, rows) => {
                let (cw, ch) = cell.ok_or(INVALID)?;
                let pixels = u64::from(rows) * u64::from(ch) - u64::from(offset[1]);
                let cols = ((pixels * u64::from(width)).div_ceil(u64::from(height))
                    + u64::from(offset[0]))
                .div_ceil(u64::from(cw));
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
            offset,
            z: self.z,
            ..Default::default()
        };
        if self.cols == 0 && self.rows == 0 {
            rect.dest_px = Some([width, height]);
        } else if self.virtual_placement == 0
            && let Some(cell) = cell
        {
            fit(&mut rect, cell, [width, height]).ok_or(TOO_BIG)?;
            // Only a two-axis request creates a letterbox. For one axis,
            // the rounded-up cell extent does not re-center the image.
            if self.cols == 0 || self.rows == 0 {
                rect.offset = offset;
            }
        }
        Ok((self.placement, rect))
    }

    fn show(
        &self,
        ctx: &mut Ctx<'_>,
        source: Option<ImageSource>,
        placement: Option<(u32, ImagePlacement)>,
    ) -> Result<(), &'static str> {
        let Some((number, mut rect)) = placement else {
            return install(ctx, self.id, source, None, false);
        };
        let number = if self.id == 0 { 0 } else { number };
        if self.parent == 0 && (self.parent_placement != 0 || self.delta != [0, 0]) {
            return Err(INVALID);
        }
        if self.virtual_placement == 0 && self.parent == 0 {
            return install(ctx, self.id, source, Some((number, rect)), self.fixed == 0);
        }
        if self.virtual_placement != 0
            && (self.id == 0 || self.virtual_placement != 1 || self.parent != 0)
        {
            return Err(INVALID);
        }
        let kind = ctx.state.screens.kind();
        let g = &mut ctx.state.graphics;
        g.collect(&ctx.state.screens);
        if !g.room_for_placement(
            g.named.get(&(kind, self.id)).copied(),
            number,
            source.is_some(),
        ) {
            return Err(TOO_BIG);
        }
        let parent = if self.parent == 0 {
            None
        } else {
            Some(g.parent(
                kind,
                (self.parent, self.parent_placement),
                (self.id, number),
                source.is_some(),
            )?)
        };
        install(ctx, self.id, source, None, false)?;
        let g = &mut ctx.state.graphics;
        let id = if self.id == 0 {
            g.generation
        } else {
            *g.named.get(&(kind, self.id)).ok_or(INVALID)?
        };
        rect.source = id;
        let number = g.placement_key(id, number);
        if let Some(parent) = parent {
            g.relative.push(super::relative::Relative {
                rect,
                number,
                parent,
                delta: self.delta,
                mask: super::mask::Mask::default(),
            });
        } else {
            g.virtuals.insert((id, number), rect);
        }
        ctx.screen().grid.mark_all();
        Ok(())
    }
}

impl Transfer {
    fn append(&mut self, ctx: &mut Ctx<'_>, chunk: &str) -> Result<(), &'static str> {
        let c = &self.command;
        if c.unsupported
            || !matches!(c.medium, 0 | b'd')
            || !matches!(c.compression, 0 | b'z')
            || c.feature != 0
            || c.fixed > 1
            || c.quiet > 2
            || c.more > 1
        {
            return Err(INVALID);
        }
        if c.more == 1 && matches!(c.action, b'd' | b'p' | b'a' | b'c') {
            return Err(INVALID);
        }
        match c.action {
            b'a' if chunk.is_empty() => return c.control(ctx),
            b'c' if chunk.is_empty() => return c.compose(ctx),
            b'd' if chunk.is_empty() && matches!(c.delete, b'f' | b'F') => {
                return c.delete_frame(ctx);
            }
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
            0 | b'q' | b't' | b'T' | b'f' => {}
            _ => return Err(INVALID),
        }
        if chunk.len() > 4096 || c.size > MAX_SOURCE || c.width > MAX_EDGE || c.height > MAX_EDGE {
            return Err(TOO_BIG);
        }
        STANDARD
            .decode_vec(chunk, &mut self.data)
            .map_err(|_| INVALID)?;
        let prefix = if c.format == 100 && c.compression == b'z' {
            4
        } else {
            0
        };
        if self.data.len() + prefix > MAX_SOURCE
            || (c.more == 1
                && self.data.len() + prefix + ctx.state.graphics.retained_bytes() > MAX_TOTAL)
        {
            return Err(TOO_BIG);
        }
        if c.more == 1 {
            if c.action == b'f' {
                c.check_pending(ctx, self.data.len() + prefix)?;
            }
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
    let Some(mut command) = Command::parse(header) else {
        ctx.state.graphics.cancel_kitty();
        return;
    };
    if command.feature != 0 && command.action == b'q' {
        command.query(ctx);
        return;
    }
    let previous = ctx.state.graphics.pending.take();
    let mut transfer = if let Some(mut transfer) = previous
        && header.split(',').all(|s| {
            s.starts_with("m=")
                || s.starts_with("q=")
                || (s == "a=f" && transfer.command.action == b'f')
        }) {
        transfer.command.more = command.more;
        if header.split(',').any(|s| s.starts_with("q=")) {
            transfer.command.quiet = command.quiet;
        }
        transfer
    } else {
        // The full-screen scroll path can evict a parent from history without
        // touching this graph. Reap it before resolving a child's name again.
        if !ctx.state.graphics.relative.is_empty() {
            ctx.state.graphics.collect(&ctx.state.screens);
        }
        if let Err(e) = command.resolve(ctx) {
            command.reply(ctx, Err(e));
            return;
        }
        if command.action == b'f'
            && let Err(e) = command.prepare_frame(ctx)
        {
            command.reply(ctx, Err(e));
            return;
        }
        if matches!(command.action, 0 | b't' | b'T' | b'q' | b'f') {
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
