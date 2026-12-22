//! Copy-only Quick Select patterns. Compile the whole list once for a
//! query so the size limits apply to the combined machine.

use regex_automata::{
    Input,
    hybrid::{
        dfa,
        regex::{Cache, Regex},
    },
    nfa::thompson,
    util::syntax,
};
use std::ops::Range;

/// Maximum number of patterns in a single request.
pub const MAX_QUICK_PATTERNS: usize = 8;
/// Maximum bytes of one regular expression in a request.
pub const MAX_QUICK_PATTERN_BYTES: usize = 256;

/// A bounded matcher plus its reusable forward and reverse search caches.
pub struct QuickPatterns {
    regex: Regex,
    cache: Cache,
}

impl QuickPatterns {
    /// Build the expressions in configuration order. Call this off terminal locks.
    ///
    /// # Errors
    /// Returns a diagnostic if any pattern is invalid, can match empty text
    /// or the combined matcher exceeds its resource limits.
    pub fn compile(patterns: &[impl AsRef<str>]) -> Result<Self, String> {
        if patterns.len() > MAX_QUICK_PATTERNS {
            return Err(format!(
                "At most {MAX_QUICK_PATTERNS} Quick Select patterns are allowed"
            ));
        }
        if patterns
            .iter()
            .any(|p| p.as_ref().len() > MAX_QUICK_PATTERN_BYTES)
        {
            return Err(format!(
                "A Quick Select pattern may use at most {MAX_QUICK_PATTERN_BYTES} bytes"
            ));
        }
        let regex = Regex::builder()
            .syntax(syntax::Config::new().nest_limit(32))
            .thompson(thompson::Config::new().nfa_size_limit(Some(128 * 1024)))
            .dfa(
                dfa::Config::new()
                    .cache_capacity(512 * 1024)
                    .minimum_cache_clear_count(Some(3))
                    .minimum_bytes_per_state(Some(10)),
            )
            .build_many(patterns)
            .map_err(|e| format!("Invalid or oversized Quick Select pattern ({e})"))?;
        if regex.forward().get_nfa().has_empty() {
            return Err("Quick Select patterns must not match empty text".to_owned());
        }
        let cache = regex.create_cache();
        Ok(Self { regex, cache })
    }

    /// Find non-overlapping ranges in a bounded row window. Stop on
    /// resource exhaustion. Never return partial UTF-8 or empty spans.
    pub fn ranges<'a>(&'a mut self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        let mut offset = 0;
        std::iter::from_fn(move || {
            let input = Input::new(text).range(offset..);
            let result = self.regex.try_search(&mut self.cache, &input).ok()??;
            if result.is_empty() {
                return None;
            }
            offset = result.end();
            Some(result.range())
        })
        .fuse()
    }
}
