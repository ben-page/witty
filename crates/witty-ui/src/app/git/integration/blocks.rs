//! Conflict markers in the current working file, including diff3, zdiff3 and custom widths.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Block {
    pub full: Range<usize>,
    pub current: Range<usize>,
    pub base: Option<Range<usize>>,
    pub incoming: Range<usize>,
}

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Current,
    Incoming,
    Both,
}

impl Block {
    /// Called before the editor mutates this frame's draft.
    pub(super) fn accept(&self, text: &mut String, choice: Choice) {
        let current = &text[self.current.clone()];
        let incoming = &text[self.incoming.clone()];
        let replacement = match choice {
            Choice::Current => current.to_owned(),
            Choice::Incoming => incoming.to_owned(),
            Choice::Both => [current, incoming].concat(),
        };
        text.replace_range(self.full.clone(), &replacement);
    }
}

struct Open {
    width: usize,
    first: Range<usize>,
    base: Option<Range<usize>>,
    split: Option<Range<usize>>,
}

/// Work on exact UTF-8 boundaries in the current result so a manual change
/// outside the chosen block survives. Ambiguous markers stay editable by hand.
pub(super) fn find(text: &str) -> Vec<Block> {
    let mut result = Vec::new();
    let mut offset = 0;
    let mut open: Option<Open> = None;
    for line in text.split_inclusive('\n') {
        let span = offset..offset + line.len();
        offset = span.end;
        let Some((symbol, width)) = marker(line) else {
            continue;
        };
        let Some(pending) = open.as_mut() else {
            if symbol == b'<' {
                open = Some(Open {
                    width,
                    first: span,
                    base: None,
                    split: None,
                });
            }
            continue;
        };
        if pending.width != width {
            open = None;
            continue;
        }
        match symbol {
            b'|' if pending.base.is_none() && pending.split.is_none() => pending.base = Some(span),
            b'=' if pending.split.is_none() => pending.split = Some(span),
            b'>' => {
                if let Some(split) = &pending.split {
                    let end = pending.base.as_ref().map_or(split.start, |base| base.start);
                    result.push(Block {
                        full: pending.first.start..span.end,
                        current: pending.first.end..end,
                        base: pending.base.as_ref().map(|base| base.end..split.start),
                        incoming: split.end..span.start,
                    });
                }
                open = None;
            }
            _ => open = None,
        }
    }
    result
}

fn marker(line: &str) -> Option<(u8, usize)> {
    let bytes = line.trim_end_matches(['\r', '\n']).as_bytes();
    let &first = bytes.first()?;
    if !matches!(first, b'<' | b'|' | b'=' | b'>') {
        return None;
    }
    let width = bytes.iter().take_while(|&&b| b == first).count();
    let label = &bytes[width..];
    (width >= 3 && (label.is_empty() || first != b'=' && label.starts_with(b" ")))
        .then_some((first, width))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = "before\n<<<<<<< HEAD\none\n=======\ntwo\n>>>>>>> topic\nkeep\n<<<<<<< HEAD\n好\n||||||| base\nold\n=======\nnew\n>>>>>>> other\nafter";

    #[test]
    fn choose_one_block_without_rebuilding_other_working_edits() {
        let mut text = TWO.to_owned();
        let blocks = find(&text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(&text[blocks[1].base.clone().unwrap()], "old\n");
        blocks[1].accept(&mut text, Choice::Both);
        assert!(text.ends_with("keep\n好\nnew\nafter"));
        blocks[0].accept(&mut text, Choice::Current);
        assert_eq!(text, "before\none\nkeep\n好\nnew\nafter");
    }

    #[test]
    fn custom_marker_size_and_line_endings_are_preserved() {
        let mut text =
            "same\r\n<<<<<<<<< head\r\n=========\r\nnext\r\n>>>>>>>>> side\r\n".to_owned();
        let blocks = find(&text);
        assert_eq!(blocks.len(), 1);
        blocks[0].accept(&mut text, Choice::Incoming);
        assert_eq!(text, "same\r\nnext\r\n");
    }

    #[test]
    fn reject_nested_truncated_and_mismatched_markers() {
        for bad in [
            "<<<<<<< head\n=======\n",
            "<<<<<<< head\n=======\n>>>>>>>> side\n",
            "<<<<<<< head\n<<<<<<<< inner\n=======\n>>>>>>> side\n",
            "plain <<<<<<< user text\n=======\n>>>>>>> side\n",
            "<<<<<<<left\n=======\n>>>>>>> side\n",
        ] {
            assert!(find(bad).is_empty(), "{bad}");
        }
    }
}
