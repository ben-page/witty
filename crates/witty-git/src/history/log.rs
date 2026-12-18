//! Git walks use exact hexadecimal tips. All user text is a literal predicate or follows `--`.

use crate::{
    parse::{label, oid, records},
    read::RECORD_BYTES,
    runner::{Output, Run},
};
use std::ffi::OsStr;
use witty_core::git::{
    Failure, MAX_COMMITS,
    history::{Filter, Frontier, MAX_RESULTS, Request},
};

// End with an empty decoration field. Only the frozen names are shown.
const DETAIL: &str = "--format=%H%x00%P%x00%an%x00%ai%x00%s%x00";
const ORDER: &str = "--topo-order";
const EXACT: &str = "--no-walk=unsorted";

impl Run<'_> {
    fn log(
        &self,
        tips: &[&str],
        flags: &[&str],
        path: Option<&OsStr>,
        limit: usize,
    ) -> Result<Output, Failure> {
        if tips.is_empty() {
            return Ok(Output {
                bytes: Vec::new(),
                cut: false,
            });
        }
        let mut args = vec![
            "-c",
            "log.follow=false",
            "log",
            "--no-patch",
            "--no-color",
            "--no-show-signature",
            "--no-notes",
            "--no-decorate",
            "--no-textconv",
            "--no-ext-diff",
            "--fixed-strings",
            "--regexp-ignore-case",
            "-z",
        ];
        args.extend_from_slice(flags);
        args.extend_from_slice(tips);
        args.push("--");
        self.paths(&args, path.as_slice(), limit, false)
    }

    pub(super) fn log_page(
        &self,
        q: &Request,
        tips: &[&str],
        path: Option<&OsStr>,
    ) -> Result<(Output, bool), Failure> {
        let predicates = predicates(&q.filter);
        let search: Vec<_> = predicates.iter().map(String::as_str).collect();
        if path.is_none()
            && q.filter.object.len() >= 4
            && let Some(out) = self.unique_match(q, tips, &search)?
        {
            return Ok((out, false));
        }
        if q.filter.follow || !q.filter.object.is_empty() {
            return self.matching_ids(q, tips, path, &search);
        }
        let limit = format!("--max-count={}", MAX_COMMITS + 1);
        let skip = format!("--skip={}", q.offset);
        let mut flags = vec![ORDER, DETAIL, &limit, &skip];
        flags.extend(search);
        Ok((self.log(tips, &flags, path, RECORD_BYTES)?, false))
    }

    /// Look up a unique prefix even beyond the scan budget. The object database also
    /// contains unrelated objects. Only publish an actual commit reachable from the
    /// frozen tips. If two or more IDs match, fall back to the ordered scan.
    fn unique_match(
        &self,
        q: &Request,
        tips: &[&str],
        search: &[&str],
    ) -> Result<Option<Output>, Failure> {
        let out = self.run(
            &["rev-parse", &format!("--disambiguate={}", q.filter.object)],
            65,
        )?;
        if out.cut {
            return Ok(None);
        }
        let empty = || {
            Ok(Some(Output {
                bytes: Vec::new(),
                cut: false,
            }))
        };
        if out.bytes.is_empty() || q.offset > 0 {
            return empty();
        }
        let id = out
            .bytes
            .strip_suffix(b"\n")
            .filter(|id| oid(id))
            .ok_or(Failure::Read)?;
        let id = std::str::from_utf8(id).map_err(|_| Failure::Read)?;
        if self.run(&["cat-file", "-t", id], 16)?.bytes != b"commit\n" {
            return empty();
        }
        let mut difference = vec!["rev-list", "--max-count=1", id, "--not"];
        difference.extend_from_slice(tips);
        difference.push("--");
        if !self.run(&difference, 65)?.bytes.is_empty() {
            return empty();
        }
        let mut flags = vec![EXACT, DETAIL];
        flags.extend_from_slice(search);
        self.log(&[id], &flags, None, RECORD_BYTES).map(Some)
    }

    /// Git can apply --skip or --grep before discovering renames, losing the old name.
    /// Walk the file's IDs first and apply other predicates to those exact commits.
    fn matching_ids(
        &self,
        q: &Request,
        tips: &[&str],
        path: Option<&OsStr>,
        search: &[&str],
    ) -> Result<(Output, bool), Failure> {
        let max = format!("--max-count={}", MAX_RESULTS + 1);
        let mut flags = vec![ORDER, "--format=%H", &max];
        if q.filter.follow {
            flags.extend(["--follow", "--find-renames"]);
        } else {
            flags.extend_from_slice(search);
        }
        let out = self.log(tips, &flags, path, 65 * (MAX_RESULTS as usize + 1))?;
        let mut candidates = ids(&out)?;
        let partial = out.cut || candidates.len() > MAX_RESULTS as usize;
        candidates.truncate(MAX_RESULTS as usize);
        let prefix = q.filter.object.to_ascii_lowercase();
        candidates.retain(|id| id.starts_with(&prefix));
        if q.filter.follow && !search.is_empty() {
            let mut selected = Vec::new();
            let mut filters = vec![EXACT, "--format=%H"];
            filters.extend_from_slice(search);
            for batch in candidates.chunks(1024) {
                let found = self.log(batch, &filters, None, RECORD_BYTES)?;
                if found.cut {
                    return Err(Failure::Read);
                }
                selected.extend(ids(&found)?.into_iter().map(str::to_owned));
                if selected.len() > q.offset as usize + MAX_COMMITS {
                    break;
                }
            }
            let selected: Vec<_> = selected.iter().map(String::as_str).collect();
            return Ok((self.selected(&selected, q.offset)?, partial));
        }
        Ok((self.selected(&candidates, q.offset)?, partial))
    }

    fn selected(&self, ids: &[&str], offset: u32) -> Result<Output, Failure> {
        let remaining = ids.get(offset as usize..).unwrap_or_default();
        self.log(
            &remaining[..remaining.len().min(MAX_COMMITS + 1)],
            &[EXACT, DETAIL],
            None,
            RECORD_BYTES,
        )
    }

    /// Only restoring a page without a cached frontier requires the preceding edges.
    pub(super) fn replay(&self, tips: &[&str], offset: u32) -> Result<Frontier, Failure> {
        let out = self.log(
            tips,
            &[ORDER, "--format=%H %P", &format!("--max-count={offset}")],
            None,
            4 * RECORD_BYTES,
        )?;
        let mut frontier = Frontier::default();
        for entry in records(&out) {
            let mut fields = entry.split(|b| *b == b' ').filter(|x| !x.is_empty());
            let id = fields.next().filter(|id| oid(id)).ok_or(Failure::Read)?;
            let mut parents = Vec::new();
            for parent in fields.take(32) {
                if !oid(parent) {
                    return Err(Failure::Read);
                }
                parents.push(label(parent));
            }
            if frontier.advance(&label(id), &parents).is_none() {
                return Ok(frontier);
            }
        }
        if out.cut {
            return Err(Failure::Read);
        }
        Ok(frontier)
    }
}

fn predicates(f: &Filter) -> Vec<String> {
    let mut options = Vec::new();
    if !f.author.is_empty() {
        options.push(format!("--author={}", f.author));
    }
    if !f.message.is_empty() {
        options.push(format!("--grep={}", f.message));
    }
    if !f.since.is_empty() {
        options.push(format!("--since-as-filter={}T00:00:00Z", f.since));
    }
    if !f.until.is_empty() {
        options.push(format!("--until={}T23:59:59Z", f.until));
    }
    options
}

fn ids(out: &Output) -> Result<Vec<&str>, Failure> {
    records(out)
        .map(|id| {
            if !oid(id) {
                return Err(Failure::Read);
            }
            std::str::from_utf8(id).map_err(|_| Failure::Read)
        })
        .collect()
}
