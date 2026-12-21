//! Read the actual names independently of the decorations on the first history page.
//! Only full commit IDs from Git can become preview targets. Remote URLs stay local.

use crate::parse::{label, oid, records};
use crate::read::RECORD_BYTES;
use crate::runner::{Output, Run};
use witty_core::git::manage::{Tip, valid_name};
use witty_core::git::{
    Failure, MAX_REFS, MAX_SUBMODULES, RefKind, Reference, Snapshot, valid_folder,
};

impl Run<'_> {
    pub fn sidebar(&self, s: &mut Snapshot) -> Result<(), Failure> {
        // A broken optional list must not hide the status board. Cancellation and the
        // deadline still terminate the whole request.
        for list in [Self::remotes, Self::references, Self::submodules] {
            match list(self, s) {
                Ok(()) => {}
                Err(Failure::Read) => s.incomplete = true,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn remotes(&self, s: &mut Snapshot) -> Result<(), Failure> {
        let out = self.run(&["remote"], RECORD_BYTES)?;
        s.incomplete |= out.cut;
        for remote in lines(&out) {
            if !add(s, RefKind::Remote, label(remote), None, None) {
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn references(&self, s: &mut Snapshot) -> Result<(), Failure> {
        let out=self.run(&[
            "for-each-ref","--sort=refname",
            &format!("--count={}",MAX_REFS+1),
            "--format=%(refname)%00%(objecttype)%00%(objectname)%00%(*objecttype)%00%(*objectname)%00%(symref)",
            "refs/heads","refs/remotes","refs/tags","refs/stash",
        ],RECORD_BYTES)?;
        s.incomplete |= out.cut;
        let mut stash = false;
        for line in lines(&out) {
            let mut fields = line.split(|b| *b == 0);
            let mut next = || fields.next().ok_or(Failure::Read);
            let name = next()?;
            let (kind, id, peeled_kind, peeled_id, symbolic) =
                (next()?, next()?, next()?, next()?, next()?);
            if !symbolic.is_empty() {
                if kind == b"commit"
                    && let Some(pair) = remote_head(name, symbolic)
                {
                    s.remote_heads.push(pair);
                }
                continue;
            }
            let (category, short) = if let Some(branch) = name.strip_prefix(b"refs/heads/") {
                (RefKind::Branch, branch)
            } else if let Some(remote) = name.strip_prefix(b"refs/remotes/") {
                (RefKind::RemoteBranch, remote)
            } else if let Some(tag) = name.strip_prefix(b"refs/tags/") {
                (RefKind::Tag, tag)
            } else {
                stash |= name == b"refs/stash";
                continue;
            };
            let target = match (kind, peeled_kind) {
                (b"commit", _) if oid(id) => Some(label(id)),
                (b"tag", b"commit") if oid(peeled_id) => Some(label(peeled_id)),
                _ => None,
            };
            let tip = std::str::from_utf8(short)
                .ok()
                .filter(|name| valid_name(name) && oid(id))
                .map(|name| Tip {
                    name: name.to_owned(),
                    oid: label(id),
                });
            if !add(s, category, label(short), target, tip) {
                break;
            }
        }
        if stash {
            let out = self.run(
                &[
                    "reflog",
                    "show",
                    "--no-patch",
                    "--no-color",
                    "--no-show-signature",
                    &format!("--max-count={}", MAX_REFS + 1 - s.references.len()),
                    "-z",
                    "--format=%H%x00%gs",
                    "refs/stash",
                    "--",
                ],
                RECORD_BYTES,
            )?;
            s.incomplete |= out.cut;
            let mut parts = records(&out);
            for i in 0.. {
                let Some(id) = parts.next() else {
                    break;
                };
                let Some(subject) = parts.next() else {
                    s.incomplete = true;
                    break;
                };
                if !oid(id) {
                    return Err(Failure::Read);
                }
                let name = format!("stash@{{{i}}} · {}", label(subject));
                let tip = Tip {
                    name: format!("stash@{{{i}}}"),
                    oid: label(id),
                };
                if !add(s, RefKind::Stash, name, Some(label(id)), Some(tip)) {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Read a regular file from the index. Never follow a worktree symlink,
    /// recurse into submodules, process includes, or touch a submodule URL.
    fn submodules(&self, s: &mut Snapshot) -> Result<(), Failure> {
        if s.bare {
            return Ok(());
        }
        let index = self.run(&["ls-files", "--stage", "-z", "--", ".gitmodules"], 1024)?;
        let Some(entry) = records(&index).next() else {
            return Ok(());
        };
        let mut parts = entry.split(|b| *b == b' ');
        let (Some(b"100644" | b"100755"), Some(id), Some(b"0\t.gitmodules")) =
            (parts.next(), parts.next(), parts.next())
        else {
            return Err(Failure::Read);
        };
        if !oid(id) {
            return Err(Failure::Read);
        }
        let config = self.run(
            &[
                "config",
                "--no-includes",
                "--null",
                "--list",
                &format!("--blob={}", label(id)),
            ],
            RECORD_BYTES,
        )?;
        s.incomplete |= config.cut;
        for entry in records(&config) {
            let Some(split) = entry.iter().position(|b| *b == b'\n') else {
                continue;
            };
            let key = &entry[..split];
            if !key.starts_with(b"submodule.") || !key.ends_with(b".path") {
                continue;
            }
            let Some(full) = submodule_path(&s.root, &entry[split + 1..]) else {
                s.incomplete = true;
                continue;
            };
            if s.submodules.len() == MAX_SUBMODULES {
                s.incomplete = true;
                break;
            }
            s.submodules.push(full);
        }
        Ok(())
    }
}

fn submodule_path(root: &str, relative: &[u8]) -> Option<String> {
    let path = std::str::from_utf8(relative).ok()?;
    if path.split('/').any(|p| p.is_empty() || p == ".git") {
        return None;
    }
    let full = format!("{}/{path}", root.trim_end_matches('/'));
    valid_folder(&full).then_some(full)
}

// This is display metadata only. Never turn a symbolic ref into a selectable tip.
fn remote_head(name: &[u8], symbolic: &[u8]) -> Option<(String, String)> {
    let remote = std::str::from_utf8(name)
        .ok()?
        .strip_prefix("refs/remotes/")?
        .strip_suffix("/HEAD")?;
    let branch = std::str::from_utf8(symbolic)
        .ok()?
        .strip_prefix("refs/remotes/")?
        .strip_prefix(remote)?
        .strip_prefix('/')?;
    (valid_name(remote) && valid_name(branch)).then(|| (remote.to_owned(), branch.to_owned()))
}

fn lines(output: &Output) -> impl Iterator<Item = &[u8]> {
    output
        .bytes
        .split_inclusive(|b| *b == b'\n')
        .filter_map(|l| l.strip_suffix(b"\n"))
}

fn add(
    s: &mut Snapshot,
    kind: RefKind,
    name: String,
    oid: Option<String>,
    tip: Option<Tip>,
) -> bool {
    if s.references.len() == MAX_REFS {
        s.incomplete = true;
        return false;
    }
    s.references.push(Reference { kind, name, oid });
    s.manage.refs.push(tip);
    true
}
