//! CLI-backed Git hosting adapters (`gh` for GitHub and `glab` for GitLab) implementing
//! [`witty_core::hosting::HostingProvider`].
//!
//! This crate depends only on `witty-core`, `witty-platform`, `serde`, `serde_json`, `tempfile`,
//! `thiserror`, and `tracing`. It adds zero HTTP, TLS, or OS keyring crates and must not depend
//! on `witty-protocol`, `witty-server`, `witty-git`, `witty-ui`, or `witty-dbus`.

mod github;
mod gitlab;
mod http;
mod runner;

pub use github::GitHubCli;
pub use gitlab::GitLabCli;
pub use runner::CliConfig;
