use super::*;

#[test]
fn host_name_accepts_canonical_hosts_and_optional_ports() {
    let gh = HostName::parse("GitHub.COM").unwrap();
    assert_eq!(gh.as_str(), "github.com");
    assert_eq!(gh.host_only(), "github.com");

    let self_hosted = HostName::parse("GitLab.Internal.Example:8443").unwrap();
    assert_eq!(self_hosted.as_str(), "gitlab.internal.example:8443");
    assert_eq!(self_hosted.host_only(), "gitlab.internal.example");

    let local = HostName::parse("github.localhost").unwrap();
    assert_eq!(local.as_str(), "github.localhost");
}

#[test]
fn host_name_rejects_malformed_and_injection_inputs() {
    for bad in [
        "",
        " ",
        "-evil.example",
        "evil-.example",
        "a..b.example",
        ".github.com",
        "github.com.",
        "github.com/foo",
        "github.com?x=1",
        "github.com#frag",
        "user:pass@github.com",
        "user@github.com",
        "github.com\nX-Header: 1",
        "github.com ",
        " github.com",
        "github.com:",
        "github.com:0",
        "github.com:70000",
        "github.com:abc",
        "https://github.com",
        "git\u{202e}hub.com",
    ] {
        assert!(HostName::parse(bad).is_err(), "should reject {bad:?}");
    }
}

#[test]
fn remote_url_matcher_parses_https_ssh_scp_and_nested_gitlab_groups() {
    let cases = [
        (
            "https://github.com/ben-page/witty.git",
            "github.com",
            "ben-page",
            "witty",
        ),
        (
            "https://GITHUB.COM/ben-page/witty",
            "github.com",
            "ben-page",
            "witty",
        ),
        ("git@github.com:org/repo.git", "github.com", "org", "repo"),
        (
            "ssh://git@gitlab.example:2222/a/b/c.git",
            "gitlab.example:2222",
            "a/b",
            "c",
        ),
        (
            "git@gitlab.example.com:team/sub-group/deep/service",
            "gitlab.example.com",
            "team/sub-group/deep",
            "service",
        ),
        (
            "https://git.corp.example:8443/group/sub/project.git/",
            "git.corp.example:8443",
            "group/sub",
            "project",
        ),
    ];
    for (url, host, owner, repo) in cases {
        let parsed = parse_remote_url(url).unwrap_or_else(|| panic!("expected parse for {url}"));
        assert_eq!(parsed.host.as_str(), host, "{url}");
        assert_eq!(parsed.owner_path, owner, "{url}");
        assert_eq!(parsed.repo_name, repo, "{url}");
    }
}

#[test]
fn remote_url_matcher_rejects_credentials_traversal_and_local_paths() {
    for bad in [
        "",
        "/srv/git/witty.git",
        "file:///srv/git/witty.git",
        "https://token@github.com/a/b",
        "https://user:pass@github.com/a/b.git",
        "ssh://user:pass@github.com/a/b.git",
        "https://github.com/a/../b",
        "https://github.com/a/./b",
        "https://github.com/only-one-segment",
        "https://github.com/a/b?token=secret",
        "https://github.com/a/b#frag",
        "git@github.com:a/b\\c",
        "git@github.com:../escape",
        "ext::sh -c evil",
        "ftp://github.com/a/b",
        "https://-bad.example/a/b",
    ] {
        assert_eq!(parse_remote_url(bad), None, "should reject {bad:?}");
    }
}

#[test]
fn browser_url_validation_pins_scheme_and_exact_host() {
    let gh = HostName::parse("github.com").unwrap();
    assert!(validate_browser_url(
        "https://github.com/ben-page/witty",
        &gh
    ));
    assert!(validate_browser_url(
        "https://GITHUB.COM/ben-page/witty/pull/750",
        &gh
    ));
    assert!(validate_browser_url("http://github.com/a/b", &gh));

    for bad in [
        "https://evil.example/a/b",
        "https://github.com.evil.example/a/b",
        "https://evil.github.com/a/b",
        "https://user@github.com/a/b",
        "https://github.com:8443/a/b",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "https://github.com/a\nb",
        "https://github.com/a b",
        "",
    ] {
        assert!(!validate_browser_url(bad, &gh), "should reject {bad:?}");
    }

    let custom = HostName::parse("gitlab.example:8443").unwrap();
    assert!(validate_browser_url(
        "https://gitlab.example:8443/g/p/-/merge_requests/1",
        &custom
    ));
    assert!(!validate_browser_url("https://gitlab.example/g/p", &custom));
}

#[test]
fn github_notification_url_translation_handles_subjects_fallback_and_cross_host_rejection() {
    let gh = HostName::parse("github.com").unwrap();
    assert_eq!(
        github_notification_web_url(
            &gh,
            "o/r",
            Some("https://api.github.com/repos/o/r/pulls/42"),
        )
        .as_deref(),
        Some("https://github.com/o/r/pull/42")
    );
    assert_eq!(
        github_notification_web_url(
            &gh,
            "o/r",
            Some("https://api.github.com/repos/o/r/issues/7"),
        )
        .as_deref(),
        Some("https://github.com/o/r/issues/7")
    );
    assert_eq!(
        github_notification_web_url(
            &gh,
            "o/r",
            Some("https://api.github.com/repos/o/r/commits/abc1234"),
        )
        .as_deref(),
        Some("https://github.com/o/r/commit/abc1234")
    );
    assert_eq!(
        github_notification_web_url(
            &gh,
            "o/r",
            Some("https://api.github.com/repos/o/r/releases/99"),
        )
        .as_deref(),
        Some("https://github.com/o/r/releases")
    );
    // Unknown subject type falls back safely to the repository URL.
    assert_eq!(
        github_notification_web_url(
            &gh,
            "o/r",
            Some("https://api.github.com/repos/o/r/discussions/5"),
        )
        .as_deref(),
        Some("https://github.com/o/r")
    );
    // Cross-host subject API URL is rejected.
    assert_eq!(
        github_notification_web_url(&gh, "o/r", Some("https://evil.example/repos/o/r/pulls/42"),),
        None
    );

    // Self-hosted GHE `/api/v3/repos/...` URLs translate to the GHE host.
    let ghe = HostName::parse("ghe.corp.example").unwrap();
    assert_eq!(
        github_notification_web_url(
            &ghe,
            "team/app",
            Some("https://ghe.corp.example/api/v3/repos/team/app/pulls/11"),
        )
        .as_deref(),
        Some("https://ghe.corp.example/team/app/pull/11")
    );
}

#[test]
fn delete_confirmation_requires_exact_host_owner_repo_match() {
    let target = DeleteRepoTarget {
        host: HostName::parse("github.com").unwrap(),
        owner_path: "ben-page".into(),
        repo_name: "witty".into(),
    };
    assert_eq!(
        delete_confirmation_target(&target),
        "github.com/ben-page/witty"
    );
    assert!(matches_delete_confirmation(
        &target,
        "github.com/ben-page/witty"
    ));
    for wrong in [
        "",
        "ben-page/witty",
        "GITHUB.COM/ben-page/witty",
        "github.com/Ben-Page/witty",
        " github.com/ben-page/witty",
        "github.com/ben-page/witty ",
        "gitlab.com/ben-page/witty",
        "github.com/ben-page/witty.git",
    ] {
        assert!(
            !matches_delete_confirmation(&target, wrong),
            "should reject {wrong:?}"
        );
    }
}

#[test]
fn page_request_clamps_bounds() {
    let low = PageRequest::new(0, 0);
    assert_eq!(low.page, 1);
    assert_eq!(low.per_page, 1);

    let high = PageRequest::new(5, 200);
    assert_eq!(high.page, 5);
    assert_eq!(high.per_page, MAX_PAGE_SIZE);
}
