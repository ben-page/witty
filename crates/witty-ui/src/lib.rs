//! The Witty client window.
//!
//! It reaches the server through `witty-protocol` only, and its file and process effects through ports that
//! `apps/client` fills (ADR-0053). It must not depend on the server, `witty-pty`, `witty-term`, `witty-agents`,
//! `witty-context`, `witty-persist`, `witty-tray` or `witty-dbus` (the desktop's settings come through
//! `witty-platform`'s feature `desktop-settings`).
//!
//! # Models and glue
//! `src/x.rs` is a model: pure, owning its state in private fields, and
//! tested alone, without a window. `src/app/x.rs` is its glue: `impl
//! ClientApp` blocks that call the model's methods and do the egui and
//! connection work. A sibling module cannot write a model's fields, so the
//! compiler holds the split. `app/` also holds the window's drawing helpers
//! and its workers, and a type that needs neither egui nor `ClientApp` lives
//! in `src/`. A module is `pub` only where `apps/client`, the benches or
//! `tests/e2e` name something in it; the rest is exported by `pub use`
//! below, or is private.
//!
//! A file cut along its seams becomes a parent and children in the folder of
//! its name (`x.rs` and `x/`). A child holds `impl` blocks of the parent's
//! types, so their fields stay private; a struct that the parent builds by
//! literal, or whose fields the parent or a test reads, keeps its definition
//! in the parent. The parent re-exports what importers outside the folder
//! name, and its module doc names each child.
//!
//! # Modules
//! The connection state machine (`conn`), key events and paste checks (`input`,
//! `paste_check`), shortcut matching (`shortcuts`), tab branch labels and repo
//! tints (`context`), input routing (`input_router`) over a frame's paired key
//! units (`key_units`), the keyboard mode and who owns the input (`key_mode`),
//! key tap records matched to egui's key events (`key_tags`), the selection
//! model and the window's selection state (`selection`), the pointer's drags,
//! reported presses, click count and wheel remainder (`pointer`), focus reports
//! (`focus_report`), the client's copy of each terminal's screen (`term_view`),
//! the window's mirror of the server's model and its pane layout (`mirror`),
//! input methods (`ime`), tab rows (`tabs::cache::tab_rows_into`), split
//! separators (`panes`), the window icon (`icon`), the scratch terminal's
//! geometry and keyboard target (`scratch`), dragging tabs between windows
//! (`tab_drag`),
//! installed programs for the settings writer (`discovered`),
//! profiles resolved into launches (`profiles`), the menu bar as data with its
//! chord letters (`menus::tree`), menu mode's keys (`menus::mode`), the
//! workspace switcher's rules (`workspaces`), the activity panel's entries, row
//! text and open state (`activity`), the messages between agents (`messages`), the Overview's rows, actions and outcomes
//! (`overview`), the system's fonts for what the chrome's fonts lack
//! (`system_fonts`), the single-line text field (`line_field`) and its text
//! drawn with a preedit (`field_text`), the search bar's query, matches and
//! requests (`search`), select mode's keyboard cursor and selection
//! (`select_mode`), the latency trace's update stamps (`latency`), the window
//! title (`window_title`), the title bar on GNOME (`title_bar`), what a new
//! window shows (`window_target`), the settings in effect with this window's
//! overrides of them (`settings_state`),
//! a launch's handoff to the window used most recently in single window mode
//! (`handoff`, which connects before the window opens), a lost GPU device
//! closing the window with a failure (`device_loss`), the GPU power preference
//! a window asks for (`gpu`), and the link under the pointer with its pill's
//! text (`links`).
//!
//! Smaller models: home-relative paths (`home_path`), the banner's rules (`banner`), the window's life
//! (`window_life`: quitting, detached, the banner's Later), waiting for an
//! activation token (`token_wait`, shared by launches and reveals), a viewport
//! cell (`cell`), chord display text (`chords`), the command table with what
//! the window tells it (`command`), the consent dialog's copy and queue
//! (`consent`), text cut to a width (`elide`, `line_text`) and shown whole under the mouse
//! (`uncut`), when a tooltip may show (`hover`), long text laid out once and kept while it is drawn
//! (`galley_cache`, and for the chrome's own texts `kept_text`),
//! End Workspace's question (`end_workspace`), the Help menu's content (`help`), the tab bar's New
//! button (`new_button`), the command palette (`palette`), what raising a
//! window does (`raise`: summons, the raise plan, a reveal waiting for its
//! token), what Reopen does
//! (`reopen`), the scrollbar's geometry (`scrollbar`), the Settings dialog's
//! draft (`settings_dialog`), tab status markers (`status`), the
//! move offer and where a tab went, as toasts (`toast`), and both window sides of an upgrade,
//! with the port to the keeper, the starter and the `exec` and the text a
//! relaunch carries (`upgrade`, ADR-0037).
//!
//! Ports and the chrome: the window's way to the settings file
//! (`settings_port`), the chrome's fonts, style and colours (`chrome`), the
//! menus and the tab bar's drawing (`menus`, `tabs`), and the eframe app
//! (`app::ClientApp`), which draws grids with `witty-render`; its modules are
//! listed in `app`. Nothing here blocks the UI thread on the socket.
//!
//! In tests only: `layering` (source scans that hold the crate's rules),
//! `test_events` (input events) and `test_frame` (one headless egui frame).
//!
//! # Focus
//! Five things carry the word, and each has one name here.
//!
//! - **Focus**, alone, is the tab's focused terminal: the server's model
//!   (`TabView.focused`, `Mirror::focused`, `FocusDir`).
//! - **The keyboard** is the terminal keystrokes go to (`key_target`): the
//!   focused terminal, or the scratch terminal while it has the keyboard.
//!   Inside the Overview it is on one of the Overview's parts
//!   (`overview::KeyboardAt`).
//! - **Window focus** is the operating system's: the window is the active one
//!   (`WindowFocusReport`, `WindowFocused`).
//! - **A focus report** is what a program is told about its terminal
//!   (`ClientMsg::FocusReport`, `ReportedFocus`).
//! - **Widget focus** is egui's: the widget that holds it (`terminal_widget_id`).
// Tests fill wire structs from `Default` and set the fields a case needs.
#![cfg_attr(test, allow(clippy::field_reassign_with_default))]

mod activity;
mod app;
mod banner;
mod cell;
mod chords;
mod chrome;
mod command;
mod conn;
mod consent;
mod context;
mod device_loss;
mod discovered;
mod elide;
mod end_workspace;
mod field_text;
mod focus_report;
mod galley_cache;
mod gpu;
mod handoff;
mod help;
mod home_path;
mod hover;
mod icon;
mod ime;
mod input;
mod input_router;
mod kept_text;
mod key_mode;
mod key_tags;
mod key_units;
pub mod latency;
#[cfg(test)]
mod layering;
mod line_field;
mod line_text;
mod links;
mod menus;
mod messages;
mod mirror;
mod new_button;
mod overview;
mod palette;
mod panes;
mod paste_check;
mod pointer;
mod profiles;
mod raise;
mod reopen;
mod scratch;
mod scrollbar;
mod search;
mod select_mode;
mod selection;
mod settings_dialog;
mod settings_port;
mod settings_state;
mod shortcuts;
mod status;
mod system_fonts;
mod tab_drag;
mod tabs;
pub mod term_view;
#[cfg(test)]
mod test_events;
#[cfg(test)]
mod test_frame;
mod title_bar;
mod toast;
mod token_wait;
mod uncut;
mod upgrade;
mod window_life;
mod window_target;
mod window_title;
mod workspaces;

pub use app::{
    AppError, AppOptions, ClientApp, EditorVars, OpenWindow, SaveScreenshot, Screenshot,
    WindowLaunch, WindowTarget, first_launch, installed_for_launch, native_options,
};
pub use cell::Cell;
pub use command::{
    Command, CommandId, CommandKind, CommandSpec, LaunchCommand, Offer, PanelItem, SwitcherEntry,
    WindowFacts, WorkspaceChoice, WorkspaceCommand,
};
pub use conn::{
    AWAIT_SERVER, ConnState, Connect, ConnectRequest, Connection, Incoming, ServerStart, StopError,
    UiError, connect_or_start_server, over_socket,
};
// The benches' headless window (`ClientApp::headless`) and its server end: not API.
#[doc(hidden)]
pub use app::HeadlessPorts;
#[doc(hidden)]
pub use conn::Peer;
// The connect at a given path, for `tests/e2e`: not API.
#[doc(hidden)]
pub use conn::connect_or_start_at;
pub use device_loss::WindowFailure;
pub use gpu::{GpuPower, PowerSource};
pub use handoff::{Handoff, PreConnected, hand_off, handoff_request};
pub use ime::PreeditCell;
pub use palette::{PaletteEntry, PaletteRow, PaletteSource, PaletteTarget};
pub use profiles::ProfileSource;
pub use selection::{SelKind, Selection};
pub use settings_port::{LoginReply, SettingsPort};
pub use settings_state::SettingsFileError;
pub use uncut::Uncut;
pub use upgrade::{
    CarriedText, Copied, Handed, NoUpgrade, Relaunch, ServerSeen, TakeOver, UpgradePort,
};
pub use workspaces::WorkspaceSource;

/// The contract suite for the settings port's implementations' tests: the
/// one public path to it.
#[cfg(any(test, feature = "conformance"))]
pub mod conformance {
    pub use crate::settings_port::conformance::{
        PortHarness, settings_port_conformance, stop_with_a_panicking_wake,
    };
}
