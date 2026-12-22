//! The DCS table. APC graphics use their own parser callbacks. PM and SOS are ignored.

use super::Hooked;
use crate::config::ReplyKind;
use crate::ops::{Ctx, reply, sync, termcap};
use crate::parser::{Sequence, StringEnd};

/// Bound the data of an unfinished query. NUL marks a rejected request through handoff, without replaying a BEL.
const MAX_QUERY: usize = 512;

impl Hooked {
    pub(super) fn put(&mut self, byte: u8) {
        let (Self::StatusString(body) | Self::Capabilities(body)) = self else {
            return;
        };
        if body.first() == Some(&0) {
            return;
        }
        if !(0x20..=0x7e).contains(&byte) || body.len() == MAX_QUERY {
            body.clear();
            body.push(0);
        } else {
            body.push(byte);
        }
    }

    pub(crate) fn pending(&self) -> &[u8] {
        match self {
            Self::StatusString(body) | Self::Capabilities(body) => body,
            _ => &[],
        }
    }
}

/// Matches a DCS header against the table.
pub(super) fn hook(ctx: &Ctx<'_>, header: &Sequence<'_>) -> Hooked {
    match (
        header.marker,
        header.intermediates,
        header.final_byte,
        header.params.value(0),
    ) {
        (Some(b'='), [], b's', number @ (1 | 2)) => Hooked::Iterm2Sync { begin: number == 1 },
        (None, [], b'q', _) => Hooked::Sixel,
        (None, [b'$'], b'q', _)
            if header.params.is_empty()
                && ctx.state.config.replies.contains(ReplyKind::ModeReport) =>
        {
            Hooked::StatusString(Vec::new())
        }
        (None, [b'+'], b'q', _)
            if header.params.is_empty()
                && ctx.state.config.replies.contains(ReplyKind::Capabilities) =>
        {
            Hooked::Capabilities(Vec::new())
        }
        _ => Hooked::None,
    }
}

/// Acts on the DCS that ended. Only a string ended by ST acts; a cancelled one does nothing.
pub(super) fn unhook(ctx: &mut Ctx<'_>, hooked: Hooked, end: StringEnd) {
    if hooked == Hooked::Sixel {
        crate::ops::graphics::end_sixel(ctx, end == StringEnd::St);
    }
    if end != StringEnd::St {
        return;
    }
    match hooked {
        Hooked::Iterm2Sync { begin } => sync::iterm2_sync(ctx, begin),
        Hooked::StatusString(body) => reply::status_string(ctx, &body),
        Hooked::Capabilities(body) => termcap::query(ctx, &body),
        Hooked::Sixel | Hooked::None => {}
    }
}
