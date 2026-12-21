//! Historical directories, changed paths and file reads. Resolve entries through ls-tree
//! so a byte path never has to be joined to a user-supplied revision expression.

use crate::parse::{label, oid, records};
use crate::read::{RECORD_BYTES, literal};
use crate::runner::{Output, Run};
use witty_core::git::explore::{
    Change, ContentRequest, DIRECTORY, Entry, Files, GITLINK, Page, Request, SYMLINK, Tree,
    TreeSort,
};
use witty_core::git::{Comparison, Failure, MAX_FILES, MAX_PATH};

mod blame;
mod content;
mod parent;

impl Run<'_> {
    pub fn explore(&self, request: &Request) -> Result<Page, Failure> {
        match request {
            Request::Tree {
                at,
                folder,
                page,
                sort,
            } => self
                .tree(at, folder.as_deref(), *page, *sort)
                .map(Page::Tree),
            Request::Files { range, page } => self.changes(range, *page).map(Page::Files),
            Request::Content(c) => self.content(c, None).map(Page::Content),
            Request::Parent {
                previous,
                source,
                line,
                expanded,
            } => self
                .content(
                    &ContentRequest {
                        at: previous.at.clone(),
                        path: previous.path.clone(),
                        line: *line,
                        expanded: *expanded,
                        blame: true,
                    },
                    Some(source),
                )
                .map(Page::Content),
        }
    }

    fn lookup(&self, at: &str, path: &[u8]) -> Result<Entry, Failure> {
        if !oid(at.as_bytes()) {
            return Err(Failure::Invalid);
        }
        let out = self.paths(
            &["ls-tree", "--full-tree", "-l", "-z", at, "--"],
            &[literal(path)?],
            MAX_PATH + 256,
            false,
        )?;
        let mut entries = records(&out);
        let row = entry(entries.next().ok_or(Failure::Invalid)?)?;
        if out.cut || entries.next().is_some() || row.path != path {
            return Err(Failure::Invalid);
        }
        Ok(row)
    }

    fn tree(
        &self,
        at: &str,
        folder: Option<&[u8]>,
        page: u16,
        sort: TreeSort,
    ) -> Result<Tree, Failure> {
        if !oid(at.as_bytes()) {
            return Err(Failure::Invalid);
        }
        let mut prefix = Vec::new();
        let object = if let Some(path) = folder {
            let dir = self.lookup(at, path)?;
            if dir.mode != DIRECTORY {
                return Err(Failure::Invalid);
            }
            prefix.extend_from_slice(path);
            prefix.push(b'/');
            dir.oid
        } else {
            at.to_owned()
        };
        let out = self.run(
            &["ls-tree", "--full-tree", "-l", "-z", &object, "--"],
            RECORD_BYTES,
        )?;
        // Keep only basenames while sorting the bounded ls-tree output. A long
        // directory prefix need only be copied for entries on the requested page.
        let mut children = Vec::new();
        let mut incomplete = out.cut;
        for record in records(&out) {
            let e = entry(record)?;
            if prefix.len() + e.path.len() > MAX_PATH || literal(&e.path).is_err() {
                incomplete = true;
                continue;
            }
            children.push((witty_core::git::display_path(&e.path), e));
        }
        children.sort_unstable_by(|(a, left), (b, right)| {
            sort.compare((a, left.mode), (b, right.mode))
        });
        let skip = usize::from(page) * MAX_FILES;
        let more = children.len() > skip + MAX_FILES;
        let entries = children
            .into_iter()
            .skip(skip)
            .take(MAX_FILES)
            .map(|(_, mut e)| {
                if !prefix.is_empty() {
                    e.path = [prefix.as_slice(), &e.path].concat();
                }
                e
            })
            .collect();
        let tree = Tree {
            at: at.into(),
            folder: folder.map(<[u8]>::to_vec),
            entries,
            page,
            more,
            incomplete,
            sort,
        };
        if page > 0 && tree.entries.is_empty() {
            return Err(Failure::Invalid);
        }
        Ok(tree)
    }

    fn changes(&self, range: &Comparison, page: u16) -> Result<Files, Failure> {
        let (base, to) = self.bases(range)?;
        let mut args = vec![
            "diff-tree",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-commit-id",
            "--no-abbrev",
            "--raw",
            "--find-renames",
            "--ignore-submodules=none",
            "-r",
            "-z",
        ];
        args.push(base.as_deref().unwrap_or("--root"));
        args.extend([&to, "--"]);
        let out = self.run(&args, RECORD_BYTES)?;
        let mut files = Files {
            range: range.clone(),
            base,
            changes: Vec::new(),
            page,
            more: false,
            incomplete: out.cut,
        };
        changes(&mut files, &out)?;
        if page > 0 && files.changes.is_empty() {
            return Err(Failure::Invalid);
        }
        Ok(files)
    }
}

fn mode(field: &[u8]) -> Result<u32, Failure> {
    u32::from_str_radix(std::str::from_utf8(field).map_err(|_| Failure::Read)?, 8)
        .map_err(|_| Failure::Read)
}

/// Mode, object type, full ID and padded size precede the first tab. The name can contain tabs.
fn entry(record: &[u8]) -> Result<Entry, Failure> {
    let tab = record
        .iter()
        .position(|&b| b == b'\t')
        .ok_or(Failure::Read)?;
    let mut fields = record[..tab]
        .split(u8::is_ascii_whitespace)
        .filter(|f| !f.is_empty());
    let mut next = || fields.next().ok_or(Failure::Read);
    let mode = mode(next()?)?;
    let kind = next()?;
    let id = next()?;
    let bytes = next()?;
    if !oid(id) || fields.next().is_some() {
        return Err(Failure::Read);
    }
    let size = match (mode, kind, bytes) {
        (DIRECTORY, b"tree", b"-")
        | (GITLINK, b"commit", b"-")
        | (0o100_644 | 0o100_755 | SYMLINK, b"blob", b"BAD") => None,
        (0o100_644 | 0o100_755 | SYMLINK, b"blob", n) => {
            Some(label(n).parse().map_err(|_| Failure::Read)?)
        }
        _ => return Err(Failure::Read),
    };
    Ok(Entry {
        path: record[tab + 1..].to_vec(),
        mode,
        oid: label(id),
        size,
    })
}

/// Consume all names of a rename before publishing it. A killed subprocess can leave one
/// complete name, a prefix of the second name and no terminating NUL.
fn changes(files: &mut Files, out: &Output) -> Result<(), Failure> {
    let mut rows = records(out);
    let mut skip = usize::from(files.page) * MAX_FILES;
    while let Some(header) = rows.next() {
        let mut fields = header
            .strip_prefix(b":")
            .ok_or(Failure::Read)?
            .split(|b| *b == b' ');
        let mut next = || fields.next().ok_or(Failure::Read);
        let before = mode(next()?)?;
        let after = mode(next()?)?;
        if !oid(next()?) || !oid(next()?) {
            return Err(Failure::Read);
        }
        let status = *next()?.first().ok_or(Failure::Read)?;
        let original = if matches!(status, b'R' | b'C') {
            rows.next()
        } else {
            None
        };
        let Some(path) = rows.next() else {
            if out.cut {
                break;
            }
            return Err(Failure::Read);
        };
        if literal(path).is_err() || original.is_some_and(|p| literal(p).is_err()) {
            files.incomplete = true;
            continue;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if files.changes.len() == MAX_FILES {
            files.more = true;
            break;
        }
        files.changes.push(Change {
            status,
            before,
            after,
            path: path.to_vec(),
            original: original.map(<[u8]>::to_vec),
        });
    }
    Ok(())
}
