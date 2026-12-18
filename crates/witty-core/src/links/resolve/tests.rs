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
    // Through the crate root, as witty-server reaches it.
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

#[test]
fn sandbox_aliases_are_absolute_files_in_both_forms() {
    for (suffix, line, col) in [
        ("", None, None),
        (":12", Some(12), None),
        (":12:5", Some(12), Some(5)),
        ("(12,5)", Some(12), Some(5)),
    ] {
        let name = format!("sandbox:/tmp/a/../résumé.md{suffix}");
        let shown = format!("see ({name}), now");
        let expected = Some(LinkTarget::File {
            path: "/tmp/résumé.md".to_owned(),
            line,
            col,
        });
        for at in [5, 14, name.len() + 4] {
            let found = crate::detect_link(&shown, at).unwrap();
            assert_eq!(&shown[found.range], name);
            assert_eq!(&shown[found.token], format!("{name}),"));
            for raw in [RawLink::Text(found.kind), uri(&name)] {
                assert_eq!(r(&raw, None, false), expected, "{name}");
                assert_eq!(r(&raw, Some("/decoy"), false), expected, "{name}");
                assert_eq!(r(&raw, Some("/decoy"), true), None, "{name}");
            }
        }
    }
    assert_eq!(
        r(&rel("sandbox:/tmp/a.md"), Some("/decoy"), false),
        r(&rel("/tmp/a.md"), None, false)
    );
}

#[test]
fn invalid_sandbox_forms_cannot_fall_back_to_a_relative_file() {
    for name in [
        "sandbox:",
        "sandbox:/",
        "sandbox://host/tmp/x",
        "sandbox:///tmp/x",
        "sandbox://[::1]/tmp/x",
        "sandbox:~/tmp/x",
        "sandbox:relative/path",
        "sandbox:relative.md",
        "sandbox:../tmp/x",
        "SANDBOX:/tmp/x",
        "SandBox:/tmp/x",
        "sandbox:/tmp/%20",
        "sandbox:/tmp/%",
        "sandbox:/tmp/x?y",
        "sandbox:/tmp/x?",
        "sandbox:/tmp/x#y",
        "sandbox:/tmp/x\\y",
        "sandbox:/tmp/x\0y",
        "sandbox:/tmp/file:///other",
        "sandbox:/tmp/./../?",
    ] {
        for at in [0, name.len() - 1] {
            assert!(crate::detect_link(name, at).is_none(), "{name:?} at {at}");
        }
        for raw in [rel(name), uri(name)] {
            assert!(
                !matches!(
                    r(&raw, Some("/decoy"), false),
                    Some(LinkTarget::File { .. } | LinkTarget::Url(_))
                ),
                "{name:?}"
            );
        }
    }
}

#[test]
fn sandbox_limit_includes_the_prefix_and_suffix() {
    let path = format!(
        "sandbox:/{}:1",
        "a".repeat(MAX_URI_BYTES - "sandbox:/:1".len())
    );
    assert!(matches!(
        r(&uri(&path), None, false),
        Some(LinkTarget::File { .. })
    ));
    assert!(crate::detect_link(&path, 2).is_some());
    let long = format!("{path}0");
    assert_eq!(r(&uri(&long), None, false), None);
    assert!(crate::detect_link(&long, 2).is_none());
}

#[test]
fn a_sandbox_authority_inside_parentheses_has_no_local_tail() {
    for lead in ["", "see ", "see"] {
        let line = format!("{lead}(sandbox://[::1]/tmp/README.md)");
        let at = line.find("README").unwrap();
        assert_eq!(crate::detect_link(&line, at), None, "{line}");
    }
}
