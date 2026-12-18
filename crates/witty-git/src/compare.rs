//! Immutable revision comparisons. Both tips must come from a server publication.
//! Path restrictions stay byte-exact, including both sides of a rename.

use std::path::Path;

use crate::parse;
use crate::read::{literal, preview};
use crate::runner::Run;
use witty_core::git::{Comparison, DiffOptions, Failure, Identity, Preview, valid_folder};

fn check(range: &Comparison) -> Result<(), Failure> {
    if !parse::oid(range.to.as_bytes())
        || range
            .from
            .as_ref()
            .is_some_and(|s| !parse::oid(s.as_bytes()))
        || (range.from.is_none() && range.merge_base)
    {
        return Err(Failure::Invalid);
    }
    Ok(())
}

impl Run<'_> {
    /// Resolve one unambiguous pair of endpoints. A root or a shallow boundary has no
    /// visible first parent. Never silently pick a base in a criss-cross merge.
    pub(crate) fn bases(&self, cmp: &Comparison) -> Result<(Option<String>, String), Failure> {
        check(cmp)?;
        let from = match &cmp.from {
            Some(from) if cmp.merge_base => {
                let out = self.paths(&["merge-base", "--all", from, &cmp.to], &[], 132, true)?;
                let base = out.bytes.strip_suffix(b"\n").ok_or(Failure::Base)?;
                if out.cut || !parse::oid(base) {
                    return Err(Failure::Base);
                }
                Some(parse::label(base))
            }
            Some(from) => Some(from.clone()),
            None => {
                let output = self.run(
                    &["rev-list", "--parents", "--max-count=1", &cmp.to, "--"],
                    64 * 1024,
                )?;
                let first = output
                    .bytes
                    .split(|b| *b == b' ' || *b == b'\n')
                    .nth(1)
                    .filter(|s| !s.is_empty());
                match first {
                    Some(parent) if parse::oid(parent) => Some(parse::label(parent)),
                    Some(_) => return Err(Failure::Read),
                    None => None,
                }
            }
        };
        Ok((from, cmp.to.clone()))
    }

    pub(crate) fn comparison(
        &self,
        cmp: &Comparison,
        path: Option<&[u8]>,
        original: Option<&[u8]>,
        options: DiffOptions,
    ) -> Result<Preview, Failure> {
        check(cmp)?;
        let mut paths = Vec::new();
        if let Some(p) = path {
            paths.push(literal(p)?);
        }
        if let Some(p) = original {
            if path.is_none() {
                return Err(Failure::Invalid);
            }
            paths.push(literal(p)?);
        }
        let mut args = if cmp.from.is_some() {
            vec!["diff"]
        } else {
            vec![
                "show",
                "--root",
                "--format=fuller",
                "--date=iso-strict",
                "--no-show-signature",
                "--diff-merges=first-parent",
            ]
        };
        let context = format!("--unified={}", options.context);
        args.extend([
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--submodule=short",
            "--patch",
            "--stat",
            "--find-renames",
            &context,
        ]);
        if options.ignore_space {
            args.push("--ignore-all-space");
        }
        let older;
        let commit;
        if cmp.from.is_some() {
            older = self.bases(cmp)?.0.ok_or(Failure::Invalid)?;
            args.extend([older.as_str(), cmp.to.as_str()]);
        } else {
            commit = format!("{}^{{commit}}", cmp.to);
            args.push(&commit);
        }
        args.push("--");
        let output = self.paths(&args, &paths, options.limit(), false)?;
        Ok(preview(&output, options.limit()))
    }
}

/// The edit button targets the checked-out regular file. A deleted file, symlink,
/// or historic filename that now traverses a symlink cannot redirect the opener.
pub(super) fn editor(id: &Identity, path: &[u8]) -> Result<String, Failure> {
    let file = Path::new(&id.root.path).join(literal(path)?);
    let canonical = file.canonicalize().map_err(|_| Failure::Editor)?;
    if canonical != file || !file.is_file() {
        return Err(Failure::Editor);
    }
    file.to_str()
        .filter(|s| valid_folder(s))
        .map(str::to_owned)
        .ok_or(Failure::Editor)
}
