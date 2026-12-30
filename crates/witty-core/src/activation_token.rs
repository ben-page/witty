//! The desktop activation token rule, the one every hop applies (the wire protocol, `witty-platform`, `witty-dbus`).
//!
//! A token is the right to raise a window, passed literally through env vars, X properties, D-Bus and the log. It
//! is 1 to [`MAX_ACTIVATION_TOKEN`] bytes of UTF-8 (winit's X11 startup IDs begin with the host name, which need not
//! be ASCII), with no whitespace, no control character and no Unicode "format" character (category Cf: zero-width
//! and bidirectional controls, which would make a logged token read as something it is not). Unassigned and
//! private-use code points are allowed: they are inert, and a table of assigned ones would go stale.

/// The longest activation token, in bytes.
pub const MAX_ACTIVATION_TOKEN: usize = 256;

/// Whether `token` meets the activation token rule (see the module docs).
#[must_use]
pub fn valid_activation_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_ACTIVATION_TOKEN
        && token
            .chars()
            .all(|c| !c.is_whitespace() && !c.is_control() && !is_format(c))
}

/// Whether `c` is a Unicode "format" character (general category Cf), by the Unicode 16 ranges. `std` has no test
/// for it.
pub(crate) fn is_format(c: char) -> bool {
    matches!(u32::from(c),
        0xAD
        | 0x600..=0x605
        | 0x61C
        | 0x6DD
        | 0x70F
        | 0x890..=0x891
        | 0x8E2
        | 0x180E
        | 0x200B..=0x200F
        | 0x202A..=0x202E
        | 0x2060..=0x2064
        | 0x2066..=0x206F
        | 0xFEFF
        | 0xFFF9..=0xFFFB
        | 0x110BD
        | 0x110CD
        | 0x13430..=0x1343F
        | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A
        | 0xE0001
        | 0xE0020..=0xE007F)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_text_of_any_script_within_the_cap_is_valid() {
        for good in [
            "kwin-535",
            "host_TIME1",
            "h\u{f4}te-123_TIME4567",
            "\u{4e3b}\u{673a}-9_TIME1",
            "\u{1f980}host_TIME2",
        ] {
            assert!(valid_activation_token(good), "{good:?}");
        }
    }

    #[test]
    fn the_cap_counts_bytes_not_chars() {
        let at_cap = "\u{e9}".repeat(MAX_ACTIVATION_TOKEN / 2);
        assert_eq!(at_cap.len(), MAX_ACTIVATION_TOKEN);
        assert!(valid_activation_token(&at_cap));
        assert!(!valid_activation_token(&format!("{at_cap}a")));
        // 85 three-byte chars and one ASCII byte: 256 bytes; one more char makes 259.
        let cjk = "\u{4e3b}".repeat(85) + "a";
        assert_eq!(cjk.len(), MAX_ACTIVATION_TOKEN);
        assert!(valid_activation_token(&cjk));
        assert!(!valid_activation_token(&format!("{cjk}\u{4e3b}")));
    }

    #[test]
    fn every_format_range_is_refused_at_both_ends() {
        let ranges: [(u32, u32); 21] = [
            (0xAD, 0xAD),
            (0x600, 0x605),
            (0x61C, 0x61C),
            (0x6DD, 0x6DD),
            (0x70F, 0x70F),
            (0x890, 0x891),
            (0x8E2, 0x8E2),
            (0x180E, 0x180E),
            (0x200B, 0x200F),
            (0x202A, 0x202E),
            (0x2060, 0x2064),
            (0x2066, 0x206F),
            (0xFEFF, 0xFEFF),
            (0xFFF9, 0xFFFB),
            (0x110BD, 0x110BD),
            (0x110CD, 0x110CD),
            (0x13430, 0x1343F),
            (0x1BCA0, 0x1BCA3),
            (0x1D173, 0x1D17A),
            (0xE0001, 0xE0001),
            (0xE0020, 0xE007F),
        ];
        for (first, last) in ranges {
            for code in first..=last {
                let c = char::from_u32(code).expect("a scalar value");
                assert!(!valid_activation_token(&format!("a{c}b")), "U+{code:04X}");
            }
        }
        // Just outside the ends of the multi-code-point ranges: allowed.
        for code in [
            0x5FF,
            0x606,
            0x7FF_u32,
            0x892,
            0x2065,
            0x2070,
            0xFFF8,
            0xFFFC,
            0x1343F + 1,
            0xE001F,
            0xE0080,
        ] {
            let c = char::from_u32(code).expect("a scalar value");
            let text = format!("a{c}b");
            assert_eq!(
                valid_activation_token(&text),
                !c.is_control() && !c.is_whitespace(),
                "U+{code:04X}"
            );
        }
    }

    #[test]
    fn empty_space_control_and_format_characters_are_refused() {
        assert!(!valid_activation_token(""));
        for bad in [
            " ",
            "a b",
            "a\tb",
            "a\nb",
            "a\0b",
            "\u{7f}",
            "\u{85}",
            "\u{a0}",
            "\u{2028}",
            "\u{202e}",
            "a\u{200b}",
            "\u{feff}a",
            "a\u{ad}",
            "a\u{2066}",
            "a\u{e0001}",
        ] {
            assert!(!valid_activation_token(bad), "{bad:?}");
        }
    }
}
