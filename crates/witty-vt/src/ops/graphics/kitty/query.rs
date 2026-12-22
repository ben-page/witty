//! Resolve image numbers and answer Kitty's feature probes without starting a transfer.
use super::{Command, Ctx, INVALID, MAX_EDGE, MAX_SOURCE, ReplyKind};
use std::fmt::Write as _;

impl Command {
    pub(super) fn resolve(&mut self, ctx: &mut Ctx<'_>) -> Result<(), &'static str> {
        if self.number == 0 {
            return Ok(());
        }
        if self.id != 0 || self.action == b'q' {
            return Err(INVALID);
        }
        let g = &mut ctx.state.graphics;
        let screen = ctx.state.screens.kind();
        if matches!(self.action, 0 | b'T' | b't') {
            // At most MAX_SOURCES IDs are taken. Only the completed transfer publishes this one.
            loop {
                g.assigned = g.assigned.wrapping_add(1).max(1);
                if !g.named.contains_key(&(screen, g.assigned)) {
                    self.id = g.assigned;
                    break;
                }
            }
        } else {
            self.id = g
                .named
                .iter()
                .filter(|((kind, _), source)| {
                    *kind == screen && g.numbers.get(source) == Some(&self.number)
                })
                .max_by_key(|(_, source)| *source)
                .map_or(0, |((_, id), _)| *id);
        }
        Ok(())
    }

    pub(super) fn query(&self, ctx: &mut Ctx<'_>) {
        if self.id == 0 || self.number != 0 {
            self.reply(ctx, Err(INVALID));
            return;
        }
        if self.quiet != 0 {
            return;
        }
        let mut reply = format!("\x1b_Gi={}", self.id);
        let action = self.feature;
        if matches!(action, b'T' | b't' | b'p' | b'd' | b'q') {
            let _ = write!(reply, ",e={}", char::from(action));
            let mut append = |key: char, value: i64| {
                if value != 0 {
                    let _ = write!(reply, ",{key}={value}");
                }
            };
            // Emit parsed values only. Unknown keys or unsupported values are absent.
            if matches!(action, b'T' | b't' | b'q') {
                if matches!(self.format, 8 | 16 | 24 | 100) {
                    append('f', self.format.into());
                }
                if self.width <= MAX_EDGE {
                    append('s', self.width.into());
                }
                if self.height <= MAX_EDGE {
                    append('v', self.height.into());
                }
                if self.size <= MAX_SOURCE {
                    append('S', i64::try_from(self.size).unwrap_or_default());
                }
                if self.hint == 1 {
                    append('N', 1);
                }
            }
            if matches!(action, b'T' | b'p') {
                if self.fixed == 1 {
                    append('C', 1);
                }
                if self.virtual_placement == 1 {
                    append('U', 1);
                }
                if u32::from(self.cols) <= MAX_EDGE {
                    append('c', self.cols.into());
                }
                if u32::from(self.rows) <= MAX_EDGE {
                    append('r', self.rows.into());
                }
                append('w', self.crop[2].into());
                append('h', self.crop[3].into());
                append('X', self.offset[0].into());
                append('Y', self.offset[1].into());
                append('P', self.parent.into());
                append('Q', self.parent_placement.into());
                append('H', self.delta[0].into());
                append('V', self.delta[1].into());
            }
            if !matches!(action, b't' | b'q') {
                append('p', self.placement.into());
                append('x', self.crop[0].into());
                append('y', self.crop[1].into());
                append('z', self.z.into());
            }
            if action == b'd' && b"AiInNcCpPqQrRxXyYzZ".contains(&self.delete) {
                let _ = write!(reply, ",d={}", char::from(self.delete));
            }
            if matches!(action, b'T' | b't' | b'q') && self.compression == b'z' {
                reply.push_str(",o=z");
            }
        }
        reply.push_str(";OK\x1b\\");
        ctx.reply(ReplyKind::Status, reply.as_bytes());
    }
}
