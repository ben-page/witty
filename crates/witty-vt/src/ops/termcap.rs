//! XTGETTCAP follows xterm's key and terminal-description queries, without looking up terminfo on the host.

use super::Ctx;
use crate::config::ReplyKind;
use crate::input::{self, Key, KeyEvent, KeyKind, Modifiers, NamedKey};
use crate::state::State;

const MAX_NAMES: usize = 32;
const MAX_REPLY: usize = 4096;
const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// A single reply, stopped at the first unrecognized name. A malformed list yields no reflected bytes.
pub(crate) fn query(ctx: &mut Ctx<'_>, request: &[u8]) {
    let Some(out) = report(ctx.state, request) else {
        ctx.reply(ReplyKind::Capabilities, b"\x1bP0+r\x1b\\");
        return;
    };
    ctx.reply(ReplyKind::Capabilities, &out);
}

fn report(state: &State, request: &[u8]) -> Option<Vec<u8>> {
    let names = request.split(|&b| b == b';');
    for (i, name) in names.clone().enumerate() {
        if i >= MAX_NAMES
            || name.is_empty()
            || !name.len().is_multiple_of(2)
            || !name.iter().all(u8::is_ascii_hexdigit)
        {
            return None;
        }
    }
    let mut out = b"\x1bP1+r".to_vec();
    let mut decoded = Vec::new();
    let mut value = Vec::new();
    for (i, name) in names.enumerate() {
        if i != 0 {
            out.push(b';');
        }
        out.extend_from_slice(name);
        decoded.clear();
        for pair in name.as_chunks::<2>().0 {
            let byte = u8::from_str_radix(str::from_utf8(pair).ok()?, 16).ok()?;
            decoded.push(byte);
        }
        value.clear();
        capability(state, &decoded, &mut value);
        if value.is_empty() {
            if i == 0 {
                out[2] = b'0';
            }
            break;
        }
        if out.len() + 1 + 2 * value.len() + 2 > MAX_REPLY {
            return None;
        }
        out.push(b'=');
        for &byte in &value {
            out.push(HEX[usize::from(byte >> 4)]);
            out.push(HEX[usize::from(byte & 15)]);
        }
    }
    out.extend_from_slice(b"\x1b\\");
    (out.len() <= MAX_REPLY).then_some(out)
}

/// TN is the child's TERM, not the version reply. Encode keys with the active screen's modes.
fn capability(state: &State, name: &[u8], value: &mut Vec<u8>) {
    match name {
        b"TN" | b"name" => value.extend_from_slice(b"xterm-256color"),
        b"Co" | b"colors" => value.extend_from_slice(b"256"),
        b"RGB" => value.push(b'8'),
        _ => {
            let Some(key) = named_key(name) else { return };
            let event = KeyEvent {
                key: Key::Named(key),
                mods: Modifiers::empty(),
                kind: KeyKind::Press,
                text: String::new(),
                shifted: None,
                base_layout: None,
            };
            input::encode_key(&state.modes, state.kitty_flags(), &event, value);
        }
    }
}

fn named_key(name: &[u8]) -> Option<NamedKey> {
    Some(match name {
        b"ku" | b"kcuu1" => NamedKey::Up,
        b"kd" | b"kcud1" => NamedKey::Down,
        b"kl" | b"kcub1" => NamedKey::Left,
        b"kr" | b"kcuf1" => NamedKey::Right,
        b"kh" | b"khome" => NamedKey::Home,
        b"@7" | b"kend" => NamedKey::End,
        b"kP" | b"kpp" => NamedKey::PageUp,
        b"kN" | b"knp" => NamedKey::PageDown,
        b"kI" | b"kich1" => NamedKey::Insert,
        b"kD" | b"kdch1" => NamedKey::Delete,
        b"kb" | b"kbs" => NamedKey::Backspace,
        b"k0" => NamedKey::F(10),
        [b'k', n @ b'1'..=b'9'] => NamedKey::F(n - b'0'),
        [b'k', b'f', digits @ ..]
            if (1..=2).contains(&digits.len())
                && digits[0] != b'0'
                && digits.iter().all(u8::is_ascii_digit) =>
        {
            let n = str::from_utf8(digits).ok()?.parse::<u8>().ok()?;
            if n > 35 {
                return None;
            }
            NamedKey::F(n)
        }
        _ => return None,
    })
}
