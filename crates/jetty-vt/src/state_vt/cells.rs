//! A cell's part of the written bytes: the pen changes before it (SGR, OSC 8) and its character.

use crate::encode::{push_csi, push_decimal};
use crate::grid::{Attrs, Blink, Color, Link, Links, Style, Underline};

/// Makes the target's pen `style`, writing only what changes: an SGR when the rendition differs, an OSC 8 when the
/// link does. `pen` is the target's pen before and after.
pub(super) fn write_pen(out: &mut Vec<u8>, pen: &mut Style, style: &Style, links: &Links) {
    let rendition = |style: &Style| Style {
        link: None,
        ..*style
    };
    if rendition(pen) != rendition(style) {
        write_sgr(out, style);
    }
    if pen.link != style.link {
        write_link(out, style.link.and_then(|id| links.get(id)));
    }
    *pen = *style;
}

/// Writes `c` as UTF-8.
pub(super) fn write_char(out: &mut Vec<u8>, c: char) {
    let mut utf8 = [0; 4];
    out.extend_from_slice(c.encode_utf8(&mut utf8).as_bytes());
}

/// The SGR attribute codes, in the order they are written.
const ATTRS: [(Attrs, u32); 6] = [
    (Attrs::BOLD, 1),
    (Attrs::FAINT, 2),
    (Attrs::ITALIC, 3),
    (Attrs::INVERSE, 7),
    (Attrs::HIDDEN, 8),
    (Attrs::STRIKE, 9),
];

/// Writes one SGR that resets the rendition and sets every part of `style` but its link (SGR keeps the link). At
/// most 25 parameters, under the parser's 32.
fn write_sgr(out: &mut Vec<u8>, style: &Style) {
    let Style {
        fg,
        bg,
        underline_color,
        attrs,
        underline,
        blink,
        link: _,
    } = *style;
    push_csi(out);
    out.push(b'0');
    for (attr, code) in ATTRS {
        if attrs.contains(attr) {
            param(out, code);
        }
    }
    match underline {
        Underline::None => {}
        Underline::Single => param(out, 4),
        Underline::Double => underline_kind(out, 2),
        Underline::Curly => underline_kind(out, 3),
        Underline::Dotted => underline_kind(out, 4),
        Underline::Dashed => underline_kind(out, 5),
    }
    match blink {
        Blink::None => {}
        Blink::Slow => param(out, 5),
        Blink::Rapid => param(out, 6),
    }
    color(out, fg, Some(30));
    color(out, bg, Some(40));
    color(out, underline_color, None);
    out.push(b'm');
}

/// Appends `;n`.
fn param(out: &mut Vec<u8>, n: u32) {
    out.push(b';');
    push_decimal(out, n);
}

/// Appends `;4:kind`, an underline shape.
fn underline_kind(out: &mut Vec<u8>, kind: u32) {
    param(out, 4);
    out.push(b':');
    push_decimal(out, kind);
}

/// Appends a foreground (`base` 30), background (`base` 40) or, with no base, underline color (58). The default
/// writes nothing, after the reset; palette colors 0-15 use the short codes where there are some.
fn color(out: &mut Vec<u8>, color: Color, base: Option<u32>) {
    let extended = base.map_or(58, |base| base + 8);
    match (color, base) {
        (Color::Default, _) => {}
        (Color::Indexed(n @ 0..=7), Some(base)) => param(out, base + u32::from(n)),
        (Color::Indexed(n @ 8..=15), Some(base)) => param(out, base + 60 + u32::from(n - 8)),
        (Color::Indexed(n), _) => {
            for value in [extended, 5, u32::from(n)] {
                param(out, value);
            }
        }
        (Color::Rgb(r, g, b), _) => {
            for value in [extended, 2, u32::from(r), u32::from(g), u32::from(b)] {
                param(out, value);
            }
        }
    }
}

/// Writes an OSC 8 that starts `link`, or ends the current link when `None`.
fn write_link(out: &mut Vec<u8>, link: Option<&Link>) {
    out.extend_from_slice(b"\x1b]8;");
    if let Some(id) = link.and_then(Link::id) {
        out.extend_from_slice(b"id=");
        out.extend_from_slice(id);
    }
    out.push(b';');
    if let Some(link) = link {
        out.extend_from_slice(link.uri().as_bytes());
    }
    out.extend_from_slice(b"\x1b\\");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new attribute flag must get an SGR code here, or the writer would drop it without a sound.
    #[test]
    fn the_sgr_codes_cover_every_attribute() {
        let covered = ATTRS
            .iter()
            .fold(Attrs::empty(), |all, (attr, _)| all | *attr);
        assert_eq!(covered, Attrs::from_bits_truncate(u8::MAX));
    }
}
