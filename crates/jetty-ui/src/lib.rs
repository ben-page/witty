//! The Jetty client window.
//!
//! Pure client logic, tested without a window: the connection state machine
//! (`conn`), key events and paste checks (`input`), shortcut matching
//! (`shortcuts`), tab branch labels and repo tints (`context`), input routing (`input_router`), keypad records
//! matched to egui's key presses (`key_tags`), the selection model and the
//! window's selection state (`selection`), the pointer's drags, reported
//! presses, click count and wheel remainder (`pointer`), focus reports (`focus_report`), the client's copy of each
//! terminal's screen (`term_view`), the window's mirror of the server's model
//! and its pane layout (`mirror`), input methods (`ime`),
//! tab rows (`tabs::tab_rows_into`), split separators (`panes`), the window icon
//! (`icon`), the scratch terminal's geometry and keyboard target (`scratch`),
//! dragging tabs between windows (`tab_drag`), profiles resolved into launches (`profiles`),
//! the menu bar as data with its chord letters (`menus::tree`), menu mode's
//! keys (`menus::mode`), the workspace switcher's rules (`workspaces`), and the
//! activity panel's entries, row text and open state (`activity`), the
//! Overview's rows, actions and outcomes (`overview`), the search bar's
//! query, matches and requests (`search`), select mode's keyboard
//! cursor and selection (`select_mode`), the latency trace's update
//! stamps (`latency`), the window title (`window_title`), the settings in
//! effect with this window's overrides of them (`window_settings`), a launch's
//! handoff to the window used most recently in single window mode
//! (`handoff`, which connects before the window opens), a lost GPU
//! device closing the window with a failure (`device_loss`), the GPU
//! power preference a window asks for (`gpu`), and the link under the
//! pointer with its pill's text (`links`).
//!
//! On top of that, the egui chrome (`tabs`, `menus`) and the eframe app
//! (`app::ClientApp`), which draws grids with `jetty-render`. Nothing here
//! blocks the UI thread on the socket.
#![forbid(unsafe_code)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![cfg_attr(test, allow(clippy::field_reassign_with_default))]

pub mod activity;
pub mod app;
pub mod chords;
pub mod chrome;
pub mod command;
pub mod conn;
pub mod consent;
pub mod context;
mod device_loss;
mod elide;
pub mod end_workspace;
pub mod focus_report;
mod gpu;
pub mod handoff;
pub mod help;
mod icon;
pub mod ime;
pub mod input;
pub mod input_router;
mod key_mode;
mod key_tags;
mod key_units;
pub mod latency;
#[cfg(test)]
mod layering;
mod links;
pub mod menus;
mod mirror;
pub mod new_button;
pub mod overview;
pub mod palette;
pub mod panes;
pub mod paste_check;
mod pointer;
pub mod profiles;
pub mod scratch;
pub mod scrollbar;
pub mod search;
pub mod select_mode;
pub mod selection;
mod settings_dialog;
pub mod settings_port;
pub mod shortcuts;
pub mod status;
pub mod tab_drag;
pub mod tabs;
pub mod term_view;
#[cfg(test)]
mod test_events;
#[cfg(test)]
mod test_frame;
pub mod toast;
mod window_settings;
pub mod window_title;
pub mod workspaces;

pub use app::{
    AppError, AppOptions, ClientApp, EditorVars, OpenWindow, Screenshot, WindowLaunch,
    WindowTarget, first_launch, native_options,
};
pub use conn::{
    Close, ConnState, Connect, ConnectRequest, Connection, RecvHalf, SendHalf, SocketTransport,
    StopError, Transport, UiError, connect_or_start_server,
};
pub use device_loss::WindowFailure;
pub use gpu::{GpuPower, PowerSource};
pub use handoff::{Handoff, PreConnected, hand_off, handoff_request};
pub use input::{PasteError, check_paste, key_event};
pub use profiles::{ProfileSource, ReopenError, launch_spec, reopen_launch};
pub use selection::{SelKind, Selection};
pub use settings_port::SettingsPort;
pub use shortcuts::match_action;
pub use workspaces::WorkspaceSource;
