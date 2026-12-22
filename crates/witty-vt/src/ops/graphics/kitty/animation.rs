//! Kitty frame and playback commands. Build each edit against the previous
//! snapshot and publish only after all references, geometry and quotas pass.
//! <https://sw.kovidgoyal.net/kitty/graphics-protocol/#animation>
use super::super::{
    FrameOp, FrameSource, ImageAnimation, ImageFormat, ImageFrame, animation::MAX_FRAMES,
};
use super::{Command, Ctx, INVALID, ImageSource, MAX_SOURCE, MAX_TOTAL, TOO_BIG};
use std::sync::Arc;

const MISSING: &str = "ENOENT:no such image or frame";
type Result<T> = std::result::Result<T, &'static str>;

impl Command {
    fn root<'a>(&self, ctx: &'a Ctx<'_>) -> Result<&'a ImageSource> {
        let g = &ctx.state.graphics;
        let id = g
            .named
            .get(&(ctx.state.screens.kind(), self.id))
            .ok_or(MISSING)?;
        g.sources.get(id).ok_or(MISSING)
    }

    /// Frame numbers in replies identify the new or edited frame, including
    /// when the sender did not assign one. Kitty appends requests past the end.
    pub(super) fn prepare_frame(&mut self, ctx: &Ctx<'_>) -> Result<()> {
        let root = self.root(ctx)?;
        if matches!(
            root.format,
            ImageFormat::Indexed | ImageFormat::IndexedAlpha
        ) || matches!(self.format, 8 | 16)
            || self.offset[0] > 1
        {
            return Err(INVALID);
        }
        let count = root.animation.as_ref().map_or(1, |a| a.frames.len());
        if self.rows == 0 || usize::from(self.rows) > count {
            if count >= MAX_FRAMES {
                return Err(TOO_BIG);
            }
            self.rows = u16::try_from(count + 1).map_err(|_| TOO_BIG)?;
        }
        Ok(())
    }

    pub(super) fn check_pending(&self, ctx: &Ctx<'_>, len: usize) -> Result<()> {
        if self.root(ctx)?.charge() + len > MAX_SOURCE {
            return Err(TOO_BIG);
        }
        Ok(())
    }

    fn update(
        &self,
        ctx: &mut Ctx<'_>,
        change: impl FnOnce(&ImageSource, &mut ImageAnimation) -> Result<()>,
    ) -> Result<()> {
        let root = self.root(ctx)?;
        if matches!(
            root.format,
            ImageFormat::Indexed | ImageFormat::IndexedAlpha
        ) {
            return Err(INVALID);
        }
        let id = root.id;
        let mut next = root
            .animation
            .as_deref()
            .cloned()
            .unwrap_or_else(ImageAnimation::initial);
        change(root, &mut next)?;
        next.compact()?;
        next.revision = next.revision.checked_add(1).ok_or(TOO_BIG)?;
        let before = root.charge();
        let after = root.data.len() + next.charge();
        let g = &mut ctx.state.graphics;
        if after > MAX_SOURCE || g.retained_bytes() - before + after > MAX_TOTAL {
            return Err(TOO_BIG);
        }
        let src = g.sources.get_mut(&id).ok_or(MISSING)?;
        src.animation = Some(Arc::new(next));
        g.bytes = g.bytes - before + after;
        ctx.screen().grid.mark_all();
        Ok(())
    }

    pub(super) fn patch(&self, ctx: &mut Ctx<'_>, pixels: ImageSource) -> Result<()> {
        self.update(ctx, |root, a| {
            let [x, y, ..] = self.crop;
            let (w, h) = (pixels.width, pixels.height);
            check_rect(root, x, y, w, h)?;
            let index = frame_index(self.rows)?;
            let old = a.frames.get(index).copied();
            let mut base = if let Some(frame) = old {
                Some(frame.node)
            } else if self.cols > 0 {
                Some(node(a, self.cols)?)
            } else {
                None
            };
            let replace = self.offset[0] == 1;
            let background = if base.is_none() { self.offset[1] } else { 0 };
            if w == root.width && h == root.height && (replace || pixels.format == ImageFormat::Rgb)
            {
                base = None;
            }
            let op = FrameOp {
                base,
                background,
                at: [x, y],
                replace,
                source: FrameSource::Patch {
                    width: w,
                    height: h,
                    format: pixels.format,
                    compressed: pixels.compressed,
                    data: pixels.data,
                },
            };
            let gap_ms = gap(self.z, old.map_or(40, |f| f.gap_ms));
            let frame = ImageFrame {
                node: push(a, op)?,
                gap_ms,
            };
            if old.is_some() {
                a.frames[index] = frame;
            } else if index == a.frames.len() && index < MAX_FRAMES {
                a.frames.push(frame);
            } else {
                return Err(MISSING);
            }
            Ok(())
        })
    }

    pub(super) fn compose(&self, ctx: &mut Ctx<'_>) -> Result<()> {
        self.update(ctx, |root, a| {
            let source = node(a, self.rows)?;
            let dest = node(a, self.cols)?;
            let [x, y, w, h] = self.crop;
            let [sx, sy] = self.offset;
            let w = if w == 0 { root.width } else { w };
            let h = if h == 0 { root.height } else { h };
            check_rect(root, x, y, w, h)?;
            check_rect(root, sx, sy, w, h)?;
            if self.rows == self.cols && x.abs_diff(sx) < w && y.abs_diff(sy) < h {
                return Err(INVALID);
            }
            let replace = self.fixed == 1;
            let full = replace && w == root.width && h == root.height;
            let op = FrameOp {
                base: (!full).then_some(dest),
                background: 0,
                at: [x, y],
                replace,
                source: FrameSource::Copy {
                    node: source,
                    rect: [sx, sy, w, h],
                },
            };
            let result = push(a, op)?;
            a.frames[frame_index(self.cols)?].node = result;
            Ok(())
        })
    }

    pub(super) fn control(&self, ctx: &mut Ctx<'_>) -> Result<()> {
        self.update(ctx, |_, a| {
            if self.width > 3 {
                return Err(INVALID);
            }
            if self.width != 0 {
                a.state = u8::try_from(self.width).map_err(|_| INVALID)?;
            }
            if self.height != 0 {
                a.loops = self.height;
            }
            if self.rows != 0 && self.z != 0 {
                let frame = a.frames.get_mut(frame_index(self.rows)?).ok_or(MISSING)?;
                frame.gap_ms = gap(self.z, frame.gap_ms);
            }
            if self.cols != 0 {
                node(a, self.cols)?;
                a.current = self.cols - 1;
                a.seek = a.seek.checked_add(1).ok_or(TOO_BIG)?;
            }
            Ok(())
        })
    }

    pub(super) fn delete_frame(&self, ctx: &mut Ctx<'_>) -> Result<()> {
        let Ok(root) = self.root(ctx) else {
            return Ok(());
        };
        if root.animation.as_ref().is_none_or(|a| a.frames.len() == 1) {
            if self.delete == b'F' {
                let id = root.id;
                let g = &mut ctx.state.graphics;
                g.remove(id);
                g.collect(&ctx.state.screens);
                ctx.screen().grid.mark_all();
            }
            return Ok(());
        }
        self.update(ctx, |_, a| {
            let last = u16::try_from(a.frames.len() - 1).map_err(|_| TOO_BIG)?;
            let index = self.rows.saturating_sub(1).min(last);
            a.frames.remove(usize::from(index));
            if a.current > index || a.current == last {
                a.current -= 1;
            }
            Ok(())
        })
    }
}

fn frame_index(number: u16) -> Result<usize> {
    number.checked_sub(1).map(usize::from).ok_or(MISSING)
}

fn node(a: &ImageAnimation, number: u16) -> Result<u16> {
    a.frames
        .get(frame_index(number)?)
        .map(|f| f.node)
        .ok_or(MISSING)
}

fn push(a: &mut ImageAnimation, op: FrameOp) -> Result<u16> {
    a.ops.push(op);
    u16::try_from(a.ops.len()).map_err(|_| TOO_BIG)
}

fn check_rect(root: &ImageSource, x: u32, y: u32, w: u32, h: u32) -> Result<()> {
    if x.saturating_add(w) > root.width || y.saturating_add(h) > root.height {
        return Err(INVALID);
    }
    Ok(())
}

fn gap(z: i32, default: u32) -> u32 {
    if z == 0 {
        default
    } else {
        u32::try_from(z).unwrap_or(0)
    }
}
