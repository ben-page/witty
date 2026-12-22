//! Tests of the names the case format rejects.

use super::*;

#[test]
fn bad_names_are_errors() {
    let key = |k: &str| format!("{{ key = {{ key = {k} }} }}");
    let cursor = "cursor = [0, 0]";
    let cell = |fields: &str| format!("cells = [ {{ row = 0, col = 0, {fields} }} ]");
    for (header, steps, expect, word) in [
        (
            "",
            String::new(),
            "modes = { set = [\"?2\"] }".to_owned(),
            "?2",
        ),
        (
            "",
            String::new(),
            "modes = { set = [\"5\"] }".to_owned(),
            "\"5\"",
        ),
        (
            "",
            String::new(),
            "modes = { set = [\"?7\"], reset = [\"?7\"] }".to_owned(),
            "both",
        ),
        (
            "",
            String::new(),
            "cursor_shape = \"beam\"".to_owned(),
            "beam",
        ),
        (
            "",
            String::new(),
            "output = [ { event = \"beep x\" } ]".to_owned(),
            "beep",
        ),
        (
            "",
            String::new(),
            "output = [ { event = \"bell\", reply = \"a\" } ]".to_owned(),
            "output",
        ),
        ("", String::new(), "output = [ {} ]".to_owned(), "output"),
        ("", key("\"hyperspace\""), cursor.to_owned(), "hyperspace"),
        (
            "",
            "{ key = { key = \"a\", mods = [\"fn\"] } }".to_owned(),
            cursor.to_owned(),
            "fn",
        ),
        (
            "",
            "{ key = { key = \"a\", kind = \"tap\" } }".to_owned(),
            cursor.to_owned(),
            "tap",
        ),
        (
            "",
            "{ focus = \"sideways\" }".to_owned(),
            cursor.to_owned(),
            "sideways",
        ),
        (
            "",
            "{ mouse = { kind = \"press\", button = \"thumb\", row = 0, col = 0 } }".to_owned(),
            cursor.to_owned(),
            "thumb",
        ),
        ("", String::new(), cell("fg = \"#12\""), "#12"),
        ("", String::new(), cell("bg = \"256\""), "256"),
        ("", String::new(), cell("kind = \"half\""), "half"),
        (
            "",
            String::new(),
            "kitty_flags = 32".to_owned(),
            "kitty_flags",
        ),
        (
            "",
            String::new(),
            "modify_other_keys = 3".to_owned(),
            "modify_other_keys",
        ),
    ] {
        let message = err_message(parse_file("t.toml", &doc(header, &steps, &expect)));
        assert!(message.contains(word), "{expect}{steps}: {message}");
        assert!(message.contains("\"c\""), "{message}");
    }
}

#[test]
fn rejects_unknown_or_conflicting_reply_names() {
    for (header, word) in [
        (r#"config = { replies_off = ["da1"] }"#, "da1"),
        (r#"config = { replies_on = ["da1"] }"#, "da1"),
        (
            r#"config = { replies_on = ["status"], replies_off = ["status"] }"#,
            "both",
        ),
    ] {
        let message = err_message(parse_file("t.toml", &doc(header, "", "cursor = [0, 0]")));
        assert!(message.contains(word), "{message}");
    }
}
