//! Incremental splitting of newline-delimited JSON transcripts.

/// Longest line kept; a longer one is skipped up to its newline.
const MAX_LINE: usize = 16 * 1024 * 1024;
/// Largest line buffer kept for reuse; a bigger one is freed after its line.
const KEEP_CAPACITY: usize = 64 * 1024;

/// Keeps an unfinished line across reads and skips oversized lines up to their newline.
#[derive(Debug)]
pub(crate) struct JsonLines {
    max_line: usize,
    partial: Vec<u8>,
    skipping: bool,
}

impl Default for JsonLines {
    fn default() -> Self {
        Self::new(MAX_LINE)
    }
}

impl JsonLines {
    pub(crate) fn new(max_line: usize) -> Self {
        Self {
            max_line,
            partial: Vec::new(),
            skipping: false,
        }
    }

    /// Yields each complete line without its newline, borrowing directly from the input
    /// unless the line spans reads.
    pub(crate) fn feed<'a>(&'a mut self, mut bytes: &'a [u8], mut each: impl FnMut(&[u8])) {
        while let Some(nl) = bytes.iter().position(|&b| b == b'\n') {
            let (line, rest) = (&bytes[..nl], &bytes[nl + 1..]);
            bytes = rest;
            if self.skipping || self.partial.len() + line.len() > self.max_line {
                self.reset();
            } else if self.partial.is_empty() {
                each(line);
            } else {
                self.partial.extend_from_slice(line);
                each(&self.partial);
                if self.partial.capacity() > KEEP_CAPACITY {
                    self.reset();
                } else {
                    self.partial.clear();
                }
            }
        }
        if !self.skipping && !bytes.is_empty() {
            if self.partial.len() + bytes.len() > self.max_line {
                self.reset();
                self.skipping = true;
            } else {
                self.partial.extend_from_slice(bytes);
            }
        }
    }

    /// Discards the unfinished line and starts fresh on the next feed.
    pub(crate) fn reset(&mut self) {
        self.partial = Vec::new();
        self.skipping = false;
    }

    #[cfg(test)]
    pub(crate) fn capacity(&self) -> usize {
        self.partial.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::JsonLines;

    #[test]
    fn lines_split_across_feeds_join() {
        let mut lines = JsonLines::new(8);
        let mut got = Vec::new();
        lines.feed(b"1234", |line| got.push(line.to_vec()));
        assert_eq!(got, Vec::<Vec<u8>>::new());
        lines.feed(b"5678\nab", |line| got.push(line.to_vec()));
        lines.feed(b"c\n", |line| got.push(line.to_vec()));
        assert_eq!(got, [b"12345678".as_slice(), b"abc"]);
    }

    #[test]
    fn an_oversized_line_is_skipped_to_its_newline() {
        let mut lines = JsonLines::new(8);
        let mut got = Vec::new();
        lines.feed(b"123456789\nok\n", |line| got.push(line.to_vec()));
        assert_eq!(got, [b"ok"]);
    }

    #[test]
    fn reset_drops_the_partial_line() {
        let mut lines = JsonLines::new(8);
        let mut got = Vec::new();
        lines.feed(b"old", |line| got.push(line.to_vec()));
        lines.reset();
        lines.feed(b"new\n", |line| got.push(line.to_vec()));
        assert_eq!(got, [b"new"]);
    }
}
