//! Shared editor and worker validation.
use super::Settings;
#[test]
fn scoped_tools_and_identity_round_trip() {
    let text = "issues\thttps://example.invalid/issues/{id}\ndefault\tA\ta@example.invalid\ndiff\tCompare\t/bin/tool\t--\t{old}\t{new}";
    let s = Settings::parse(text).unwrap_or_else(|_| panic!());
    assert_eq!(s.encode().as_deref(), Ok(text));
    assert_eq!(
        s.issue("123").as_deref(),
        Some("https://example.invalid/issues/123")
    );
    assert!(s.issue("1/../../").is_none());
}
#[test]
fn reject_incomplete_or_ambiguous_actions() {
    for bad in [
        "file\tOpen\trelative\t{path}",
        "file\tOpen\t/bin/x\t{commit}",
        "diff\tDiff\t/bin/diff\t{old}",
        "issues\thttps://example.invalid@other/{id}",
        "issues\tfile:///tmp/{id}",
        "default\tme\tbad",
        "default\ta\ta@a\ndefault\tb\tb@b",
    ] {
        assert!(Settings::parse(bad).is_err());
    }
}
