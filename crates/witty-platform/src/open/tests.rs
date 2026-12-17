use super::*;

/// A callback for a call whose failure the test does not watch.
pub(super) fn unwatched() -> OnOpenerFailure {
    Box::new(|_| {})
}

#[test]
fn open_url_refuses_other_schemes() {
    let desktop = XdgDesktop::new(None, None, None);
    for url in [
        "file:///etc/passwd",
        "javascript:x",
        "ftp://example.org",
        " https://example.org",
        "Javascript:x",
        "https://",
        "http://",
        "",
    ] {
        let err = desktop.open_url(url, unwatched()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{url}");
    }
    assert!(check_web_url("https://example.org/a").is_ok());
    assert!(check_web_url("http://example.org/a").is_ok());
    for url in ["HTTPS://example.org", "Http://x", "hTtPs://x/y"] {
        assert!(check_web_url(url).is_ok(), "{url}");
    }
}

#[test]
fn a_non_ascii_url_is_checked_without_panic() {
    // A multi-byte character where the scheme's bytes are: the check never slices inside a character.
    for url in [
        "htt\u{e9}s://x",
        "\u{ff48}ttps://x",
        "https:\u{e9}",
        "https:\u{4f8b}//x",
    ] {
        let err = check_web_url(url).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{url}");
    }
    assert!(check_web_url("https://\u{4f8b}\u{3048}.jp/").is_ok());
}

#[test]
fn default_app_refuses_a_bad_mime_type() {
    for mime in [
        "",
        "text",
        "text/",
        "/plain",
        "-h/x",
        "a/b c",
        "a/b\n",
        "a/b/c",
        "text/plain; rm",
    ] {
        assert_eq!(
            XdgDesktop::new(None, None, None).default_app(mime),
            None,
            "{mime:?}"
        );
    }
    assert!(is_plain_mime("text/plain"));
    assert!(is_plain_mime("image/svg+xml"));
    assert!(is_plain_mime("application/vnd.ms-excel"));
}
