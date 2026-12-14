//! The font bundled for tests, and the atlases built on it (`testdata/fonts/`, ADR-0024).

use super::Atlas;
use crate::fallback;
use cosmic_text::fontdb;
use jetty_config::FontSettings;

/// The family of the font bundled for tests: Liberation Mono Regular, in `testdata/fonts/`
/// (ADR-0024). It draws Latin and Hebrew and has no programming ligatures.
pub(crate) const TEST_FAMILY: &str = "Liberation Mono";

/// The font bundled for tests, as its file's bytes.
pub(crate) const TEST_FONT_DATA: &[u8] =
    include_bytes!("../../testdata/fonts/LiberationMono-Regular.ttf");

/// A font database holding only the font bundled for tests.
pub(crate) fn test_font_db() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    db.load_font_data(TEST_FONT_DATA.to_vec());
    db
}

/// The test atlas: [`test_font_db`] alone (no system font is read), `family` as the primary,
/// the default size at scale 1. Panics, naming it, when `family` is not in that database.
pub(crate) fn test_atlas(family: &str) -> Atlas {
    let db = test_font_db();
    assert!(
        fallback::is_installed(&db, family),
        "font family {family:?} is not in the test font database (it holds {TEST_FAMILY:?})"
    );
    let mut font = FontSettings::default();
    font.family = Some(family.to_owned());
    Atlas::with_font_db(db, &font, "Noto Color Emoji", 1.0)
}
