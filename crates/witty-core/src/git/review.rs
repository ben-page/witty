//! Immutable comparison inputs and bounded preview settings.

/// Keep real Unicode readable and make control, directional and invalid bytes unambiguous.
/// The maximum expansion is four display bytes per path byte.
#[must_use]
pub fn display_path(path: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for chunk in path.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\r') {
                let _ = write!(text, "\\x{:02x}", u32::from(c));
            } else if super::label_control(c) || c == '\\' {
                text.extend(c.escape_debug());
            } else {
                text.push(c);
            }
        }
        for b in chunk.invalid() {
            let _ = write!(text, "\\x{b:02x}");
        }
    }
    text
}

/// Increased byte budget available on an explicit request.
pub const MAX_EXPANDED_PATCH: usize = 4 * 1024 * 1024;

/// The second commit, with either its first parent or a selected base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    /// Full older object ID, absent for a single commit.
    pub from: Option<String>,
    /// Full newer object ID.
    pub to: String,
    /// Start from a common ancestor instead of the exact older commit.
    pub merge_base: bool,
}

/// Per-view options sent to the patch reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffOptions {
    /// Unchanged lines around a hunk.
    pub context: u16,
    /// Ignore whitespace when comparing lines.
    pub ignore_space: bool,
    /// Allow a larger preview for this selection.
    pub expanded: bool,
}
impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            context: 3,
            ignore_space: false,
            expanded: false,
        }
    }
}
impl DiffOptions {
    /// Maximum number of bytes in the returned text.
    #[must_use]
    pub const fn limit(self) -> usize {
        if self.expanded {
            MAX_EXPANDED_PATCH
        } else {
            super::MAX_PATCH
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_default_to_a_small_exact_comparison() {
        let d = DiffOptions::default();
        assert_eq!(d.context, 3);
        assert!(!d.ignore_space);
        assert_eq!(d.limit(), crate::git::MAX_PATCH);
        assert_eq!(
            DiffOptions {
                expanded: true,
                ..d
            }
            .limit(),
            4 * 1024 * 1024
        );
    }
}
