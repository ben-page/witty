//! Initializing or cloning has no parent repository authorization. Reserve a private,
//! new directory atomically, then run Git inside it with discovery stopped at its parent.
//! Never run setup in an existing directory. After a failure, remove only the directory
//! reserved here, and only while it is empty.

use crate::{
    Git,
    manage::destination,
    write::{create as command, recent},
};
use std::{fs, os::unix::fs::DirBuilderExt as _, path::Path};
use witty_core::git::{
    manage::valid_name,
    remote::Request,
    write::{self, Control, Preview, Problem, Success},
};

type Key = (u64, u64);

fn directory(path: &Path) -> Result<Key, Problem> {
    let meta = path.symlink_metadata().map_err(|_| Problem::stale())?;
    if !meta.is_dir() || path.canonicalize().ok().as_deref() != Some(path) {
        return Err(Problem::stale());
    }
    Ok(witty_platform::file_identity(&meta))
}

struct Target<'a> {
    folder: &'a str,
    source: Option<&'a str>,
    branch: &'a str,
    parent: &'a Path,
    key: Key,
}

impl<'a> Target<'a> {
    fn checked(request: &'a write::Request) -> Result<Self, Problem> {
        let write::Request::Remote(remote) = request else {
            return Err(Problem::invalid());
        };
        let Request::New {
            path,
            source,
            branch,
        } = remote.as_ref()
        else {
            return Err(Problem::invalid());
        };
        if !branch.is_empty() && !valid_name(branch) {
            return Err(Problem::new("Enter a short, valid Git branch name."));
        }
        if let Some(url) = source {
            super::validate_url(url)?;
        }
        let parent = Path::new(path).parent().ok_or_else(Problem::invalid)?;
        // Git reads a colon-separated ceiling list on Unix. An ambiguous component
        // would allow a containing repository to influence this operation.
        if !parent.is_absolute() || parent.as_os_str().as_encoded_bytes().contains(&b':') {
            return Err(Problem::new(
                "Choose an absolute parent folder without a colon.",
            ));
        }
        destination(path)?;
        Ok(Self {
            folder: path,
            source: source.as_deref(),
            branch,
            parent,
            key: directory(parent)?,
        })
    }

    fn plan(&self) -> Result<Preview, Problem> {
        let proof = destination(self.folder)?;
        let (title, confirm, note) = if let Some(source) = self.source {
            (
                "Clone repository",
                "Clone",
                format!(
                    "Clone from {source}\nGit will contact this source and check out its files. Configured helpers and hooks may run."
                ),
            )
        } else {
            (
                "Initialize repository",
                "Initialize",
                "Create an empty repository. Git will use the configured templates.".into(),
            )
        };
        let branch = if self.branch.is_empty() {
            "Git default"
        } else {
            self.branch
        };
        Ok(Preview {
            title: title.into(),
            confirm: confirm.into(),
            description: format!(
                "New folder   {}\nBranch   {branch}\n\n{note}\nA failed attempt may leave files in the new folder.",
                self.folder
            ),
            proof,
            ..Preview::default()
        })
    }

    fn reserve(&self) -> Result<Key, Problem> {
        if directory(self.parent)? != self.key {
            return Err(Problem::stale());
        }
        fs::DirBuilder::new().mode(0o700).create(self.folder).map_err(|_|Problem::new(
            "Could not reserve the destination. Check permissions and choose a folder that does not exist."
        ))?;
        let key = directory(Path::new(self.folder))?;
        self.empty(key)?;
        Ok(key)
    }

    fn empty(&self, key: Key) -> Result<(), Problem> {
        if directory(self.parent)? != self.key
            || directory(Path::new(self.folder))? != key
            || fs::read_dir(self.folder)
                .map_err(|_| Problem::stale())?
                .next()
                .is_some()
        {
            return Err(Problem::new(
                "The newly reserved folder changed. Inspect it before retrying.",
            ));
        }
        Ok(())
    }

    /// Removes the reserved folder if it is still that one and empty. `remove_dir` itself refuses one with files.
    fn release(&self, key: Key) -> bool {
        self.empty(key).is_ok() && fs::remove_dir(self.folder).is_ok()
    }

    fn setup(&self, git: &Git, c: &dyn Control, key: Key) -> Result<(), Problem> {
        if c.cancelled() {
            return Err(Problem::new("Cancelled before running Git."));
        }
        let mut args = if let Some(url) = self.source {
            // --get-url only expands configured insteadOf rules and does not contact a peer.
            // Reject redirects to *any* unreviewed destination, including embedded credentials.
            let effective = command(git, self.folder, &["ls-remote", "--get-url", "--", url], c)?;
            if effective.cut || effective.stdout.strip_suffix(b"\n") != Some(url.as_bytes()) {
                return Err(Problem::new(
                    "Git configuration rewrites this address. Review the URL rewrite before cloning.",
                ));
            }
            let mut args = vec!["clone", "--quiet", "--no-local"];
            if !self.branch.is_empty() {
                args.extend(["--branch", self.branch]);
            }
            args.extend(["--", url]);
            args
        } else {
            let mut args = vec!["init", "--quiet"];
            if !self.branch.is_empty() {
                args.extend(["--initial-branch", self.branch]);
            }
            args.push("--");
            args
        };
        args.push(".");
        c.progress(if self.source.is_some() {
            "Cloning repository…"
        } else {
            "Initializing repository…"
        });
        self.empty(key)?;
        command(git, self.folder, &args, c)?;
        self.verify(git, c, key)
    }

    fn verify(&self, git: &Git, c: &dyn Control, key: Key) -> Result<(), Problem> {
        let mismatch = || {
            Problem::uncertain(
                "Git finished, but the new checkout could not be verified. Inspect the destination and branch.",
            )
        };
        let root = Path::new(self.folder);
        if directory(root).ok() != Some(key) || directory(&root.join(".git")).is_err() {
            return Err(mismatch());
        }
        if !self.branch.is_empty() {
            // Git also accepts a tag with --branch. Do not report a detached checkout
            // as success when the user explicitly chose a branch.
            let head = command(git, self.folder, &["symbolic-ref", "--quiet", "HEAD"], c)
                .map_err(|_| mismatch())?;
            if head.cut || head.stdout != format!("refs/heads/{}\n", self.branch).as_bytes() {
                return Err(mismatch());
            }
        }
        Ok(())
    }
}

pub(super) fn create(
    git: &Git,
    r: &write::Request,
    p: Option<&Preview>,
    c: &dyn Control,
) -> Result<(Preview, Option<Success>), Problem> {
    if c.cancelled() || c.background() {
        return Err(Problem::new(
            "Repository creation requires an active window.",
        ));
    }
    let target = Target::checked(r)?;
    recent(git, c)?;
    let plan = target.plan()?;
    let Some(confirmed) = p else {
        return Ok((plan, None));
    };
    if &plan != confirmed {
        return Err(Problem::stale());
    }
    if c.cancelled() {
        return Err(Problem::new("Cancelled before creating the destination."));
    }
    let key = target.reserve()?;
    if let Err(mut problem) = target.setup(git, c, key) {
        // After an uncertain end a helper of Git's may still be writing there.
        if !problem.uncertain && target.release(key) {
            return Err(problem);
        }
        problem.message.push_str(
            " A new destination was reserved. Inspect it for partial files before retrying.",
        );
        return Err(problem);
    }
    let mut outcome = Success::new(if target.source.is_some() {
        "Cloned repository"
    } else {
        "Initialized repository"
    });
    outcome.open = Some(target.folder.to_owned());
    Ok((plan, Some(outcome)))
}
