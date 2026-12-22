//! Resolve image numbers and answer Kitty's feature probes without starting a transfer.
use super::{Command, Ctx, INVALID, MAX_EDGE, MAX_SOURCE};
use crate::ReplyKind;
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

    pub(super) fn reply(&self, ctx: &mut Ctx<'_>, result: Result<(), &'static str>) {
        if (self.id == 0 && self.number == 0)
            || self.quiet >= 2
            || (self.quiet == 1 && result.is_ok())
            || (matches!(self.action, b'd' | b'a') && result.is_ok())
        {
            return;
        }
        let p = if self.placement == 0 {
            String::new()
        } else {
            format!(",p={}", self.placement)
        };
        let id = match (self.id, self.number) {
            (id, 0) => format!("i={id}"),
            (0, number) => format!("I={number}"),
            (id, number) => format!("i={id},I={number}"),
        };
        let r = if matches!(self.action, b'a' | b'f') && self.rows != 0 {
            format!(",r={}", self.rows)
        } else {
            String::new()
        };
        let status = result.err().unwrap_or("OK");
        ctx.reply(
            ReplyKind::Status,
            format!("\x1b_G{id}{p}{r};{status}\x1b\\").as_bytes(),
        );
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
        if matches!(
            action,
            b'T' | b't' | b'p' | b'd' | b'q' | b'f' | b'c' | b'a'
        ) {
            let _ = write!(reply, ",e={}", char::from(action));
            let mut append = |key: char, value: i64| {
                if value != 0 {
                    let _ = write!(reply, ",{key}={value}");
                }
            };
            // Emit parsed values only. Unknown keys or unsupported values are absent.
            if matches!(action, b'T' | b't' | b'q' | b'f') {
                if matches!(self.format, 24 | 100)
                    || (action != b'f' && matches!(self.format, 8 | 16))
                {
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
                if u16::try_from(self.offset[0]).is_ok() {
                    append('X', self.offset[0].into());
                }
                if u16::try_from(self.offset[1]).is_ok() {
                    append('Y', self.offset[1].into());
                }
                append('P', self.parent.into());
                append('Q', self.parent_placement.into());
                append('H', self.delta[0].into());
                append('V', self.delta[1].into());
            }
            if matches!(action, b'a' | b'f' | b'c')
                || (action == b'd' && matches!(self.delete, b'f' | b'F'))
            {
                self.animation_features(&mut append);
            }
            if matches!(action, b'T' | b'p' | b'd') {
                append('p', self.placement.into());
                append('x', self.crop[0].into());
                append('y', self.crop[1].into());
                append('z', self.z.into());
            }
            if action == b'd' && b"AiInNcCpPqQrRxXyYzZfF".contains(&self.delete) {
                let _ = write!(reply, ",d={}", char::from(self.delete));
            }
            if matches!(action, b'T' | b't' | b'q' | b'f') && self.compression == b'z' {
                reply.push_str(",o=z");
            }
        }
        reply.push_str(";OK\x1b\\");
        ctx.reply(ReplyKind::Status, reply.as_bytes());
    }

    fn animation_features(&self, append: &mut impl FnMut(char, i64)) {
        if self.feature == b'a' {
            if self.width <= 3 {
                append('s', self.width.into());
            }
            append('v', self.height.into());
        }
        if usize::from(self.rows) <= super::super::animation::MAX_FRAMES {
            append('r', self.rows.into());
        }
        if self.feature == b'd' {
            return;
        }
        if usize::from(self.cols) <= super::super::animation::MAX_FRAMES {
            append('c', self.cols.into());
        }
        if matches!(self.feature, b'a' | b'f') {
            append('z', self.z.into());
        }
        if self.feature == b'a' {
            return;
        }
        append('x', self.crop[0].into());
        append('y', self.crop[1].into());
        if self.feature == b'c' {
            append('w', self.crop[2].into());
            append('h', self.crop[3].into());
            if self.fixed == 1 {
                append('C', 1);
            }
        }
        if self.feature == b'c' || self.offset[0] == 1 {
            append('X', self.offset[0].into());
        }
        append('Y', self.offset[1].into());
    }
}
