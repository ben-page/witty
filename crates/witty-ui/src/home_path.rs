//! Home-relative spelling for local paths in the window. The model keeps absolute paths.

use std::borrow::Cow;

/// Match a whole directory component. A home of `/` would shorten every path.
pub(crate) fn shorten<'a>(path: &'a str, home: Option<&str>) -> Cow<'a, str> {
    let home = home
        .map(|h| h.trim_end_matches('/'))
        .filter(|h| h.starts_with('/'));
    match home.and_then(|h| path.strip_prefix(h)) {
        Some("") => "~".into(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}").into(),
        _ => path.into(),
    }
}

/// Expand only `~` and `~/…` in a local path field, before validation and length checks.
/// With no home the input stays relative, so an absolute-path check will reject it.
pub(crate) fn expand<'a>(path: &'a str, home: Option<&'a str>) -> Cow<'a, str> {
    let Some(home) = home.filter(|h| h.starts_with('/')) else {
        return path.into();
    };
    let base = home.trim_end_matches('/');
    match path {
        "~" | "~/" => if base.is_empty() { "/" } else { base }.into(),
        _ => match path.strip_prefix("~/") {
            Some(rest) => format!("{base}/{rest}").into(),
            None => path.into(),
        },
    }
}
