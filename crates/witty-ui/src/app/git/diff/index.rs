//! Parse unified and combined hunk coordinates, retaining the original text for copy.
//! A sparse byte-to-column index keeps even a single huge line cheap to paint and search.

use super::{Kind, Line, MAX_ROWS, Patch, syntax::Language};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use unicode_width::UnicodeWidthChar;

#[derive(Default)]
struct Counter {
    next: u32,
    remaining: u32,
    initial: u32,
}

impl Counter {
    fn parse(field: &str) -> Option<Self> {
        let (start, count) = field.split_once(',').unwrap_or((field, "1"));
        let next = start.parse::<u32>().ok()?;
        let remaining = count.parse::<u32>().ok()?;
        next.checked_add(remaining.saturating_sub(1))?;
        (next > 0 || remaining == 0).then_some(Self {
            next,
            remaining,
            initial: next,
        })
    }

    fn advance(&mut self) -> Option<u32> {
        self.remaining = self.remaining.checked_sub(1)?;
        let n = self.next;
        self.next = self.next.saturating_add(1);
        Some(n)
    }

    fn target(&self) -> u32 {
        if self.remaining == 0 && self.next > self.initial {
            self.next - 1
        } else {
            self.next.max(1)
        }
    }
}

struct Hunk {
    old: Counter,
    new: Counter,
    parents: usize,
}

impl Hunk {
    fn parse(s: &str) -> Option<Self> {
        let mut fields = s.split(' ');
        let open = fields.next()?;
        let parents = open.len().checked_sub(1)?;
        if parents == 0 || !open.bytes().all(|b| b == b'@') {
            return None;
        }
        let old = Counter::parse(fields.next()?.strip_prefix('-')?)?;
        for _ in 1..parents {
            Counter::parse(fields.next()?.strip_prefix('-')?)?;
        }
        let new = Counter::parse(fields.next()?.strip_prefix('+')?)?;
        (fields.next()? == open).then_some(Self { old, new, parents })
    }

    fn record(&mut self, s: &str, line: &mut Line) -> Option<()> {
        if self.parents > 1 {
            // Combined ('--cc') conflict rows carry one prefix per parent. Keep the original
            // columns and show only the result line. A minus means absent in the result.
            let prefix = s.as_bytes().get(..self.parents)?;
            if !prefix.iter().all(|b| matches!(b, b' ' | b'+' | b'-')) {
                return None;
            }
            if !prefix.contains(&b'-') {
                line.right = Some(self.new.advance()?);
            }
            line.kind = Kind::Combined;
            line.prefix = self.parents;
        } else {
            match s.as_bytes().first() {
                Some(b'-') => {
                    line.left = Some(self.old.advance()?);
                    line.kind = Kind::Removed;
                }
                Some(b'+') => {
                    line.right = Some(self.new.advance()?);
                    line.kind = Kind::Added;
                }
                Some(b' ') | None if self.old.remaining > 0 && self.new.remaining > 0 => {
                    line.left = self.old.advance();
                    line.right = self.new.advance();
                }
                _ => return None,
            }
            line.prefix = usize::from(!s.is_empty());
        }
        line.target = Some(line.right.unwrap_or_else(|| self.new.target()));
        Some(())
    }
}

#[derive(Default)]
struct Parser {
    hunk: Option<Hunk>,
    language: Option<Language>,
}

impl Parser {
    fn classify(&mut self, s: &str, line: &mut Line) {
        if s.starts_with("diff --") || s.starts_with("commit ") {
            self.hunk = None;
            self.language = Language::path(s);
            line.kind = Kind::Header;
        } else if s.starts_with("@@") {
            self.hunk = Hunk::parse(s);
            line.kind = Kind::Hunk;
        } else if s.starts_with("\\ ") {
            line.kind = Kind::Note;
        } else if self
            .hunk
            .as_mut()
            .is_none_or(|h| h.record(s, line).is_none())
        {
            self.hunk = None;
            if let Some(path) = s.strip_prefix("--- ").or_else(|| s.strip_prefix("+++ "))
                && path != "/dev/null"
            {
                self.language = Language::path(path);
            }
        }
    }
}

fn annotation(s: &str) -> &'static str {
    if s.starts_with("Merge: ") {
        return "  ·  First parent";
    }
    if [
        "index ",
        "old mode ",
        "new mode ",
        "new file mode ",
        "deleted file mode ",
    ]
    .iter()
    .any(|prefix| s.starts_with(prefix))
    {
        return match s.rsplit_once(' ').map(|(_, mode)| mode) {
            Some("120000") => "  ·  Symbolic link",
            Some("160000") => "  ·  Submodule",
            Some("100755") => "  ·  Executable",
            Some("100644") => "  ·  Regular file",
            _ => "",
        };
    }
    ""
}

fn width(ch: char) -> usize {
    ch.width().unwrap_or(1).max(1)
}

fn prepare(text: &mut String, s: &str, prefix: usize) {
    let mut column = 0;
    text.push_str(&s[..prefix]);
    for c in s[prefix..].chars() {
        if c == '\t' {
            // Preserve a tab marker for the Show whitespace option. It occupies the first space.
            let n = 4 - column % 4;
            text.push('\t');
            text.push_str(&"   "[..n - 1]);
            column += n;
        } else if c.is_control()
            || matches!(c, '\u{061C}' | '\u{200E}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        {
            let start = text.len();
            text.extend(c.escape_default());
            column += text.len() - start;
        } else {
            text.push(c);
            column += width(c);
        }
    }
}

impl Patch {
    /// Builds both indexes and all text annotations on the preview worker.
    pub(in crate::app::git) fn new(original: String, truncated: bool) -> Self {
        let mut digest = DefaultHasher::new();
        original.hash(&mut digest);
        let mut patch = Self {
            text: String::with_capacity(original.len()),
            digest: digest.finish(),
            truncated,
            digits: 1,
            ..Self::default()
        };
        let mut parser = Parser::default();
        let mut start = 0;
        for raw in original.split_inclusive('\n') {
            if patch.rows.len() == MAX_ROWS {
                patch.capped = true;
                break;
            }
            let crlf = raw.ends_with("\r\n");
            let s = raw
                .strip_suffix("\r\n")
                .or_else(|| raw.strip_suffix('\n'))
                .unwrap_or(raw);
            let mut line = Line {
                raw: start..start + s.len(),
                ..Line::default()
            };
            parser.classify(s, &mut line);
            line.span.start = patch.text.len();
            prepare(&mut patch.text, s, line.prefix);
            if let Some(lang) = parser.language
                && line.target.is_some()
            {
                let body = line.span.start + line.prefix;
                lang.tokens(&patch.text[body..], body, &mut patch.tokens);
            }
            if line.kind == Kind::Text && line.target.is_none() {
                patch.text.push_str(annotation(s));
            }
            if crlf {
                patch.text.push_str("  CRLF");
            }
            line.span.end = patch.text.len();
            patch.index(&line);
            patch.rows.push(line);
            patch.text.push('\n');
            start += raw.len();
        }
        patch.original = original;
        patch.align();
        patch
    }

    fn index(&mut self, row: &Line) {
        if row.kind == Kind::Hunk {
            self.hunks.push(self.rows.len());
        }
        if matches!(row.kind, Kind::Added | Kind::Removed) {
            self.changed.push(self.rows.len());
        }
        self.combined |= row.kind == Kind::Combined;
        let n = row.left.max(row.right).unwrap_or(1);
        self.digits = self.digits.max(n.ilog10() as usize + 1);
        let mut col = 0;
        for (i, (offset, c)) in self.text[row.span.clone()].char_indices().enumerate() {
            if i != 0 && i % 64 == 0 {
                self.columns.push((row.span.start + offset, col));
            }
            col += width(c);
        }
        self.width = self.width.max(col);
    }

    fn checkpoints(&self, row: &Line) -> &[(usize, usize)] {
        let start = self.columns.partition_point(|&(b, _)| b < row.span.start);
        let end = self.columns.partition_point(|&(b, _)| b < row.span.end);
        &self.columns[start..end]
    }

    pub(super) fn column(&self, row: &Line, at: usize) -> usize {
        let index = self.checkpoints(row);
        let n = index.partition_point(|&(b, _)| b <= at);
        let &(start, col) = index[..n].last().unwrap_or(&(row.span.start, 0));
        col + self.text[start..at].chars().map(width).sum::<usize>()
    }

    pub(super) fn window(&self, row: &Line, first: usize, last: usize) -> (Range<usize>, usize) {
        let index = self.checkpoints(row);
        let n = index.partition_point(|&(_, col)| col <= first);
        let &(start, col) = index[..n].last().unwrap_or(&(row.span.start, 0));
        let end = index
            .get(index.partition_point(|&(_, col)| col <= last))
            .map_or(row.span.end, |&(b, _)| b);
        (start..end, col)
    }
}
