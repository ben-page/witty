//! The tray's writes to the settings file.

use std::path::PathBuf;

use jetty_config::SettingChange;
use jetty_tray::{ConfigWriter, TrayError};

/// Writes the settings file.
pub(crate) struct FileConfigWriter {
    pub(crate) path: PathBuf,
}

impl ConfigWriter for FileConfigWriter {
    fn hide_permanently(&self) -> Result<(), TrayError> {
        let saved = jetty_config::write_setting(&self.path, &SettingChange::TrayEnabled(false))?;
        if let jetty_config::Saved::Unlocked(reason) = saved {
            tracing::warn!(
                path = %self.path.display(),
                reason = %reason,
                "settings saved without the lock; a concurrent Jetty save may be lost"
            );
        }
        Ok(())
    }
}
