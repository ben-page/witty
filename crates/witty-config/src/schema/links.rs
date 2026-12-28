//! Links (`[links]`).

use serde::Deserialize;

/// Links (`[links]`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct LinksSettings {
    /// Show text links in Witty on Ctrl+click, with an action for the editor.
    pub open_text_file_previews: bool,
    /// Show PNG and JPEG links beside the terminal on Ctrl+click.
    pub open_image_file_previews: bool,
    /// How the external editor opens text files: `"auto"` (find an editor) or a command template whose program is
    /// a plain word and that holds `{file}` as an argument of its own (`{file}`, `{file}:{line}:{col}`,
    /// `--option={file}` or `file://{file}`); other words may hold `{line}` and `{col}`. Default `"auto"`.
    pub editor: String,
    /// With a command template, run it in a new tab even when Witty doesn't know its program as a terminal
    /// editor. No effect with `"auto"`. Default `false`.
    pub editor_in_tab: bool,
}

impl Default for LinksSettings {
    fn default() -> Self {
        Self {
            open_text_file_previews: true,
            open_image_file_previews: true,
            editor: "auto".to_owned(),
            editor_in_tab: false,
        }
    }
}

impl LinksSettings {
    /// Why `editor` is neither `"auto"` nor a usable template, if it is not.
    pub(crate) fn editor_problem(&self) -> Option<String> {
        if self.editor == "auto" {
            return None;
        }
        witty_core::check_editor_template(&self.editor)
            .err()
            .map(|why| format!("links.editor {:?} is refused: {why}", self.editor))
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
    fn links_editor_defaults_to_auto() {
        assert_eq!(Settings::default().links.editor, "auto");
        let (s, errors) = loaded("[font]\nsize_px = 15.0\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(s.links.editor, "auto");
    }

    #[test]
    fn links_editor_accepts_auto_and_templates() {
        for value in ["auto", "nvim +{line} {file}", "code -g {file}:{line}:{col}"] {
            let (s, errors) = loaded(&format!("[links]\neditor = '{value}'\n"));
            assert!(errors.is_empty(), "{value:?}: {errors:?}");
            assert_eq!(s.links.editor, value);
        }
    }

    #[test]
    fn invalid_links_editor_values_are_rejected() {
        for value in [
            "nvim",
            "nvim +{line}",
            "nvim \"{file}",
            "{file}",
            "{line} {file}",
            "",
            "sh -c \"nvim {file}\"",
            "env sh -c \"nvim {file}\"",
            "busybox sh -c \"x {file}\"",
            "env -S \"bash ${O}\" {file}",
        ] {
            let (s, errors) = loaded(&format!("[links]\neditor = '{value}'\n"));
            match errors.as_slice() {
                [ConfigError::Invalid { message, .. }] => {
                    assert!(message.contains("links.editor"), "{message:?}");
                }
                other => panic!("should reject {value:?}, got {other:?}"),
            }
            assert_eq!(s.links, LinksSettings::default(), "the default is kept");
        }
        assert!(!loaded("[links]\nbogus = 1\n").1.is_empty());
    }

    #[test]
    fn a_refused_template_says_why() {
        let text = "[links]\neditor = \"nvim -c 'e {file}'\"\n";
        let (s, errors) = loaded(text);
        let message = match errors.as_slice() {
            [ConfigError::Invalid { message, .. }] => message.clone(),
            other => panic!("expected one links.editor error, got {other:?}"),
        };
        assert!(message.contains("links.editor"), "{message:?}");
        assert!(message.contains("e {file}"), "{message:?}");
        assert!(message.contains("an argument of its own"), "{message:?}");
        assert_eq!(s.links, LinksSettings::default());
        let checked = crate::entry("links.editor")
            .expect("the entry")
            .check(&crate::SettingValue::Str("nvim -c 'e {file}'".into()));
        assert_eq!(checked, Err(message));
    }

    #[test]
    fn links_editor_in_tab_defaults_to_false_and_loads() {
        assert!(!Settings::default().links.editor_in_tab);
        let (s, errors) = loaded("[links]\neditor_in_tab = true\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert!(s.links.editor_in_tab);
        let (s, errors) = loaded("[font]\nsize_px = 15.0\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert!(!s.links.editor_in_tab);
        // A config from before the key: an editor template and no editor_in_tab loads as it did.
        let (s, errors) = loaded("[links]\neditor = 'nvim {file}'\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(s.links.editor, "nvim {file}");
        assert!(!s.links.editor_in_tab);
    }

    #[test]
    fn a_bad_editor_drops_the_whole_links_table() {
        let (s, errors) = loaded("[links]\neditor = 'sh -c x'\neditor_in_tab = true\n");
        match errors.as_slice() {
            [ConfigError::Invalid { message, .. }] => {
                assert!(message.contains("links.editor"), "{message:?}");
            }
            other => panic!("expected one links.editor error, got {other:?}"),
        }
        assert_eq!(s.links, LinksSettings::default());
    }

    #[test]
    fn a_non_boolean_editor_in_tab_is_rejected() {
        let (s, errors) = loaded("[links]\neditor_in_tab = \"yes\"\n");
        match errors.as_slice() {
            [ConfigError::Parse { key: Some(key), .. }] => assert_eq!(key, "links"),
            other => panic!("expected one error costing links, got {other:?}"),
        }
        assert_eq!(s.links, LinksSettings::default());
    }
}
