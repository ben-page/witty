//! Resolving a detected or OSC 8 link to something the window may open, or a refusal.

use super::{Base, DetectedKind, LinkTarget, MAX_URI_BYTES, RawLink, Refusal};

/// Resolves a link to a target. `None` means it is not a link here.
pub fn resolve(
    raw: &RawLink,
    base: &Base<'_>,
    home: Option<&str>,
    local_host: &str,
) -> Option<LinkTarget> {
    match raw {
        RawLink::Uri(uri) | RawLink::Text(DetectedKind::Url(uri)) => {
            resolve_uri(uri, base, local_host)
        }
        RawLink::Text(DetectedKind::Path { path, line, col }) => {
            if base.remote {
                return None;
            }
            let full = if super::sandbox_prefix(path) {
                // The detector already stripped a valid prefix. Protect direct callers too.
                super::sandbox_path(path)?.to_owned()
            } else if let Some(rest) = path.strip_prefix("~/") {
                format!("{}/{rest}", home?.trim_end_matches('/'))
            } else if path.starts_with('/') {
                path.clone()
            } else {
                format!("{}/{path}", base.dir?.trim_end_matches('/'))
            };
            Some(LinkTarget::File {
                path: normalise(&full),
                line: *line,
                col: *col,
            })
        }
    }
}

fn resolve_uri(uri: &str, base: &Base<'_>, local_host: &str) -> Option<LinkTarget> {
    if uri.len() > MAX_URI_BYTES {
        return None;
    }
    if let Some(path) = super::sandbox_path(uri) {
        let (path, line, col) = super::split_suffix(path, &mut 0);
        if base.remote || !super::looks_like_path(path, &mut 0) {
            return None;
        }
        return Some(LinkTarget::File {
            path: normalise(path),
            line,
            col,
        });
    }
    let colon = uri.find(':')?;
    let scheme = &uri[..colon];
    let valid = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !valid {
        return None;
    }
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => Some(LinkTarget::Url(uri.to_owned())),
        "file" => {
            let rest = uri[colon + 1..].strip_prefix("//")?;
            // The query and fragment name no part of the file; cut before decoding, so `%23` stays a `#` in
            // the name (RFC 3986).
            let rest = rest.find(['?', '#']).map_or(rest, |cut| &rest[..cut]);
            let slash = rest.find('/').unwrap_or(rest.len());
            let (host, path) = rest.split_at(slash);
            if host_is_remote(host, local_host) {
                return Some(LinkTarget::Refused(Refusal::RemoteHost(host.to_owned())));
            }
            // An empty host over ssh names the other machine's file, not ours.
            if base.remote || path.is_empty() {
                return None;
            }
            let path = percent_decode(path)?;
            Some(LinkTarget::File {
                path: normalise(&path),
                line: None,
                col: None,
            })
        }
        _ => Some(LinkTarget::Refused(Refusal::Scheme(scheme.to_owned()))),
    }
}

/// Whether `host`, from an OSC 7 or `file://` URL, names another machine: not empty, not `localhost`, not
/// `local_host`, ignoring ASCII case. An empty `local_host` (the machine's name unknown) matches no host.
pub fn host_is_remote(host: &str, local_host: &str) -> bool {
    !(host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || host.eq_ignore_ascii_case(local_host))
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| (x as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
            && let Ok(v) = u8::try_from(h * 16 + l)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    if out.contains(&0) {
        return None;
    }
    String::from_utf8(out).ok()
}

/// Removes `.` and `..` components lexically; `..` at the root stays at the root.
fn normalise(path: &str) -> String {
    let abs = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else if !abs {
                    parts.push("..");
                }
            }
            p => parts.push(p),
        }
    }
    let joined = parts.join("/");
    if abs { format!("/{joined}") } else { joined }
}

#[cfg(test)]
mod tests;
