use super::*;

fn commit() -> Commit {
    Commit {
        message: "Summary\n\nBody".into(),
        amend: false,
        sign_off: false,
        sign: true,
        identity: None,
    }
}

#[test]
fn commit_text_is_bounded_and_never_part_of_debug() {
    let mut draft = commit();
    assert!(draft.valid());
    assert!(!format!("{draft:?}").contains("Summary"));
    for message in ["", "  \n", "\0hidden", "a\r\nb", "\x1b[2K", "\u{202e}msg"] {
        draft.message = message.into();
        assert!(!draft.valid());
    }
    draft.message = "x".repeat(MAX_MESSAGE + 1);
    assert!(!draft.valid());
}

#[test]
fn commit_identity_is_one_address_not_a_list_or_header() {
    let mut draft = commit();
    draft.identity = Some(Author {
        name: "Example Person".into(),
        email: "person+work@example.invalid".into(),
    });
    assert!(draft.valid());
    for address in [
        "",
        "<x@example.invalid>",
        "a b@example.invalid",
        "a\nb",
        "a@b,c@d",
    ] {
        draft.identity.as_mut().unwrap().email = address.into();
        assert!(!draft.valid());
    }
}
