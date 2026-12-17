//! The name rules a message's header enforces: interface, error, member and bus names.

/// The longest bus, interface, member or error name.
const MAX_NAME: usize = 255;

/// One element of a dotted name: `[A-Za-z0-9_]` (plus `-` when `dash`), non-empty, and not starting with a digit
/// unless `digit_first`.
fn is_name_element(e: &str, dash: bool, digit_first: bool) -> bool {
    let ok_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || (dash && b == b'-');
    match e.as_bytes().first() {
        None => false,
        Some(first) if first.is_ascii_digit() && !digit_first => false,
        Some(_) => e.bytes().all(ok_byte),
    }
}

/// An interface or error name: two or more elements separated by `.`, at most 255 bytes.
pub(super) fn is_interface_name(s: &str) -> bool {
    s.len() <= MAX_NAME
        && s.split('.').count() >= 2
        && s.split('.').all(|e| is_name_element(e, false, false))
}

/// A member name: one element, at most 255 bytes.
pub(super) fn is_member_name(s: &str) -> bool {
    s.len() <= MAX_NAME && is_name_element(s, false, false)
}

/// A unique (`:1.42`) or well-known (`org.kde.StatusNotifierWatcher`) bus name, at most 255 bytes.
pub(super) fn is_bus_name(s: &str) -> bool {
    if s.len() > MAX_NAME {
        return false;
    }
    let (rest, digit_first) = match s.strip_prefix(':') {
        Some(rest) => (rest, true),
        None => (s, false),
    };
    rest.split('.').count() >= 2
        && rest
            .split('.')
            .all(|e| is_name_element(e, true, digit_first))
}
