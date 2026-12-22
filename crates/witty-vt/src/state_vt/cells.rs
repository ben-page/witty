//! A cell's part of the written bytes: the pen changes before it (SGR, OSC 8) and its character.

use crate::encode::{push_csi, write_sgr};
use crate::grid::{Link, Links, Style};

/// Makes the target's pen `style`, writing only what changes: an SGR when the rendition differs, an OSC 8 when the
/// link does. `pen` is the target's pen before and after.
pub(super) fn write_pen(out: &mut Vec<u8>, pen: &mut Style, style: &Style, links: &Links) {
    let rendition = |style: &Style| Style {
        link: None,
        ..*style
    };
    if rendition(pen) != rendition(style) {
        push_csi(out);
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
