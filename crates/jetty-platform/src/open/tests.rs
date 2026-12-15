use super::*;

#[test]
fn open_url_refuses_other_schemes() {
    let desktop = XdgDesktop;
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
        let err = desktop.open_url(url).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{url}");
    }
    assert!(check_web_url("https://example.org/a").is_ok());
    assert!(check_web_url("http://example.org/a").is_ok());
    for url in ["HTTPS://example.org", "Http://x", "hTtPs://x/y"] {
        assert!(check_web_url(url).is_ok(), "{url}");
    }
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
        assert_eq!(XdgDesktop.default_app(mime), None, "{mime:?}");
    }
    assert!(is_plain_mime("text/plain"));
    assert!(is_plain_mime("image/svg+xml"));
    assert!(is_plain_mime("application/vnd.ms-excel"));
}
