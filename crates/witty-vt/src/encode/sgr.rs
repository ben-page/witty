//! Shared SGR encoding for state handoff and status strings.

use super::push_decimal;
use crate::grid::{Attrs, Blink, Color, Style, Underline};

/// The SGR attribute codes, in the order they are written.
const ATTRS: [(Attrs, u32); 7] = [
    (Attrs::BOLD, 1),
    (Attrs::FAINT, 2),
    (Attrs::ITALIC, 3),
    (Attrs::INVERSE, 7),
    (Attrs::HIDDEN, 8),
    (Attrs::STRIKE, 9),
    (Attrs::OVERLINE, 53),
];

/// Writes an SGR body (without CSI) that resets the rendition and sets every part of `style` but its link (SGR keeps the link). At
/// most 26 parameters, under the parser's 32.
pub(crate) fn write_sgr(out: &mut Vec<u8>, style: &Style) {
    let Style {
        fg,
        bg,
        underline_color,
        attrs,
        underline,
        blink,
        link: _,
    } = *style;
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
