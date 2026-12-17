//! Tests for the menu tree: list keys.

use super::*;

#[test]
fn list_key_runs_digits_then_letters() {
    assert_eq!(list_key(0), Some('1'));
    assert_eq!(list_key(8), Some('9'));
    assert_eq!(list_key(9), Some('0'));
    assert_eq!(list_key(10), Some('a'));
    assert_eq!(list_key(35), Some('z'));
    assert_eq!(list_key(36), None);
    assert_eq!(list_key(usize::MAX), None);
}

#[test]
fn list_key_without_skips_the_fixed_letter() {
    assert_eq!(list_key_without(22, Some('n')), Some('m'));
    assert_eq!(list_key_without(23, Some('n')), Some('o'));
    assert_eq!(list_key_without(34, Some('n')), Some('z'));
    assert_eq!(list_key_without(35, Some('n')), None);
    assert_eq!(list_key_without(23, None), Some('n'));
}
