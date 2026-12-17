//! The tray's writes to the settings file.

use std::path::PathBuf;

use witty_config::{ConfigError, SettingValue, entry};
use witty_tray::{ConfigWriter, TrayError};

/// The key `hide_permanently` turns off.
const TRAY_ENABLED: &str = "tray.enabled";

/// Writes the settings file.
pub(crate) struct FileConfigWriter {
    pub(crate) path: PathBuf,
}

impl ConfigWriter for FileConfigWriter {
    fn hide_permanently(&self) -> Result<(), TrayError> {
        let entry = entry(TRAY_ENABLED).ok_or_else(|| ConfigError::Edit {
            path: self.path.clone(),
            message: format!("the catalogue has no entry for {TRAY_ENABLED}"),
        })?;
        let edit = entry.edit(&SettingValue::Bool(false));
        let saved = witty_config::write_settings(&self.path, &[edit])?;
        if let witty_config::Saved::Unlocked(reason) = saved {
            tracing::warn!(
                path = %self.path.display(),
                reason = %reason,
                "settings saved without the lock; a concurrent Witty save may be lost"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMENT: &str = "# mine, keep me\n";

    fn writer(dir: &tempfile::TempDir) -> FileConfigWriter {
        FileConfigWriter {
            path: dir.path().join("config.toml"),
        }
    }

    fn tray_enabled(w: &FileConfigWriter) -> bool {
        let text = std::fs::read_to_string(&w.path).expect("the file");
        let loaded = witty_config::load(&w.path, &witty_config::Settings::default());
        assert!(loaded.errors.is_empty(), "{:?}\n{text}", loaded.errors);
        loaded.settings.tray.enabled
    }

    #[test]
    fn hiding_the_tray_writes_tray_enabled_false_and_keeps_comments() {
        let dir = tempfile::tempdir().expect("tempdir");
        let w = writer(&dir);
        std::fs::write(&w.path, format!("{COMMENT}[tray]\nenabled = true\n")).expect("write");
        assert!(tray_enabled(&w));
        w.hide_permanently().expect("hidden");
        assert!(!tray_enabled(&w));
        let text = std::fs::read_to_string(&w.path).expect("read");
        assert!(text.contains(COMMENT), "{text}");
    }

    #[test]
    fn hiding_the_tray_creates_a_missing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let w = writer(&dir);
        assert!(!w.path.exists());
        w.hide_permanently().expect("hidden");
        assert!(!tray_enabled(&w));
    }

    #[test]
    fn hiding_the_tray_is_written_beside_an_error_in_another_table() {
        let dir = tempfile::tempdir().expect("tempdir");
        let w = writer(&dir);
        let text = "[keys]\nnew_tab = \"ctrl+\"\n";
        std::fs::write(&w.path, text).expect("write");
        w.hide_permanently().expect("hidden");
        let after = std::fs::read_to_string(&w.path).expect("read");
        assert!(after.starts_with(text), "{after}");
        assert!(after.contains("enabled = false"), "{after}");
    }
}
