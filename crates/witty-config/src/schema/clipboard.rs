//! What programs may do with the clipboard (`[clipboard]`).

use serde::{Deserialize, Serialize};

/// Whether a program in the focused terminal may replace or clear the
/// clipboard (OSC 52). Programs can never read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ProgramWrites {
    /// Without asking (default).
    #[default]
    Allow,
    /// Ask before each write.
    Ask,
    /// Never.
    Deny,
}

/// What programs may do with the clipboard (`[clipboard]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ClipboardSettings {
    /// Whether programs may write the clipboard. Default [`ProgramWrites::Allow`].
    pub program_writes: ProgramWrites,
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::Settings;
    use crate::schema::settings::parse;

    #[test]
    fn program_writes_defaults_to_allow_and_parses_each_choice() {
        let load = |text: &str| parse(Path::new("config.toml"), text, &Settings::default());
        assert_eq!(
            load("").settings.clipboard.program_writes,
            ProgramWrites::Allow
        );
        for (text, want) in [
            ("allow", ProgramWrites::Allow),
            ("ask", ProgramWrites::Ask),
            ("deny", ProgramWrites::Deny),
        ] {
            let l = load(&format!("[clipboard]\nprogram_writes = \"{text}\"\n"));
            assert!(l.errors.is_empty(), "{:?}", l.errors);
            assert_eq!(l.settings.clipboard.program_writes, want);
        }
        for bad in ["program_writes = \"always\"", "bogus = 1"] {
            assert!(!load(&format!("[clipboard]\n{bad}\n")).errors.is_empty());
        }
    }
}
