//! The settings file's errors: logged, and as the settings notice knows them.

use jetty_tray::SettingsError;

/// Logs each error in the settings file at `warn`, with the key it cost
/// (the error's text carries its line and column).
pub(crate) fn warn_settings_errors(errors: &[jetty_config::ConfigError]) {
    for e in errors {
        tracing::warn!(key = e.key().unwrap_or("(whole file)"), error = %e, "settings file error");
    }
}

/// Each error as the settings notice knows it.
pub(crate) fn settings_errors(errors: &[jetty_config::ConfigError]) -> Vec<SettingsError> {
    errors.iter().map(SettingsError::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_config::Settings;

    #[test]
    fn settings_errors_are_the_errors_in_file_order() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "no_such_key = 1\nanother_bad_key = 2\n").expect("write");
        let loaded = jetty_config::load(&path, &Settings::default());
        assert_eq!(loaded.errors.len(), 2, "two bad keys, two errors");
        let texts: Vec<String> = settings_errors(&loaded.errors)
            .iter()
            .map(|e| e.text().to_owned())
            .collect();
        assert_eq!(
            texts,
            [
                "1:1: unknown setting `no_such_key`; it is ignored",
                "2:1: unknown setting `another_bad_key`; it is ignored",
            ],
            "each error with its place and without the path, in file order"
        );
    }
}
