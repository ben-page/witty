use super::*;

fn r(raw: &RawLink, dir: Option<&str>, remote: bool) -> Option<LinkTarget> {
    resolve(raw, &Base { dir, remote }, Some("/home/u"), "myhost")
}

fn uri(s: &str) -> RawLink {
    RawLink::Uri(s.into())
}

#[test]
fn refuses_other_schemes() {
    for (u, s) in [
        ("javascript:x", "javascript"),
        ("ssh://h", "ssh"),
        ("mailto:a@b", "mailto"),
    ] {
        assert_eq!(
            r(&uri(u), None, false),
            Some(LinkTarget::Refused(Refusal::Scheme(s.into())))
        );
    }
}

#[test]
fn refuses_remote_file_hosts() {
    assert_eq!(
        r(&uri("file://other/etc/x"), None, false),
        Some(LinkTarget::Refused(Refusal::RemoteHost("other".into())))
    );
    let file = |p: &str| {
        Some(LinkTarget::File {
            path: p.into(),
            line: None,
            col: None,
        })
    };
    assert_eq!(r(&uri("file://localhost/a%20b"), None, false), file("/a b"));
    assert_eq!(r(&uri("file:///a"), None, false), file("/a"));
    assert_eq!(r(&uri("file://myhost/a"), None, false), file("/a"));
}

#[test]
fn http_urls_resolve_even_when_remote() {
    assert_eq!(
        r(&uri("https://x.org/a"), None, true),
        Some(LinkTarget::Url("https://x.org/a".into()))
    );
    assert_eq!(
        r(
            &RawLink::Text(DetectedKind::Url("http://x".into())),
            None,
            true
        ),
        Some(LinkTarget::Url("http://x".into()))
    );
}

fn rel(p: &str) -> RawLink {
    RawLink::Text(DetectedKind::Path {
        path: p.to_owned(),
        line: Some(3),
        col: None,
    })
}

#[test]
fn paths_join_the_folder_and_normalise() {
    assert_eq!(
        r(&rel("src/../../lib.rs"), Some("/r/x"), false),
        Some(LinkTarget::File {
            path: "/r/lib.rs".into(),
            line: Some(3),
            col: None
        })
    );
    let f = |p: &str| {
        Some(LinkTarget::File {
            path: p.into(),
            line: Some(3),
            col: None,
        })
    };
    assert_eq!(r(&rel("../../../a"), Some("/r"), false), f("/a"));
    assert_eq!(r(&rel("/abs/./b"), None, false), f("/abs/b"));
    assert_eq!(r(&rel("~/c"), None, false), f("/home/u/c"));
    assert_eq!(
        resolve(
            &rel("~/c"),
            &Base {
                dir: None,
                remote: false
            },
            None,
            "h"
        ),
        None
    );
}

#[test]
fn unresolvable_paths_are_not_links() {
    assert_eq!(r(&rel("a/b"), None, false), None);
    assert_eq!(r(&rel("/abs"), Some("/r"), true), None);
}

#[test]
fn a_uri_over_4096_bytes_is_dropped() {
    let long = format!("https://x.org/{}", "a".repeat(MAX_URI_BYTES));
    assert_eq!(r(&RawLink::Uri(long), None, false), None);
    let exact = format!("https://x.org/{}", "a".repeat(MAX_URI_BYTES - 14));
    assert_eq!(exact.len(), MAX_URI_BYTES);
    assert!(r(&RawLink::Uri(exact), None, false).is_some());
    let over = format!("https://x.org/{}", "a".repeat(MAX_URI_BYTES - 13));
    assert_eq!(r(&RawLink::Uri(over), None, false), None);
}

#[test]
fn file_urls_are_not_links_when_remote() {
    assert_eq!(r(&uri("file:///x"), None, true), None);
    assert_eq!(r(&uri("file://localhost/x"), None, true), None);
}

#[test]
fn a_file_url_drops_its_query_and_fragment() {
    let file = |p: &str| {
        Some(LinkTarget::File {
            path: p.into(),
            line: None,
            col: None,
        })
    };
    assert_eq!(r(&uri("file:///a/b.rs#L3"), None, false), file("/a/b.rs"));
    assert_eq!(
        r(&uri("file:///a/b.rs?x=1#y"), None, false),
        file("/a/b.rs")
    );
    // An encoded `#` is part of the name.
    assert_eq!(
        r(&uri("file:///a/b%23c.rs"), None, false),
        file("/a/b#c.rs")
    );
    assert_eq!(r(&uri("file://localhost?x"), None, false), None);
    assert_eq!(
        r(&uri("file://elsewhere#/x"), None, false),
        Some(LinkTarget::Refused(Refusal::RemoteHost("elsewhere".into())))
    );
}

#[test]
fn only_another_machine_is_remote() {
    // Through the crate root, as jetty-server reaches it.
    use crate::host_is_remote;
    assert!(!host_is_remote("", "box"));
    assert!(!host_is_remote("localhost", "box"));
    assert!(!host_is_remote("LocalHost", "box"));
    assert!(!host_is_remote("box", "box"));
    // Host names compare without ASCII case, as DNS names do.
    assert!(!host_is_remote("BOX", "box"));
    assert!(host_is_remote("elsewhere", "box"));
    // An unknown local name: only an empty host or localhost is local.
    assert!(host_is_remote("box", ""));
    assert!(!host_is_remote("", ""));
}
