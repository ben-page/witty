//! Read a single literal conflicted path from the index. A directory prefix,
//! duplicate stage or partial record can never authorize a wider operation.

use crate::parse::{label, oid, records};
use crate::read::literal;
use crate::runner::Run;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use witty_core::git::integration::{Body, MAX_RESULT, Side, Source};
use witty_core::git::write::Problem;
use witty_core::git::{
    MAX_PATH,
    explore::{GITLINK, SYMLINK},
};

pub(super) struct Entry {
    pub oid: String,
    pub mode: u32,
}

pub(super) struct Stages {
    pub entries: [Option<Entry>; 3],
    /// Also suitable as input to a private `update-index -z --index-info`.
    pub records: Vec<u8>,
}

impl Stages {
    pub fn read(run: &Run<'_>, path: &[u8]) -> Result<Self, Problem> {
        let out = run.paths(
            &["ls-files", "--unmerged", "-z", "--"],
            &[literal(path)?],
            3 * (MAX_PATH + 96),
            false,
        )?;
        if out.cut || !out.bytes.ends_with(&[0]) {
            return Err(Problem::stale());
        }
        let mut entries = [None, None, None];
        for row in records(&out) {
            let mut fields = row.splitn(2, |b| *b == b'\t');
            let header = fields.next().ok_or_else(Problem::invalid)?;
            if fields.next() != Some(path) {
                return Err(Problem::stale());
            }
            let mut values = header.split(|b| *b == b' ');
            let mode = match values.next() {
                Some(b"100644") => 0o100_644,
                Some(b"100755") => 0o100_755,
                Some(b"120000") => SYMLINK,
                Some(b"160000") => GITLINK,
                _ => return Err(Problem::invalid()),
            };
            let object = values
                .next()
                .filter(|id| oid(id))
                .ok_or_else(Problem::invalid)?;
            let slot = match values.next() {
                Some(b"1") => 0,
                Some(b"2") => 1,
                Some(b"3") => 2,
                _ => return Err(Problem::invalid()),
            };
            if entries[slot].is_some() || values.next().is_some() {
                return Err(Problem::invalid());
            }
            entries[slot] = Some(Entry {
                oid: label(object),
                mode,
            });
        }
        Ok(Self {
            entries,
            records: out.bytes,
        })
    }

    pub fn side(&self, side: Side) -> Option<&Entry> {
        self.entries[match side {
            Side::Current => 1,
            Side::Incoming => 2,
        }]
        .as_ref()
    }

    pub fn gitlink(&self) -> bool {
        self.entries
            .iter()
            .flatten()
            .any(|entry| entry.mode == GITLINK)
    }

    pub fn sources(&self, run: &Run<'_>) -> Result<[Option<Source>; 3], Problem> {
        let mut sources = [None, None, None];
        for (slot, entry) in sources.iter_mut().zip(&self.entries) {
            if let Some(entry) = entry {
                let body = match entry.mode {
                    GITLINK => Body::Gitlink,
                    SYMLINK => Body::Symlink,
                    _ => {
                        let out = run.run(&["cat-file", "blob", &entry.oid], MAX_RESULT)?;
                        if out.cut {
                            Body::Large
                        } else {
                            body(out.bytes)
                        }
                    }
                };
                *slot = Some(Source {
                    mode: entry.mode,
                    oid: entry.oid.clone(),
                    body,
                });
            }
        }
        Ok(sources)
    }
}

pub(super) fn body(bytes: Vec<u8>) -> Body {
    if bytes.contains(&0) {
        return Body::Binary;
    }
    String::from_utf8(bytes).map_or(Body::Binary, Body::Text)
}

/// Git leaves no pseudo-ref after a conflicting stash apply or pop. Match
/// the exact base and incoming objects and modes, including missing sides,
/// against nearby saved changes. Ambiguity falls back to generic conflicts.
pub(super) fn stash(run: &Run<'_>, path: &[u8]) -> Option<String> {
    let ids = run
        .run(
            &[
                "reflog",
                "show",
                "--max-count=8",
                "--format=%H",
                "--no-show-signature",
                "refs/stash",
                "--",
            ],
            1024,
        )
        .ok()?;
    let stages = Stages::read(run, path).ok()?;
    let mut found = None;
    let path = literal(path).ok()?;
    for id in ids.bytes.split(|&b| b == b'\n').filter(|id| oid(id)) {
        let id = label(id);
        if matches_change(run, path, &id, &stages)? && found.replace(id).is_some() {
            return None;
        }
    }
    found
}

fn matches_change(run: &Run<'_>, path: &OsStr, id: &str, stages: &Stages) -> Option<bool> {
    let out = run
        .paths(
            &[
                "diff-tree",
                "--no-commit-id",
                "--no-abbrev",
                "--raw",
                "-r",
                "-z",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                &format!("{id}^1"),
                id,
                "--",
            ],
            &[path],
            MAX_PATH + 256,
            false,
        )
        .ok()?;
    let mut rows = records(&out);
    let Some(header) = rows.next() else {
        return Some(false);
    };
    if out.cut || rows.next()? != path.as_bytes() || rows.next().is_some() {
        return Some(false);
    }
    let mut fields = header.strip_prefix(b":")?.split(|&b| b == b' ');
    let (old, new) = (fields.next()?, fields.next()?);
    let (a, b) = (fields.next()?, fields.next()?);
    let same = |entry: &Option<Entry>, mode: &[u8], id: &[u8]| {
        entry.as_ref().map_or_else(
            || mode == b"000000" && id.iter().all(|&b| b == b'0'),
            |e| id == e.oid.as_bytes() && mode == format!("{:06o}", e.mode).as_bytes(),
        )
    };
    Some(same(&stages.entries[0], old, a) && same(&stages.entries[2], new, b))
}
