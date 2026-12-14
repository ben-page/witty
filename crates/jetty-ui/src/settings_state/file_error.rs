//! One error from the config file's last load, with the key it cost.

use jetty_config::ConfigError;

/// An error of the config file's last load: the text the banner and the
/// notice show (the [`ConfigError`]'s `Display`, with its line and column)
/// and the top-level key it is about, which a page reads to refuse edits
/// of a table whose file text did not load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsFileError {
    key: Option<String>,
    text: String,
}

impl SettingsFileError {
    /// The top-level key the error is about ([`ConfigError::key`]); `None`
    /// when it is not about one key.
    #[must_use]
    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// The error's text, as the banner shows it.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl From<&ConfigError> for SettingsFileError {
    fn from(e: &ConfigError) -> Self {
        Self {
            key: e.key().map(str::to_owned),
            text: e.to_string(),
        }
    }
}

/// An error with no key, for a test to set up.
#[cfg(test)]
impl From<&str> for SettingsFileError {
    fn from(text: &str) -> Self {
        Self {
            key: None,
            text: text.to_owned(),
        }
    }
}

/// Whether any of `errors` is about the top-level key `key`.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the Shortcuts page reads it (plan task 6)")
)]
pub(crate) fn has_error_in(errors: &[SettingsFileError], key: &str) -> bool {
    errors.iter().any(|e| e.key() == Some(key))
}
