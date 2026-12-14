use super::*;

#[test]
fn config_defaults_match_the_constants() {
    let cfg = GitConfig::from_env();
    assert_eq!(cfg.program, PathBuf::from("git"));
    assert_eq!(cfg.timeout, Duration::from_secs(2));
    assert_eq!(cfg.backoff_start, Duration::from_secs(5));
    assert_eq!(cfg.backoff_max, Duration::from_secs(300));
    assert_eq!(cfg.recheck, Duration::from_secs(60));
    assert_eq!(MAX_GIT_OUTPUT, 65_536);
    assert_eq!(MAX_HEAD_BYTES, 4096);
    assert_eq!(MAX_GIT_CHILDREN, 1);
    assert_eq!(MAX_DISCOVERIES, 256);
    assert_eq!(GitProvider::new().id(), "git");
}

#[test]
fn one_word_takes_a_single_clean_line() {
    assert_eq!(one_word("topic\n"), Some("topic"));
    assert_eq!(one_word("feat/x"), Some("feat/x"));
    assert_eq!(one_word(""), None);
    assert_eq!(one_word("\n"), None);
    assert_eq!(one_word("a\nb\n"), None);
    assert_eq!(one_word("a b\n"), None);
    assert!(is_short_id("abc1234"));
    assert!(!is_short_id("abc"));
    assert!(!is_short_id("xyz1234"));
}
