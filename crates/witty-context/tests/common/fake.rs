//! Helpers for the fake-git tests.

use std::path::Path;
use std::time::Duration;

use witty_context::GitProvider;
use witty_core::{Branch, ContextFact, ContextProvider, ContextRetry};

use super::{canon, given};

/// A folder `root` holding a git dir `root/.git` whose `HEAD` is `head`.
pub fn fake_repo(tmp: &Path, name: &str, head: &str) -> (String, String) {
    let root = tmp.join(name);
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/HEAD"), head).unwrap();
    let root = canon(&root);
    let git_dir = format!("{root}/.git");
    (root, git_dir)
}

/// Shell that prints the five-line discovery of a worktree at `root`.
pub fn discovery(root: &str, git_dir: &str) -> String {
    format!("printf '%s\\n' '{git_dir}' '{git_dir}' false true '{root}'")
}

pub fn branch(p: &mut GitProvider, cwd: &str) -> Branch {
    match p.resolve(&given(cwd)) {
        Ok(Some(ContextFact::Git(g))) => g.branch,
        other => panic!("no git context for {cwd}: {other:?}"),
    }
}

/// An unknown answer with `n` milliseconds left.
pub fn unknown(n: u64) -> Result<Option<ContextFact>, ContextRetry> {
    Err(ContextRetry { after: ms(n) })
}

pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}
