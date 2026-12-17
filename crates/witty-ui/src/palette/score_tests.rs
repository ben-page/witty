//! The palette's score alone: what [`score`] gives a query and a haystack.

use super::*;

#[test]
fn exact_scores_follow_the_rules() {
    // "s" at index 0: a word start and the first char, 16 + 8 = 24.
    // "r" at index 6, after a space: a word start, 16. Skipped between
    // them: "plit " (indices 1 to 5), 5 chars at 1 point each, -5.
    // 24 - 5 + 16 = 35.
    assert_eq!(score("sr", "split right"), Some(35));
    assert_eq!(
        WORD_START + FIRST_CHAR - 5 * SCATTERED + WORD_START,
        35,
        "the arithmetic above, from the constants"
    );
}

#[test]
fn an_unreachable_origin_never_scores() {
    // The first query char never matches, so every origin is unreachable
    // and no skip from one can score the second char.
    assert_eq!(score("ab", "xxx b"), None);
    assert_eq!(score("ab", "xxxxxxxx b"), None);
    assert_eq!(score("abc", "xx b c"), None);
}
