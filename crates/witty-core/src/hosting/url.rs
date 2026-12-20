//! Pure hostname, remote URL, browser URL, and deletion confirmation validators.

use super::{DeleteRepoTarget, HostName, HostingError};
use crate::git::{MAX_PATH, label_control};

/// Parsed coordinates extracted from a Git remote URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedRemote {
    /// Canonical lowercase hostname (with optional `:port`).
    pub host: HostName,
    /// Owner, organization, or nested group path (`a/b`).
    pub owner_path: String,
    /// Repository short name without trailing `.git`.
    pub repo_name: String,
}

/// Parse and canonicalize a hostname (optionally with `:port`).
pub(super) fn parse_host_name(raw: &str) -> Result<String, HostingError> {
    if raw.is_empty() || raw.len() > 255 {
        return Err(invalid_host(
            "host name must be between 1 and 255 characters",
        ));
    }
    if !raw.is_ascii()
        || raw
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace() || b"/?#@\\".contains(&b))
    {
        return Err(invalid_host("host name contains forbidden characters"));
    }

    let (host_part, port_part) = match raw.split_once(':') {
        Some((h, p)) => {
            if p.contains(':') || p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid_host("invalid port in host name"));
            }
            let port: u16 = p
                .parse()
                .ok()
                .filter(|&port| port > 0)
                .ok_or_else(|| invalid_host("port must be between 1 and 65535"))?;
            (h, Some(port))
        }
        None => (raw, None),
    };

    if host_part.is_empty() || host_part.starts_with('.') || host_part.ends_with('.') {
        return Err(invalid_host("invalid host labels"));
    }

    for label in host_part.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(invalid_host("invalid host label"));
        }
    }

    let lower = host_part.to_ascii_lowercase();
    Ok(match port_part {
        Some(port) => format!("{lower}:{port}"),
        None => lower,
    })
}

fn invalid_host(message: &str) -> HostingError {
    HostingError::InvalidInput {
        message: message.to_owned(),
    }
}

/// Parse a Git remote URL into `(host, owner_path, repo_name)`.
#[must_use]
pub fn parse_remote_url(url: &str) -> Option<ParsedRemote> {
    if url.is_empty()
        || url.len() > MAX_PATH
        || url.chars().any(label_control)
        || url.chars().any(char::is_whitespace)
        || url.contains(['?', '#', '\\'])
        || url.starts_with('/')
    {
        return None;
    }

    let (host_str, raw_path) = if let Some((scheme, tail)) = url.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        let allow_ssh_user = match scheme.as_str() {
            "https" | "http" | "git" => false,
            "ssh" => true,
            _ => return None,
        };
        let (authority, path) = tail.split_once('/')?;
        let host = strip_authority_user(authority, allow_ssh_user)?;
        (host, path)
    } else {
        // SCP-style `user@host:owner/repo.git` or `host:owner/repo.git`.
        let (authority, path) = url.split_once(':')?;
        if path.starts_with([':', '-']) || path.contains('@') {
            return None;
        }
        let host = strip_authority_user(authority, true)?;
        (host, path)
    };

    let host = HostName::parse(host_str).ok()?;
    let (owner_path, repo_name) = parse_repo_path(raw_path)?;
    Some(ParsedRemote {
        host,
        owner_path,
        repo_name,
    })
}

fn strip_authority_user(authority: &str, allow_user: bool) -> Option<&str> {
    if let Some((user, host)) = authority.split_once('@') {
        if !allow_user
            || user.is_empty()
            || user.starts_with('-')
            || user.contains(':')
            || !user
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            return None;
        }
        Some(host)
    } else {
        Some(authority)
    }
}

fn parse_repo_path(raw_path: &str) -> Option<(String, String)> {
    let trimmed = raw_path.trim_end_matches('/');
    let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments.len() < 2 {
        return None;
    }
    for seg in &segments {
        if !valid_path_segment(seg) {
            return None;
        }
    }
    let repo_name = (*segments.last()?).to_owned();
    let owner_path = segments[..segments.len() - 1].join("/");
    Some((owner_path, repo_name))
}

fn valid_path_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.chars().any(label_control)
        && !seg.chars().any(char::is_whitespace)
        && !seg.contains(['?', '#', '\\', '@'])
}

/// Validate that `url` is an `http://` or `https://` URL whose host matches `expected_host`.
#[must_use]
pub fn validate_browser_url(url: &str, expected_host: &HostName) -> bool {
    let Some((authority, _rest)) = split_http_url(url) else {
        return false;
    };
    HostName::parse(authority).ok().as_ref() == Some(expected_host)
}

fn split_http_url(url: &str) -> Option<(&str, &str)> {
    if url.is_empty()
        || url.len() > MAX_PATH
        || url.chars().any(label_control)
        || url.chars().any(char::is_whitespace)
    {
        return None;
    }
    let rest = [("https://", 8), ("http://", 7)]
        .iter()
        .find_map(|&(prefix, n)| {
            url.get(..n)
                .filter(|head| head.eq_ignore_ascii_case(prefix))
                .map(|_| &url[n..])
        })?;
    if rest.is_empty() {
        return None;
    }
    let split_idx = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path_and_more) = rest.split_at(split_idx);
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some((authority, path_and_more))
}

/// Translate a GitHub notification API subject URL to a validated browser URL on `host`.
#[must_use]
pub fn github_notification_web_url(
    host: &HostName,
    repo_full_name: &str,
    subject_api_url: Option<&str>,
) -> Option<String> {
    let (owner_path, repo_name) = parse_repo_path(repo_full_name)?;
    let fallback = format!("https://{host}/{owner_path}/{repo_name}");

    let candidate = match subject_api_url {
        None | Some("") => fallback,
        Some(api_url) => {
            let (authority, path_and_more) = split_http_url(api_url)?;
            let api_host = HostName::parse(authority).ok()?;
            if !is_allowed_github_api_host(&api_host, host) {
                return None;
            }
            let path = path_and_more
                .split(['?', '#'])
                .next()
                .unwrap_or(path_and_more);
            translate_github_api_path(host, path).unwrap_or(fallback)
        }
    };

    validate_browser_url(&candidate, host).then_some(candidate)
}

fn is_allowed_github_api_host(api_host: &HostName, host: &HostName) -> bool {
    if api_host == host {
        return true;
    }
    api_host.as_str() == format!("api.{}", host.as_str())
}

fn translate_github_api_path(host: &HostName, path: &str) -> Option<String> {
    let stripped = path.strip_prefix("/api/v3").unwrap_or(path);
    let tail = stripped.strip_prefix("/repos/")?;
    let parts: Vec<&str> = tail.split('/').collect();
    if parts.len() < 4 {
        return None;
    }
    let owner = parts[0];
    let repo = parts[1];
    let kind = parts[2];
    let ident = parts[3];
    if !valid_path_segment(owner) || !valid_path_segment(repo) || !valid_path_segment(ident) {
        return None;
    }
    match kind {
        "pulls" => Some(format!("https://{host}/{owner}/{repo}/pull/{ident}")),
        "issues" => Some(format!("https://{host}/{owner}/{repo}/issues/{ident}")),
        "commits" => Some(format!("https://{host}/{owner}/{repo}/commit/{ident}")),
        "releases" => Some(format!("https://{host}/{owner}/{repo}/releases")),
        _ => None,
    }
}

/// Exact `<host>/<owner>/<repo>` confirmation string required before deleting a hosted repository.
#[must_use]
pub fn delete_confirmation_target(target: &DeleteRepoTarget) -> String {
    format!("{}/{}/{}", target.host, target.owner_path, target.repo_name)
}

/// Exact byte-for-byte deletion confirmation check (no case-folding or whitespace trimming).
#[must_use]
pub fn matches_delete_confirmation(target: &DeleteRepoTarget, typed: &str) -> bool {
    typed == delete_confirmation_target(target)
}
