use super::*;

fn at_in(line: &str, needle: &str) -> usize {
    line.find(needle).unwrap() + 1
}

fn path(p: &str, line: Option<u32>, col: Option<u32>) -> DetectedKind {
    DetectedKind::Path {
        path: p.to_owned(),
        line,
        col,
    }
}

fn shown<'a>(line: &'a str, d: &Detected) -> &'a str {
    &line[d.range.clone()]
}

#[test]
fn a_url_loses_its_trailing_period() {
    let l = "see https://example.org/a.";
    let d = detect(l, at_in(l, "example")).unwrap();
    assert_eq!(d.kind, DetectedKind::Url("https://example.org/a".into()));
    assert_eq!(shown(l, &d), "https://example.org/a");
}

#[test]
fn a_url_keeps_a_paren_that_closes_its_own() {
    let l = "(https://en.wikipedia.org/wiki/Rust_(programming_language))";
    let d = detect(l, 10).unwrap();
    assert_eq!(
        d.kind,
        DetectedKind::Url("https://en.wikipedia.org/wiki/Rust_(programming_language)".into())
    );
    assert_eq!(d.range, 1..l.len() - 1);
}

#[test]
fn a_file_url_is_detected() {
    let l = "open file:///tmp/a.txt now";
    let d = detect(l, 8).unwrap();
    assert_eq!(d.kind, DetectedKind::Url("file:///tmp/a.txt".into()));
}

#[test]
fn a_path_with_line_and_column() {
    let l = "error at src/pty.rs:42:7: oops";
    let d = detect(l, at_in(l, "pty")).unwrap();
    assert_eq!(d.kind, path("src/pty.rs", Some(42), Some(7)));
    assert_eq!(shown(l, &d), "src/pty.rs:42:7");
}

#[test]
fn rustc_arrow_and_paren_suffix() {
    let l = "--> crates/a/src/lib.rs:12:5";
    let d = detect(l, 8).unwrap();
    assert_eq!(d.kind, path("crates/a/src/lib.rs", Some(12), Some(5)));
    let l = "foo.rs(12,3)";
    let d = detect(l, 1).unwrap();
    assert_eq!(d.kind, path("foo.rs", Some(12), Some(3)));
    assert_eq!(d.range, 0..l.len());
    let d = detect("foo.rs(12)", 1).unwrap();
    assert_eq!(d.kind, path("foo.rs", Some(12), None));
}

#[test]
fn a_bare_name_with_an_extension() {
    let l = "● Updated README.md";
    let d = detect(l, l.len() - 2).unwrap();
    assert_eq!(d.kind, path("README.md", None, None));
    assert_eq!(shown(l, &d), "README.md");
}

#[test]
fn and_or_is_detected_for_the_existence_check_to_reject() {
    let d = detect("and/or", 1).unwrap();
    assert_eq!(d.kind, path("and/or", None, None));
}

#[test]
fn backticks_stay_outside_the_range() {
    let l = "`/etc/hosts`";
    let d = detect(l, 4).unwrap();
    assert_eq!(d.kind, path("/etc/hosts", None, None));
    assert_eq!(d.range, 1..11);
}

#[test]
fn wide_characters_before_the_match_give_byte_ranges() {
    let l = "日本語 src/main.rs";
    let d = detect(l, l.len() - 3).unwrap();
    assert_eq!(d.range, 10..l.len());
    assert_eq!(shown(l, &d), "src/main.rs");
    // An offset inside a multi-byte character is rounded down, not a panic.
    assert_eq!(detect(l, 1), None);
}

#[test]
fn parens_after_a_word_enclose_the_path() {
    let l = "● Update(src/main.rs)";
    let d = detect(l, at_in(l, "src")).unwrap();
    assert_eq!(d.kind, path("src/main.rs", None, None));
    assert_eq!(shown(l, &d), "src/main.rs");
}

#[test]
fn a_multibyte_prefix_does_not_matter() {
    let l = "⎿  src/main.rs";
    let d = detect(l, l.len() - 2).unwrap();
    assert_eq!(d.kind, path("src/main.rs", None, None));
    assert_eq!(shown(l, &d), "src/main.rs");
}

#[test]
fn a_sentence_period_after_a_suffix_is_outside_the_range() {
    let l = "see src/main.rs:1.";
    let d = detect(l, 6).unwrap();
    assert_eq!(d.kind, path("src/main.rs", Some(1), None));
    assert_eq!(shown(l, &d), "src/main.rs:1");
}

#[test]
fn a_trailing_colon_is_dropped() {
    let l = "src/a.rs:12:5: error";
    let d = detect(l, 2).unwrap();
    assert_eq!(d.kind, path("src/a.rs", Some(12), Some(5)));
    assert_eq!(shown(l, &d), "src/a.rs:12:5");
    let d = detect("src/a.rs:", 2).unwrap();
    assert_eq!(d.kind, path("src/a.rs", None, None));
}

#[test]
fn relative_prefixes_are_paths() {
    assert_eq!(detect("./run", 1).unwrap().kind, path("./run", None, None));
    assert_eq!(detect("../a", 1).unwrap().kind, path("../a", None, None));
    assert_eq!(detect("~/a", 1).unwrap().kind, path("~/a", None, None));
}

#[test]
fn whitespace_and_plain_words_are_not_links() {
    assert_eq!(detect("hello world", 5), None);
    assert_eq!(detect("hello world", 1), None);
    assert_eq!(detect("hello world", 8), None);
    assert_eq!(detect("hello", 99), None);
    assert_eq!(detect("version 3.14 here", 10), None);
    assert_eq!(detect("javascript:x", 2), None);
}

#[test]
fn abbreviations_are_not_paths() {
    for l in ["e.g", "i.e.", "E.g", "a.k.a", "n.b", "p.s"] {
        assert_eq!(detect(l, 0), None, "{l}");
    }
    assert_eq!(
        detect("a.c:3:1", 0).unwrap().kind,
        path("a.c", Some(3), Some(1))
    );
    assert_eq!(detect("x.h", 0).unwrap().kind, path("x.h", None, None));
}

#[test]
fn slashes_and_dots_alone_are_not_paths() {
    for l in ["//", "///", "/.", "/..", "//."] {
        assert_eq!(detect(l, 0), None, "{l}");
    }
    assert_eq!(detect("/a", 0).unwrap().kind, path("/a", None, None));
    assert_eq!(
        detect("//srv/x", 0).unwrap().kind,
        path("//srv/x", None, None)
    );
}

#[test]
fn windows_paths_are_not_links() {
    for l in [r"C:\foo.rs", "C:/foo.rs", r"c:\x", r"C:\foo.rs:3"] {
        assert_eq!(detect(l, 0), None, "{l}");
    }
    assert_eq!(
        detect("a:b/c.rs", 0).unwrap().kind,
        path("a:b/c.rs", None, None)
    );
}

#[test]
fn a_tilde_user_path_is_not_a_link() {
    assert_eq!(detect("~user/x", 0), None);
    assert_eq!(detect("~/x", 0).unwrap().kind, path("~/x", None, None));
}

/// The most work `detect` may do per byte of its line.
const WORK_PER_BYTE: usize = 32;

#[test]
fn detection_work_is_linear() {
    let cases = [
        "a".repeat(4096),
        format!("sandbox:/{}(42,7)", "a".repeat(4000)),
        format!("sandbox:/{}?", "a".repeat(4000)),
        "(".repeat(4096),
        format!("a{}", ")".repeat(4096)),
        format!("{}{}", "http://".repeat(500), ")".repeat(500)),
        format!("{}{}", "https://(".repeat(400), ")]}".repeat(200)),
        format!("{}{}", "file://[{(".repeat(300), ")]}.,".repeat(200)),
        format!("src/a.rs:{}", "1:".repeat(2000)),
        // A `(` the trim must not look for again at each `)`, nor read the digits after again.
        format!("a({}", "),".repeat(2000)),
        format!("a({}{}", "1".repeat(2000), ")".repeat(2000)),
    ];
    for l in &cases {
        for at in [0, l.len() / 2, l.len() - 1] {
            let mut work = 0;
            let found = detect_metered(l, at, &mut work);
            assert_eq!(found, detect(l, at));
            assert!(
                work <= WORK_PER_BYTE * l.len(),
                "{work} work for {} bytes at {at}: {}…",
                l.len(),
                &l[..16]
            );
        }
    }
    // A word with no path or URL shape, and a run of openers, are nothing.
    let l = "a".repeat(4096);
    for at in [0, 2048, 4095] {
        assert_eq!(detect(&l, at), None);
    }
    assert_eq!(detect(&"(".repeat(4096), 100), None);
    // A trailing closer is still outside the range.
    let l = format!("{}{}", "http://".repeat(500), ")".repeat(500));
    assert_eq!(detect(&l, l.len() - 1), None);
}

#[test]
fn the_token_keeps_what_the_range_trims() {
    let l = "see https://example.org/a. ok";
    let d = detect(l, at_in(l, "example")).unwrap();
    assert_eq!(shown(l, &d), "https://example.org/a");
    assert_eq!(&l[d.token.clone()], "https://example.org/a.");

    let l = "(https://en.wikipedia.org/wiki/Rust_(programming_language))";
    let d = detect(l, 10).unwrap();
    assert_eq!(d.token, 1..l.len());

    let l = "at src/a.rs:3, then";
    let d = detect(l, at_in(l, "src")).unwrap();
    assert_eq!(shown(l, &d), "src/a.rs:3");
    assert_eq!(&l[d.token.clone()], "src/a.rs:3,");

    // A path stops at a bracket, and so does its token.
    let l = "[src/a.rs]";
    let d = detect(l, 2).unwrap();
    assert_eq!((d.range.clone(), d.token.clone()), (1..9, 1..9));
}

fn detect_all(text: &str) -> impl Iterator<Item = Detected> + '_ {
    quick_select(text).map(|hint| match hint {
        Hint::Link(link) => link,
        Hint::Copy { .. } => panic!("unexpected copy hint"),
    })
}

#[test]
fn hints_keep_the_hover_target_and_original_byte_offsets() {
    let text = "日本語 Update(src/lib.rs:3:2) [README.md](https://example.org/a_(b))\u{3000}file:///tmp/a. src/別.rs(9)";
    let matches = detect_all(text).collect::<Vec<_>>();
    assert_eq!(
        matches.iter().map(|d| shown(text, d)).collect::<Vec<_>>(),
        [
            "src/lib.rs:3:2",
            "README.md",
            "https://example.org/a_(b)",
            "file:///tmp/a",
            "src/別.rs(9)"
        ]
    );
    for link in matches {
        for at in link.range.clone() {
            assert_eq!(detect(text, at).as_ref(), Some(&link));
        }
    }
}

#[test]
fn hints_cannot_extract_a_path_inside_an_alias_or_url() {
    let text = "sandbox://[::1]/secret (sandbox:/tmp/ok:5) https://example.org/[test.rs] sandbox:bad[/secret]";
    let matches = detect_all(text).collect::<Vec<_>>();
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].kind, path("/tmp/ok", Some(5), None));
    assert_eq!(shown(text, &matches[1]), "https://example.org/[test.rs]");
}

#[test]
fn dense_hint_tokens_stop_at_the_callers_limit() {
    let text = format!(
        "{}{}{}",
        "(".repeat(1000),
        "[x.rs]".repeat(500),
        "http://".repeat(500)
    );
    let links = detect_all(&text).take(8).collect::<Vec<_>>();
    assert_eq!(links.len(), 8);
    assert_eq!(links[7].range, 1043..1047);
    assert_eq!(detect_all(&text).count(), 501);
}

#[test]
fn addresses_and_revisions_can_only_be_copied() {
    let text = "日 [2001:db8::1]:443 192.0.2.1:22, ::ffff:192.0.2.7 1aBCdef. abcdef0123456789 https://192.0.2.2/0abcdef ./abcdeff";
    let matches = quick_select(text)
        .map(|hint| match hint {
            Hint::Link(link) => (true, &text[link.range]),
            Hint::Copy { range, .. } => (false, &text[range]),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        matches,
        [
            (false, "2001:db8::1"),
            (false, "192.0.2.1"),
            (false, "::ffff:192.0.2.7"),
            (false, "1aBCdef"),
            (false, "abcdef0123456789"),
            (true, "https://192.0.2.2/0abcdef"),
            (true, "./abcdeff")
        ]
    );
}

#[test]
fn copy_hints_keep_the_cut_boundary_and_skip_invalid_tokens() {
    let text = "999.0.0.5 192.0.2.2:65536 12345678 abc123 abcdefg 2aBcDeF, sandbox://[::1]/secret";
    let hints = quick_select(text).collect::<Vec<_>>();
    assert_eq!(hints.len(), 1);
    let Hint::Copy { range, token } = &hints[0] else {
        panic!("copy hint")
    };
    assert_eq!(&text[range.clone()], "2aBcDeF");
    assert_eq!(&text[token.clone()], "2aBcDeF,");
    assert_eq!(quick_select(&"a".repeat(65)).count(), 0);
}
