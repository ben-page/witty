//! The X11 activation token's two pure parts: the time a startup-notification ID carries, and the
//! startup-notification messages, cut into the client messages' 20-byte payloads.
//!
//! A startup ID on X11 is by convention `<anything>_TIME<time>`, the time being the X server time of the input that
//! made it (the freedesktop startup-notification spec; winit's IDs are `<hostname><pid>_TIME<time>`). A message is
//! `<kind>: KEY="value" …` and a NUL, sent to the root window as a run of `ClientMessage`s of format 8: the first of
//! type `_NET_STARTUP_INFO_BEGIN`, the rest `_NET_STARTUP_INFO`, 20 bytes each.

/// The bytes of one startup-notification client message.
pub(crate) const CHUNK: usize = 20;

/// The X server time in `token`: the decimal digits after the last `_TIME`, which must run to the end of the token.
/// `None` when there is no `_TIME`, no digit after it, anything but digits after it, a time that overflows `u32`, or
/// a time of 0 (`CurrentTime`, which is no input's time). A Wayland token (no `_TIME`) has none. The raw value is
/// returned even near the `u32` wrap: Witty compares no X server times, the window manager does.
pub fn token_time(token: &str) -> Option<u32> {
    let (_, digits) = token.rsplit_once("_TIME")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|&time| time != 0)
}

/// The startup-notification message `<kind>: KEY="value" …` (each value quoted, with a backslash before `"`, `\`
/// and space inside it) and its NUL, cut into 20-byte payloads, the last zero-padded. A NUL inside a key or value
/// would end the message early, so it is left out.
pub(crate) fn startup_messages(kind: &str, fields: &[(&str, &str)]) -> Vec<[u8; CHUNK]> {
    let mut text = Vec::with_capacity(64);
    text.extend(kind.bytes().filter(|&b| b != 0));
    text.push(b':');
    for (key, value) in fields {
        text.push(b' ');
        text.extend(key.bytes().filter(|&b| b != 0));
        text.extend_from_slice(b"=\"");
        for b in value.bytes().filter(|&b| b != 0) {
            if matches!(b, b'"' | b'\\' | b' ') {
                text.push(b'\\');
            }
            text.push(b);
        }
        text.push(b'"');
    }
    text.push(0);
    text.chunks(CHUNK)
        .map(|part| {
            let mut chunk = [0; CHUNK];
            chunk[..part.len()].copy_from_slice(part);
            chunk
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_the_digits_after_the_last_time_marker() {
        assert_eq!(token_time("host123_TIME4567"), Some(4567));
        assert_eq!(token_time("a_TIME1_TIME99"), Some(99));
        assert_eq!(token_time("h_TIME4294967295"), Some(u32::MAX));
        // A non-ASCII host name (an activation token may hold any printable UTF-8) leaves the suffix intact.
        assert_eq!(token_time("h\u{f4}te-123_TIME4567"), Some(4567));
        assert_eq!(token_time("\u{4e3b}\u{673a}_TIME1"), Some(1));
    }

    #[test]
    fn a_token_without_a_usable_time_has_none() {
        for token in [
            "abc",
            "host_TIME",
            "host_TIME12x",
            "host_TIME0",
            "host_TIME4294967296",
            "host_TIME+12",
            "host_TIME 12",
            // A Wayland token (xdg-activation): opaque, no `_TIME`.
            "1f0c3a9e7b2d4c6a8e0f1a2b3c4d5e6f",
        ] {
            assert_eq!(token_time(token), None, "{token:?}");
        }
    }

    /// The message's text: the chunks joined, up to and with the first NUL.
    fn joined(chunks: &[[u8; CHUNK]]) -> Vec<u8> {
        let all: Vec<u8> = chunks.iter().flatten().copied().collect();
        let end = all
            .iter()
            .position(|&b| b == 0)
            .map_or(all.len(), |i| i + 1);
        all[..end].to_vec()
    }

    #[test]
    fn a_message_quotes_its_values_and_ends_with_a_nul() {
        let chunks = startup_messages("remove", &[("ID", "a b\"c")]);
        assert_eq!(joined(&chunks), b"remove: ID=\"a\\ b\\\"c\"\0");
        let chunks = startup_messages("remove", &[("ID", "back\\slash")]);
        assert_eq!(joined(&chunks), b"remove: ID=\"back\\\\slash\"\0");
    }

    #[test]
    fn a_message_is_cut_into_twenty_byte_chunks_the_last_zero_padded() {
        let chunks = startup_messages(
            "new",
            &[
                ("ID", "witty-tray42_TIME1234"),
                ("NAME", "Witty"),
                ("SCREEN", "0"),
            ],
        );
        let text: &[u8] = b"new: ID=\"witty-tray42_TIME1234\" NAME=\"Witty\" SCREEN=\"0\"\0";
        assert_eq!(joined(&chunks), text);
        assert_eq!(chunks.len(), text.len().div_ceil(CHUNK));
        let tail = &chunks.concat()[text.len()..];
        assert!(tail.iter().all(|&b| b == 0), "padding is zeros: {tail:?}");
        // A message of exactly 20 bytes with its NUL is one chunk.
        let exact = startup_messages("remove", &[("ID", "abcdef")]);
        assert_eq!(joined(&exact), b"remove: ID=\"abcdef\"\0");
        assert_eq!(exact.len(), 1);
    }

    #[test]
    fn a_nul_inside_a_value_is_left_out() {
        let chunks = startup_messages("remove", &[("ID", "a\0b")]);
        assert_eq!(joined(&chunks), b"remove: ID=\"ab\"\0");
    }
}
