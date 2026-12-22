//! OSC 4, 10–12, 104 and 110–112. The reply uses the request's terminator.

use super::Ctx;
use crate::ReplyKind;

pub(crate) fn dispatch(ctx: &mut Ctx<'_>, number: u32, data: &[u8], bel: bool) {
    let mut fields = data.split(|&b| b == b';');
    let mut changed = false;
    match number {
        // A single query can address the entire palette. Limit even repeated
        // queries to that many replies to bound amplification of one OSC.
        4 => {
            for (raw, spec) in
                std::iter::from_fn(|| Some((fields.next()?, fields.next()?))).take(256)
            {
                let Some(i) = index(raw) else { continue };
                if spec == b"?" {
                    let color = ctx.state.colors.indexed(i);
                    reply(ctx, &format!("4;{i}"), color, bel);
                } else if let Some(c) = parse(spec) {
                    changed |= ctx.state.colors.overrides.indexed.insert(i, c) != Some(c);
                }
            }
        }
        10..=12 => {
            for (code, spec) in (number..=12).zip(fields) {
                let slot = (code - 10) as usize;
                if spec == b"?" {
                    let color = ctx.state.colors.dynamic(slot);
                    reply(ctx, &code.to_string(), color, bel);
                } else if let Some(c) = parse(spec) {
                    changed |= ctx.state.colors.overrides.dynamic[slot].replace(c) != Some(c);
                }
            }
        }
        104 if data.is_empty() => {
            let map = &mut ctx.state.colors.overrides.indexed;
            changed = !map.is_empty();
            map.clear();
        }
        104 => {
            for i in fields.filter_map(index) {
                changed |= ctx.state.colors.overrides.indexed.remove(&i).is_some();
            }
        }
        110..=112 if data.is_empty() => {
            changed = ctx.state.colors.overrides.dynamic[(number - 110) as usize]
                .take()
                .is_some();
        }
        _ => {}
    }
    if changed {
        ctx.screen().grid.mark_all();
    }
}

fn index(field: &[u8]) -> Option<u8> {
    if !field.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(field).ok()?.parse().ok()
}

fn reply(ctx: &mut Ctx<'_>, prefix: &str, [r, g, b]: [u8; 3], bel: bool) {
    let end = if bel { "\x07" } else { "\x1b\\" };
    let text = format!("\x1b]{prefix};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}{end}");
    ctx.reply(ReplyKind::Status, text.as_bytes());
}

// XParseColor assigns #RGB's most significant bits, but scales rgb:r/g/b.
fn parse(raw: &[u8]) -> Option<[u8; 3]> {
    if let Some(s) = raw.strip_prefix(b"#") {
        if !matches!(s.len(), 3 | 6 | 9 | 12) {
            return None;
        }
        let n = s.len() / 3;
        let c = |i| component(&s[i * n..(i + 1) * n], false);
        Some([c(0)?, c(1)?, c(2)?])
    } else {
        let mut parts = raw.strip_prefix(b"rgb:")?.split(|&b| b == b'/');
        let mut next = || component(parts.next()?, true);
        let color = [next()?, next()?, next()?];
        parts.next().is_none().then_some(color)
    }
}

fn component(s: &[u8], scale: bool) -> Option<u8> {
    if !(1..=4).contains(&s.len()) || !s.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let value = u32::from_str_radix(std::str::from_utf8(s).ok()?, 16).ok()?;
    let bits = s.len() * 4;
    let high = if scale {
        value * 65535 / ((1 << bits) - 1)
    } else {
        value << (16 - bits)
    };
    u8::try_from(high >> 8).ok()
}
