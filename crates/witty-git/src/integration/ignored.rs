//! Git may overwrite excluded files, including in a divergent merge despite
//! --no-overwrite-ignore. Compare raw paths before every command can run.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::Path;

use super::markers::{self, Record};
use crate::parse;
use crate::read::{RECORD_BYTES, literal};
use crate::write::Task;
use witty_core::git::integration::{Action, Kind, MAX_SEQUENCE, Ongoing};
use witty_core::git::write::Problem;

pub(crate) struct Paths {
    names: BTreeSet<Vec<u8>>,
}

fn too_large() -> Problem {
    Problem::new("Too many paths to check for ignored files. Review this operation in Git.")
}

impl Paths {
    pub(crate) fn read(task: &Task<'_>) -> Result<Self, Problem> {
        Self::read_with(task, &["--ignored", "--exclude-standard"])
    }

    /// Include untracked files as well when Git may overwrite either class.
    pub(crate) fn all(task: &Task<'_>) -> Result<Self, Problem> {
        Self::read_with(task, &[])
    }

    fn read_with(task: &Task<'_>, options: &[&str]) -> Result<Self, Problem> {
        let mut args = vec!["ls-files", "-z", "--others", "--directory"];
        args.extend_from_slice(options);
        let out = task.read.run(&args, RECORD_BYTES)?;
        if out.cut {
            return Err(too_large());
        }
        let mut names = BTreeSet::new();
        for name in parse::records(&out) {
            if names.len() >= 65_536 {
                return Err(too_large());
            }
            names.insert(name.to_vec());
        }
        Ok(Self { names })
    }

    // A collapsed ignored directory and the incoming path may be siblings.
    // Never traverse a symlink on the way to the destination.
    fn occupied(root: &Path, path: &[u8]) -> Result<bool, Problem> {
        let mut work = root.to_owned();
        for part in path.split(|&b| b == b'/') {
            work.push(literal(part)?);
            match work.symlink_metadata() {
                Ok(meta) if meta.is_dir() => {}
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
                Ok(_) | Err(_) => return Ok(true),
            }
        }
        Ok(true)
    }

    fn collision(&self, root: &Path, path: &[u8]) -> Result<bool, Problem> {
        if self.names.contains(path) {
            return Ok(true);
        }
        for (i, &byte) in path.iter().enumerate() {
            if byte != b'/' {
                continue;
            }
            if self.names.contains(&path[..i]) {
                return Ok(true);
            }
            if self.names.contains(&path[..=i]) {
                return Self::occupied(root, path);
            }
        }
        let mut prefix = path.to_vec();
        prefix.push(b'/');
        Ok(self
            .names
            .range(prefix.clone()..)
            .next()
            .is_some_and(|name| name.starts_with(&prefix)))
    }

    /// Comparing the two tips misses a file introduced and then removed by
    /// commits being replayed. Each intermediate checkout can touch it.
    pub(crate) fn replay(
        &self,
        task: &Task<'_>,
        original: &str,
        onto: Option<&str>,
    ) -> Result<(), Problem> {
        if self.names.is_empty() {
            return Ok(());
        }
        let range = onto.map_or_else(|| original.to_owned(), |id| format!("{id}..{original}"));
        let changed = task.read.run(
            &[
                "log",
                "--format=",
                "--name-only",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                "--root",
                "--diff-merges=separate",
                "--no-notes",
                "-z",
                &range,
                "--",
            ],
            RECORD_BYTES,
        )?;
        self.check(task, &changed)
    }

    fn queued(&self, task: &Task<'_>, root: &Path) -> Result<(), Problem> {
        let data = markers::recorded(root, Record::Todo)?.ok_or_else(Problem::stale)?;
        let mut left = 0;
        for row in data.split(|&b| b == b'\n').map(<[u8]>::trim_ascii) {
            if row.is_empty() || row.starts_with(b"#") {
                continue;
            }
            left += 1;
            if left > MAX_SEQUENCE {
                return Err(too_large());
            }
            let short = row
                .split(|&b| b == b' ')
                .nth(1)
                .ok_or_else(Problem::stale)?;
            if !(4..=64).contains(&short.len()) || !short.iter().all(u8::is_ascii_hexdigit) {
                return Err(Problem::stale());
            }
            let rev = format!("{}^{{commit}}", parse::label(short));
            let resolved = task
                .read
                .run(&["rev-parse", "--verify", "--end-of-options", &rev], 128)?;
            let oid = resolved.bytes.trim_ascii();
            if resolved.cut || !parse::oid(oid) || !oid.starts_with(short) {
                return Err(Problem::stale());
            }
            let id = parse::label(oid);
            let changed = task.read.run(
                &[
                    "diff-tree",
                    "--root",
                    "--no-commit-id",
                    "--name-only",
                    "--no-renames",
                    "--no-ext-diff",
                    "--no-textconv",
                    "-m",
                    "-r",
                    "-z",
                    &id,
                    "--",
                ],
                RECORD_BYTES,
            )?;
            self.check(task, &changed)?;
        }
        Ok(())
    }

    pub(crate) fn check(
        &self,
        task: &Task<'_>,
        out: &crate::runner::Output,
    ) -> Result<(), Problem> {
        if self.names.is_empty() {
            return Ok(());
        }
        if out.cut {
            return Err(too_large());
        }
        let root = Path::new(&task.id.root.path);
        for path in parse::records(out) {
            literal(path)?;
            if self.collision(root, path)? {
                return Err(Problem::new(format!(
                    "The change to {} could overwrite ignored or untracked data. Move it to a safe location and retry.",
                    super::display(path)
                )));
            }
        }
        Ok(())
    }
}

/// Files ignored by status can appear while a sequencer waits on the user.
pub(super) fn transition(task: &Task<'_>, state: &Ongoing, action: Action) -> Result<(), Problem> {
    if state.kind == Kind::Merge && action == Action::Continue {
        return Ok(());
    }
    let excluded = Paths::read(task)?;
    if excluded.names.is_empty() {
        return Ok(());
    }
    let root = Path::new(&task.id.git_dir.path);
    let mut reset = "HEAD".to_owned();
    if let Some(rebase) = &state.rebase {
        if action == Action::Abort {
            reset.clone_from(&rebase.original);
        } else {
            excluded.replay(task, &rebase.original, Some(&rebase.onto))?;
        }
    } else if state.remaining.is_some() {
        if action == Action::Abort {
            let id = markers::recorded(root, Record::Start)?.ok_or_else(Problem::stale)?;
            if !parse::oid(id.trim_ascii()) {
                return Err(Problem::stale());
            }
            reset = parse::label(id.trim_ascii());
        } else {
            excluded.queued(task, root)?;
        }
    }
    if action == Action::Continue {
        return Ok(());
    }
    let changed = task.read.run(
        &[
            "diff",
            "--cached",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "-z",
            &reset,
            "--",
        ],
        RECORD_BYTES,
    )?;
    excluded.check(task, &changed)
}
