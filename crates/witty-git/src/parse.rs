//! Parsers for Git's NUL-separated records. Only display fields are decoded lossily.

use witty_core::git::{
    Commit, Failure, File, MAX_COMMITS, MAX_FILES, MAX_PATH, MAX_WORKTREES, Snapshot, Worktree,
};

use crate::runner::Output;

pub fn oid(bytes: &[u8]) -> bool {
    matches!(bytes.len(), 40 | 64) && bytes.iter().all(u8::is_ascii_hexdigit)
}

pub(super) fn label(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|c| {
            if witty_core::git::label_control(c) {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect()
}

pub fn detached(oid: &str) -> String {
    format!("@{}", oid.chars().take(8).collect::<String>())
}

fn header(s: &mut Snapshot, line: &[u8]) {
    if let Some(value) = line.strip_prefix(b"branch.oid ")
        && oid(value)
    {
        s.head = Some(label(value));
    } else if let Some(value) = line.strip_prefix(b"branch.head ") {
        s.branch = if value == b"(detached)" {
            s.head
                .as_deref()
                .map_or_else(|| "Detached".to_owned(), detached)
        } else {
            label(value)
        };
    } else if let Some(value) = line.strip_prefix(b"branch.upstream ") {
        s.upstream = Some((label(value), 0, 0));
    } else if let Some(value) = line.strip_prefix(b"branch.ab +")
        && let Some((a, b)) = label(value).split_once(" -")
        && let (Ok(plus), Ok(minus)) = (a.parse(), b.parse())
        && let Some((_, ahead, behind)) = s.upstream.as_mut()
    {
        *ahead = plus;
        *behind = minus;
    }
}

/// Never include an incomplete record when the subprocess filled its output budget.
pub(super) fn records(output: &Output) -> impl Iterator<Item = &[u8]> {
    output
        .bytes
        .split_inclusive(|b| *b == 0)
        .filter_map(|line| line.strip_suffix(&[0]))
}

pub fn status(s: &mut Snapshot, output: &Output) -> Result<(), Failure> {
    s.incomplete |= output.cut;
    let mut lines = records(output);
    while let Some(line) = lines.next() {
        if let Some(h) = line.strip_prefix(b"# ") {
            header(s, h);
            continue;
        }
        if s.files.len() == MAX_FILES {
            s.incomplete = true;
            break;
        }
        let (xy, path, original, conflict) = if let Some(path) = line.strip_prefix(b"? ") {
            (*b"??", path, None, false)
        } else {
            // XY, submodule state, modes, blobs and (for renames) score precede the path.
            let columns = match line.first() {
                Some(b'1') => 9,
                Some(b'2') => 10,
                Some(b'u') => 11,
                _ => return Err(Failure::Read),
            };
            let mut fields = line.splitn(columns, |b| *b == b' ');
            let xy = fields
                .nth(1)
                .and_then(|b| b.try_into().ok())
                .ok_or(Failure::Read)?;
            let path = fields.nth(columns - 3).ok_or(Failure::Read)?;
            let original = if columns == 10 {
                let Some(from) = lines.next() else {
                    if output.cut {
                        break;
                    }
                    return Err(Failure::Read);
                };
                Some(from)
            } else {
                None
            };
            (xy, path, original, columns == 11)
        };
        if path.is_empty() || path.len() > MAX_PATH || original.is_some_and(|p| p.len() > MAX_PATH)
        {
            s.incomplete = true;
            continue;
        }
        s.files.push(File {
            xy,
            path: path.to_vec(),
            original: original.map(<[u8]>::to_vec),
            conflict,
        });
    }
    Ok(())
}

pub fn worktrees(s: &mut Snapshot, output: &Output) {
    s.incomplete |= output.cut;
    let mut worktree = None;
    let mut head = None;
    for line in records(output) {
        if let Some(path) = line.strip_prefix(b"worktree ") {
            let Ok(path) = std::str::from_utf8(path) else {
                s.incomplete = true;
                continue;
            };
            if s.worktrees.len() == MAX_WORKTREES {
                s.incomplete = true;
                break;
            }
            if !witty_core::git::valid_folder(path) {
                s.incomplete = true;
                continue;
            }
            head = None;
            worktree = Some(Worktree {
                path: path.to_owned(),
                branch: String::new(),
                prunable: false,
                locked: false,
            });
        } else if line.is_empty() {
            if let Some(w) = worktree.take() {
                s.worktrees.push(w);
                s.manage.heads.push(head.take());
            }
        } else if let Some(w) = worktree.as_mut() {
            if let Some(name) = line.strip_prefix(b"branch refs/heads/") {
                w.branch = label(name);
            } else if let Some(id) = line.strip_prefix(b"HEAD ") {
                head = oid(id).then(|| label(id));
                w.branch = detached(&label(id));
            } else if line == b"bare" {
                w.branch = "Bare".into();
            } else if line.starts_with(b"locked") {
                w.locked = true;
            } else if line.starts_with(b"prunable") {
                w.prunable = true;
            }
        }
    }
}

pub fn commits(s: &mut Snapshot, output: &Output) -> Result<(), Failure> {
    s.more_commits = output.cut;
    let mut fields = records(output);
    while let Some(id) = fields.next() {
        if s.commits.len() == MAX_COMMITS {
            s.more_commits = true;
            break;
        }
        let (Some(parents), Some(author), Some(date), Some(subject), Some(refs)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            if output.cut {
                break;
            }
            return Err(Failure::Read);
        };
        if !oid(id) {
            return Err(Failure::Read);
        }
        let mut list = Vec::new();
        for parent in parents.split(|b| *b == b' ').filter(|p| !p.is_empty()) {
            if !oid(parent) {
                return Err(Failure::Read);
            }
            if list.len() == 32 {
                s.incomplete = true;
                break;
            }
            list.push(label(parent));
        }
        s.commits.push(Commit {
            oid: label(id),
            parents: list,
            author: label(author),
            date: label(date),
            subject: label(subject),
            refs: label(refs),
        });
    }
    Ok(())
}
