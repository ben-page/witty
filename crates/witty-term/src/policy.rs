//! Witty's policy for one engine: what it answers, and which replies it may send.

use crate::ports::EmulatorSettings;
use witty_vt::{Config, Identity, ReplyKind, ReplyKinds, Size};

/// The engine configuration for a terminal of `cols` x `rows` with its launch settings.
///
/// Without a client-side kitty encoder (`kitty_keyboard` false) the engine neither tracks the
/// protocol's flags nor answers `CSI ? u`, so a program probing for it sees a terminal without it.
#[must_use]
pub(crate) fn engine_config(cols: u16, rows: u16, settings: EmulatorSettings) -> Config {
    let mut config = Config::new(Size::new(cols, rows));
    config.scrollback = settings.scrollback;
    config.grapheme_clustering = settings.grapheme_clustering;
    config.identity = Identity::default();
    let replies = ReplyKinds::V1_DEFAULT
        .with(ReplyKind::Version)
        .with(ReplyKind::Capabilities);
    config.replies = if settings.kitty_keyboard {
        replies
    } else {
        replies.without(ReplyKind::KittyKeyboard)
    };
    config.features.kitty_keyboard = settings.kitty_keyboard;
    config
}

#[cfg(test)]
mod tests {
    use witty_vt::{ReplyKind, ReplyKinds};

    use super::{EmulatorSettings, engine_config};

    #[test]
    fn engine_config_is_wittys_policy() {
        let c = engine_config(
            80,
            24,
            EmulatorSettings {
                scrollback: 100,
                kitty_keyboard: false,
                ..EmulatorSettings::default()
            },
        );
        assert_eq!((c.size.cols(), c.size.rows(), c.scrollback), (80, 24, 100));
        assert_eq!(c.identity.da1, vec![62, 4, 22]);
        let enabled = ReplyKinds::V1_DEFAULT
            .with(ReplyKind::Version)
            .with(ReplyKind::Capabilities);
        assert_eq!(c.replies, enabled.without(ReplyKind::KittyKeyboard));
        assert!(!c.features.kitty_keyboard);
        let k = engine_config(80, 24, EmulatorSettings::default());
        assert_eq!(k.replies, enabled);
        assert!(k.features.kitty_keyboard);
    }
}
