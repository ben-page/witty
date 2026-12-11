//! Paste confirmation and trim (`[paste]`).

use serde::Deserialize;

/// The largest `[paste] confirm_over_kib`, in KiB.
pub const MAX_CONFIRM_OVER_KIB: u32 = 10240;

/// When a paste asks first, and what it trims (`[paste]`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct PasteSettings {
    /// Ask before a multi-line paste into a program that has not turned on
    /// bracketed paste. Default `true`.
    pub confirm_line_breaks: bool,
    /// Ask before a paste over this many KiB; 0 turns the check off, at most
    /// [`MAX_CONFIRM_OVER_KIB`]. Default 64.
    pub confirm_over_kib: u32,
    /// Paste a text that ends in exactly one line break, and holds no other,
    /// without it. Default `true`.
    pub trim_final_line_break: bool,
}

impl Default for PasteSettings {
    fn default() -> Self {
        Self {
            confirm_line_breaks: true,
            confirm_over_kib: 64,
            trim_final_line_break: true,
        }
    }
}

impl PasteSettings {
    /// Why `confirm_over_kib` breaks its limit, if it does.
    pub(crate) fn confirm_over_kib_problem(&self) -> Option<String> {
        (self.confirm_over_kib > MAX_CONFIRM_OVER_KIB).then(|| {
            format!(
                "paste.confirm_over_kib {} exceeds the maximum of {MAX_CONFIRM_OVER_KIB}",
                self.confirm_over_kib
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::schema::settings::parse;
    use crate::{ConfigError, Settings};

    /// The settings `text` loads to, and its errors.
    fn loaded(text: &str) -> (Settings, Vec<ConfigError>) {
        let l = parse(Path::new("config.toml"), text, &Settings::default());
        (l.settings, l.errors)
    }

    #[test]
    fn defaults_ask_and_trim() {
        assert_eq!(
            Settings::default().paste,
            PasteSettings {
                confirm_line_breaks: true,
                confirm_over_kib: 64,
                trim_final_line_break: true,
            }
        );
    }

    #[test]
    fn paste_section_parses() {
        let (s, errors) = loaded(
            "[paste]\nconfirm_line_breaks = false\nconfirm_over_kib = 0\ntrim_final_line_break = false\n",
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert!(!s.paste.confirm_line_breaks);
        assert_eq!(s.paste.confirm_over_kib, 0);
        assert!(!s.paste.trim_final_line_break);
    }

    #[test]
    fn confirm_over_kib_above_the_cap_is_an_error() {
        let (s, errors) = loaded("[paste]\nconfirm_over_kib = 10240\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(s.paste.confirm_over_kib, 10240);
        let (s, errors) = loaded("[paste]\nconfirm_over_kib = 10241\n");
        let text = format!("{errors:?}");
        assert!(text.contains("paste.confirm_over_kib"), "{text}");
        assert_eq!(s.paste, PasteSettings::default(), "the default is kept");
    }

    #[test]
    fn unknown_paste_key_is_an_error() {
        assert!(!loaded("[paste]\nbogus = 1\n").1.is_empty());
    }
}
