//! JSON persistence adapters for Witty: the store ports of `witty-core`, as versioned JSON files.
//!
//! This crate depends on `witty-core` and `witty-platform` only. It must not depend on the protocol, the GUI, the
//! server or any other adapter.

mod atomic;
mod catalog;
mod client_state;
mod consent;
#[cfg(test)]
mod damaged_tests;
mod git_settings;
mod git_trust;
mod hosting_prefs;
mod layouts;
mod messages;
mod messaging_answers;
mod store;
#[cfg(test)]
mod test_logs;
mod versioned;

pub use catalog::JsonWorkspaceCatalog;
pub use client_state::JsonClientStateStore;
pub use consent::JsonConsentStore;
pub use git_settings::JsonGitSettings;
pub use git_trust::JsonGitTrust;
pub use hosting_prefs::JsonHostingPrefs;
pub use layouts::{JsonLayoutCodec, JsonLayoutStore, decode_layout, encode_layout};
pub use messages::JsonMailboxStore;
pub use messaging_answers::JsonMessagingStore;
pub use store::{JsonSessionStore, MAX_PROFILE_NAME};
