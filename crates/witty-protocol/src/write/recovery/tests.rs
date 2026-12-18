//! Check caps before any recovery request reaches a worker.
use super::*;

#[test]
fn recovery_caps_preserve_selection_and_reject_invalid_paths() {
    let new = |path: &str| Request::Import {
        path: WirePath::new(path).unwrap(),
    };
    assert!(new("/tmp/my.patch").valid());
    assert!(!new("relative").valid());
    let request = Request::Split {
        rows: [1, 3].into(),
        first: Message::cut("secret"),
        second: Message::cut("next"),
    };
    assert!(request.valid());
    assert!(!format!("{request:?}").contains("secret"));
    assert!(
        !Request::Recover {
            at: Oid::cut("main~1"),
            name: Name::cut("found")
        }
        .valid()
    );
}
