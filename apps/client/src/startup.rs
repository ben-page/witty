//! The settings for the first workspace, shared by a handoff and a new window.

use std::path::Path;

use witty_config::{Loaded, Settings};
use witty_ui::Connect;

use crate::args::Args;

pub(crate) fn launch_settings(path: &Path, args: &Args, connect: &Connect) -> Loaded {
    let base = Settings::default();
    let loaded = witty_config::load(path, &base);
    match witty_ui::installed_for_launch(
        &loaded,
        &args.attach,
        args.profile.as_deref(),
        args.relaunched.is_some(),
        connect,
    ) {
        Some(installed) => witty_config::load_with_installed(path, &base, &installed),
        // The normal scan will validate built-ins for a window that has no scan yet.
        None => loaded.defer_builtin_default(),
    }
}

#[cfg(test)]
mod tests;
