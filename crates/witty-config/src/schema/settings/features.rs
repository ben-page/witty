//! OpenType font features (`[font] features`): one feature's text and its meaning.

/// Most entries in [`FontSettings::features`](super::FontSettings::features).
pub const MAX_FONT_FEATURES: usize = 32;
/// The largest value a feature takes. Fonts number a feature's alternates from 1; none come near this.
const MAX_FEATURE_VALUE: u32 = 999;

/// An OpenType feature and the value it is set to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontFeature {
    /// The feature's four-letter tag, such as `cv01`.
    pub tag: [u8; 4],
    /// 0 turns the feature off, 1 turns it on, and a larger number picks one of its alternates.
    pub value: u32,
}

impl FontFeature {
    /// Reads `tag` or `+tag` (on), `-tag` (off) or `tag=N` (alternate `N`, 0 to 999), where a tag is
    /// four ASCII letters or digits.
    ///
    /// # Errors
    /// Says what a feature looks like when `text` is none.
    pub fn parse(text: &str) -> Result<Self, String> {
        let wrong = || {
            format!(
                "{text:?} is not a font feature: write a tag of four letters or digits as \"cv01\", \
                 \"-ss03\" (off) or \"cv01=2\" (0 to {MAX_FEATURE_VALUE})"
            )
        };
        let (name, value) = if let Some(name) = text.strip_prefix('-') {
            (name, 0)
        } else if let Some(name) = text.strip_prefix('+') {
            (name, 1)
        } else if let Some((name, n)) = text.split_once('=') {
            let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
            let n = n.parse().ok().filter(|n| digits && *n <= MAX_FEATURE_VALUE);
            (name, n.ok_or_else(wrong)?)
        } else {
            (text, 1)
        };
        let tag: [u8; 4] = name.as_bytes().try_into().map_err(|_| wrong())?;
        if !tag.iter().all(u8::is_ascii_alphanumeric) {
            return Err(wrong());
        }
        Ok(Self { tag, value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feature_is_a_tag_with_a_sign_or_a_value() {
        for (text, value) in [
            ("cv01", 1),
            ("+cv01", 1),
            ("-cv01", 0),
            ("cv01=0", 0),
            ("cv01=2", 2),
            ("cv01=999", 999),
        ] {
            let tag = *b"cv01";
            assert_eq!(
                FontFeature::parse(text),
                Ok(FontFeature { tag, value }),
                "{text}"
            );
        }
    }

    #[test]
    fn anything_else_is_refused_by_name() {
        for text in [
            "",
            "-",
            "cv1",
            "cv012",
            "cv01=",
            "cv01=x",
            "cv01=-1",
            "cv01=+1",
            "-cv01=1",
            "cv 1",
            "cv01=1000",
            "cv01=99999999999",
            " cv01",
            "cv0\u{e9}",
            "c\u{e9}1",
        ] {
            let err = FontFeature::parse(text).unwrap_err();
            assert!(
                err.contains(&format!("{text:?} is not a font feature")),
                "{err}"
            );
        }
    }
}
