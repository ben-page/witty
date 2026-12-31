//! The terminal's state: screens, cursor, modes and the state each later feature keeps.

mod charset;
mod command;
mod modes;
mod screen;
mod screens;
mod sync;
mod tabs;
mod title;
mod viewport;

pub use modes::{
    AnsiMode, CursorShape, DecMode, Keypad, KittyFlags, Modes, ModifyOtherKeys, MouseEncoding,
    MouseTracking,
};

pub(crate) use charset::{Charset, Charsets};
pub(crate) use command::{Command, Stage};
pub(crate) use modes::CursorStyle;
pub(crate) use screen::{Cursor, Margins, SavedCursor, Screen};
pub(crate) use screens::Screens;
pub(crate) use sync::SyncState;
pub(crate) use tabs::TabStops;
pub(crate) use title::{MAX_TITLE_BYTES, SavedTitles, TitleState};
pub(crate) use viewport::Viewport;

#[cfg(test)]
pub(crate) use modes::ObservedKitty;
#[cfg(test)]
pub(crate) use screen::ObservedCursor;
#[cfg(test)]
pub(crate) use tabs::ObservedTabs;
#[cfg(test)]
pub(crate) use title::{ObservedTitles, TITLE_STACK_DEPTH};

use std::sync::Arc;

use crate::config::Config;
use crate::grid::{Links, Styles};

/// The modes xterm keeps through a full reset because their defaults come from resources, not from the terminal.
const KEPT_BY_RIS: [DecMode; 2] = [DecMode::AlternateScroll, DecMode::UrgencyOnBell];

/// The longest OSC 7 payload kept as the working folder; a longer one leaves the folder unknown.
pub(crate) const MAX_CWD_BYTES: usize = 4096;

/// Everything a terminal remembers between bytes. Each field is owned by one module; the operations in `ops` take
/// the whole aggregate and touch the parts they need.
#[derive(Debug)]
pub(crate) struct State {
    pub(crate) config: Config,
    /// Cell size of the most recent host resize in physical pixels.
    pub(crate) cell_pixels: Option<(u16, u16)>,
    /// The size changed since the last in-band size report (mode 2048); read only while the mode is on.
    pub(crate) size_report_due: bool,
    pub(crate) graphics: crate::ops::graphics::Graphics,
    pub(crate) colors: crate::colors::Colors,
    pub(crate) screens: Screens,
    /// Terminal-wide: both screens share one set of modes.
    pub(crate) modes: Modes,
    pub(crate) styles: Styles,
    /// The OSC 8 links the styles refer to.
    pub(crate) links: Links,
    pub(crate) cursor_style: CursorStyle,
    /// The host says the next text is from another machine or a container.
    pub(crate) elsewhere: bool,
    /// The shell's current command.
    pub(crate) command: Command,
    /// The last character printed, for `REP`.
    pub(crate) last_printed: Option<char>,
    pub(crate) title: TitleState,
    pub(crate) sync: SyncState,
    pub(crate) viewport: Viewport,
    /// The raw payload of the last OSC 7, shared with the rows the shell marks stamp; `None` when none came, it was
    /// empty or it was over [`MAX_CWD_BYTES`].
    pub(crate) cwd: Option<Arc<[u8]>>,
}

impl State {
    /// The active keyboard flags, accounting for host policy.
    pub(crate) fn kitty_flags(&self) -> KittyFlags {
        if self.config.features.kitty_keyboard {
            self.screens.active().kitty.current()
        } else {
            KittyFlags::empty()
        }
    }

    fn initial_modes(config: &Config) -> Modes {
        let mut modes = Modes::default();
        modes.set_dec(DecMode::Graphemes, config.grapheme_clustering);
        modes
    }

    pub(crate) fn new(config: Config) -> Self {
        Self {
            cell_pixels: None,
            size_report_due: false,
            graphics: crate::ops::graphics::Graphics::default(),
            colors: crate::colors::Colors::default(),
            screens: Screens::new(&config),
            modes: Self::initial_modes(&config),
            styles: Styles::new(),
            links: Links::new(),
            cursor_style: CursorStyle::default(),
            elsewhere: false,
            command: Command::default(),
            last_printed: None,
            title: TitleState::default(),
            sync: SyncState::default(),
            viewport: Viewport::default(),
            cwd: None,
            config,
        }
    }

    pub(crate) fn text_pixels(&self) -> Option<(u32, u32)> {
        let (width, height) = self.cell_pixels?;
        let size = self.config.size;
        Some((
            u32::from(width) * u32::from(size.cols()),
            u32::from(height) * u32::from(size.rows()),
        ))
    }

    /// Resets to the power-on state in place (RIS). Kept: the configuration, and with it the size; the titles and
    /// their stack; the resource-backed modes ([`KEPT_BY_RIS`]); line numbering, which keeps rising.
    /// The host's answer also stays, since the program sending RIS is still in front. Everything else
    /// is as [`State::new`] makes it: both screens blank with the primary active and no scrollback, the other modes,
    /// the styles and their OSC 8 links, the cursor style, `REP`'s character and the viewport at their defaults, and
    /// a synchronized update ended as `?2026l` ends it (the cap, an owed frame and the release count stay, so RIS
    /// cannot extend a hold).
    /// The destructuring names every field, so a field added to `State` must be placed here.
    pub(crate) fn reset(&mut self) {
        let Self {
            config,
            cell_pixels: _,
            size_report_due,
            graphics,
            colors,
            screens,
            modes,
            styles,
            links,
            cursor_style,
            elsewhere: _,
            command,
            last_printed,
            title: _,
            sync,
            viewport,
            cwd,
        } = self;
        *size_report_due = false;
        colors.overrides = crate::ColorOverrides::default();
        screens.reset();
        graphics.reset();
        let kept = KEPT_BY_RIS.map(|mode| (mode, modes.dec(mode)));
        *modes = Self::initial_modes(config);
        for (mode, on) in kept {
            modes.set_dec(mode, on);
        }
        *styles = Styles::new();
        *links = Links::new();
        *cursor_style = CursorStyle::default();
        command.stage = Stage::None;
        *last_printed = None;
        sync.end();
        *viewport = Viewport::default();
        *cwd = None;
    }
}
