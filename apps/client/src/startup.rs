//! The settings for the first workspace, shared by a handoff and a new window.

use std::path::Path;

use witty_config::{Loaded, Settings};
use witty_ui::Connect;

use crate::args::Args;

pub(crate) fn launch_settings(path: &Path, args: &Args, connect: &Connect) -> Loaded {
    let base = Settings::default();
    let mut loaded = witty_config::load(path, &base);
    // Existing workspaces and the Overview don't need a terminal launch.
    // Let the normal scan validate the default against the complete list.
    if loaded.uses_builtin_profiles
        && matches!(
            args.attach,
            witty_protocol::AttachTo::Workspace(_) | witty_protocol::AttachTo::Overview
        )
    {
        loaded.errors.retain(|e| e.key() != Some("default_profile"));
    }
    match witty_ui::installed_for_launch(
        &loaded,
        &args.attach,
        args.profile.as_deref(),
        args.relaunched.is_some(),
        connect,
    ) {
        Some(installed) => witty_config::load_with_installed(path, &base, &installed),
        None => loaded,
    }
}

#[cfg(test)]
mod tests;
