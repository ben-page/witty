//! Parsing of `-i` HTTP status lines, headers, pagination, rate limits, and error classification.

use witty_core::UnixSeconds;
use witty_core::hosting::{HostingError, RateLimit};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        let lower = name.to_ascii_lowercase();
        self.headers
            .iter()
            .rev()
            .find(|(k, _)| k == &lower)
            .map(|(_, v)| v.as_str())
    }

    pub fn rate_limit(&self) -> Option<RateLimit> {
        let remaining = self
            .header("x-ratelimit-remaining")
            .or_else(|| self.header("ratelimit-remaining"))
            .and_then(|v| v.trim().parse::<u32>().ok());
        let reset_at = self
            .header("x-ratelimit-reset")
            .or_else(|| self.header("ratelimit-reset"))
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(UnixSeconds);
        let retry_after_secs = self
            .header("retry-after")
            .and_then(|v| v.trim().parse::<u64>().ok());

        if remaining.is_some() || reset_at.is_some() || retry_after_secs.is_some() {
            Some(RateLimit {
                remaining,
                reset_at,
                retry_after_secs,
            })
        } else {
            None
        }
    }

    pub fn has_next_page(&self) -> bool {
        if let Some(next) = self.header("x-next-page")
            && !next.trim().is_empty()
            && next.trim() != "0"
        {
            return true;
        }
        has_link_rel(self.header("link"), "next")
    }

    pub fn has_prev_page(&self, page: u32) -> bool {
        if let Some(prev) = self.header("x-prev-page")
            && !prev.trim().is_empty()
            && prev.trim() != "0"
        {
            return true;
        }
        has_link_rel(self.header("link"), "prev") || page > 1
    }
}

fn has_link_rel(link: Option<&str>, target_rel: &str) -> bool {
    let Some(link) = link else {
        return false;
    };
    let quoted = format!("rel=\"{target_rel}\"");
    let unquoted = format!("rel={target_rel}");
    link.split(',').any(|part| {
        part.split(';').skip(1).any(|param| {
            let trimmed = param.trim();
            trimmed.eq_ignore_ascii_case(&quoted) || trimmed.eq_ignore_ascii_case(&unquoted)
        })
    })
}

/// Parse HTTP response produced by `gh api -i` or `glab api -i`, skipping any intermediate
/// `100 Continue` or proxy `200 Connection established` header blocks.
pub(crate) fn parse_http_include(raw: &[u8]) -> Result<HttpResponse, HostingError> {
    let mut rest = raw;
    loop {
        let Some((header_bytes, body_bytes)) = split_header_block(rest) else {
            return Err(HostingError::Provider(
                "missing HTTP header block in CLI output".into(),
            ));
        };
        let header_text = String::from_utf8_lossy(header_bytes);
        let mut lines = header_text.lines();
        let status_line = lines
            .next()
            .ok_or_else(|| HostingError::Provider("empty HTTP status line".into()))?
            .trim();
        let status = parse_status_code(status_line)?;

        // Skip intermediate `1xx` responses or proxy tunnel headers followed by another HTTP block.
        if (100..200).contains(&status)
            || (status == 200
                && status_line
                    .to_ascii_lowercase()
                    .contains("connection established")
                && body_bytes.starts_with(b"HTTP/"))
        {
            rest = body_bytes;
            continue;
        }

        let mut headers = Vec::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.push((k.trim().to_ascii_lowercase(), v.trim().to_owned()));
            }
        }
        return Ok(HttpResponse {
            status,
            headers,
            body: body_bytes.to_vec(),
        });
    }
}

fn split_header_block(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    let crlf = find_subslice(raw, b"\r\n\r\n").map(|idx| (idx, 4));
    let lf = find_subslice(raw, b"\n\n").map(|idx| (idx, 2));
    let (idx, sep_len) = match (crlf, lf) {
        (Some(a), Some(b)) => {
            if a.0 <= b.0 {
                a
            } else {
                b
            }
        }
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    Some((&raw[..idx], &raw[idx + sep_len..]))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_status_code(line: &str) -> Result<u16, HostingError> {
    let mut parts = line.split_whitespace();
    let proto = parts
        .next()
        .ok_or_else(|| HostingError::Provider("invalid HTTP status line".into()))?;
    if !proto.starts_with("HTTP/") {
        return Err(HostingError::Provider(
            "unexpected non-HTTP response from CLI".into(),
        ));
    }
    let code_str = parts
        .next()
        .ok_or_else(|| HostingError::Provider("missing HTTP status code".into()))?;
    code_str
        .parse::<u16>()
        .map_err(|_| HostingError::Provider("invalid HTTP status code".into()))
}

pub(crate) fn map_http_error(resp: &HttpResponse) -> HostingError {
    let body_msg = extract_json_error_message(&resp.body);
    let lower = body_msg.to_ascii_lowercase();
    let rate_limit = resp.rate_limit();

    match resp.status {
        401 => HostingError::AuthRequired {
            message: if body_msg.is_empty() {
                "authentication expired or revoked (HTTP 401)".into()
            } else {
                body_msg
            },
        },
        429 => HostingError::RateLimited(rate_limit.unwrap_or(RateLimit {
            remaining: Some(0),
            reset_at: None,
            retry_after_secs: None,
        })),
        403 => {
            let is_rate = rate_limit
                .is_some_and(|rl| rl.remaining == Some(0) || rl.retry_after_secs.is_some())
                || lower.contains("rate limit")
                || lower.contains("secondary rate")
                || lower.contains("abuse detection");
            if is_rate {
                HostingError::RateLimited(rate_limit.unwrap_or(RateLimit {
                    remaining: Some(0),
                    reset_at: None,
                    retry_after_secs: None,
                }))
            } else {
                HostingError::ForbiddenScope {
                    message: if body_msg.is_empty() {
                        "access forbidden or missing required token scope (HTTP 403)".into()
                    } else {
                        body_msg
                    },
                }
            }
        }
        404 => HostingError::NotFound,
        code => HostingError::Provider(if body_msg.is_empty() {
            format!("HTTP {code}")
        } else {
            format!("HTTP {code}: {body_msg}")
        }),
    }
}

fn extract_json_error_message(body: &[u8]) -> String {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) else {
        return String::new();
    };
    let msg = val
        .get("message")
        .and_then(|v| v.as_str())
        .or_else(|| val.get("error").and_then(|v| v.as_str()))
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("message"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("");
    let cleaned: String = msg
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut out = cleaned.trim().to_owned();
    witty_core::truncate_chars(&mut out, 200);
    out
}

pub(crate) fn classify_cli_stderr(stderr: &str) -> HostingError {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("dial tcp")
        || lower.contains("no such host")
        || lower.contains("temporary failure in name resolution")
        || lower.contains("error connecting")
        || lower.contains("connection refused")
        || lower.contains("network is unreachable")
        || lower.contains("i/o timeout")
        || lower.contains("context deadline exceeded")
    {
        return HostingError::Offline {
            message: if stderr.is_empty() {
                "cannot connect to host".into()
            } else {
                stderr.to_owned()
            },
        };
    }
    if lower.contains("401")
        || lower.contains("unauthorized")
        || lower.contains("bad credentials")
        || lower.contains("not logged into")
        || lower.contains("token is invalid")
        || lower.contains("token has expired")
    {
        return HostingError::AuthRequired {
            message: if stderr.is_empty() {
                "authentication required".into()
            } else {
                stderr.to_owned()
            },
        };
    }
    if lower.contains("403") || lower.contains("forbidden") {
        return HostingError::ForbiddenScope {
            message: if stderr.is_empty() {
                "forbidden".into()
            } else {
                stderr.to_owned()
            },
        };
    }
    HostingError::Provider(if stderr.is_empty() {
        "CLI command failed".into()
    } else {
        stderr.to_owned()
    })
}

/// Percent-encode a query parameter value or single URL path segment (RFC 3986 unreserved set).
pub(crate) fn percent_encode(input: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_continue_and_proxy_blocks_and_pagination_headers() {
        let raw = concat!(
            "HTTP/1.1 200 Connection established\r\n\r\n",
            "HTTP/2 100 Continue\r\n\r\n",
            "HTTP/2 200 OK\r\n",
            "Link: <https://api.github.com/user/repos?page=2>; rel=\"next\", <https://api.github.com/user/repos?page=1>; rel=\"prev\"\r\n",
            "X-RateLimit-Remaining: 42\r\n",
            "X-RateLimit-Reset: 1700000100\r\n",
            "\r\n",
            "[{\"id\":1}]"
        );
        let parsed = parse_http_include(raw.as_bytes()).unwrap();
        assert_eq!(parsed.status, 200);
        assert!(parsed.has_next_page());
        assert!(parsed.has_prev_page(2));
        let rl = parsed.rate_limit().unwrap();
        assert_eq!(rl.remaining, Some(42));
        assert_eq!(rl.reset_at, Some(UnixSeconds(1_700_000_100)));
        assert_eq!(parsed.body, b"[{\"id\":1}]");
    }

    #[test]
    fn percent_encodes_gitlab_nested_group_paths() {
        assert_eq!(
            percent_encode("group/sub-group/my repo"),
            "group%2Fsub-group%2Fmy%20repo"
        );
    }
}
