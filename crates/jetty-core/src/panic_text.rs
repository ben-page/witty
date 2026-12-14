//! The text a caught panic carried.

use std::any::Any;

/// The text of a panic payload that is a `&'static str` or a `String` (what `panic!` makes), else `None`.
#[must_use]
pub fn panic_text(payload: &(dyn Any + Send)) -> Option<&str> {
    if let Some(s) = payload.downcast_ref::<&str>() {
        Some(s)
    } else {
        payload.downcast_ref::<String>().map(String::as_str)
    }
}

/// [`panic_text`], or a note that the payload was not text, for a log line.
#[must_use]
pub fn panic_message(payload: &(dyn Any + Send)) -> &str {
    panic_text(payload).unwrap_or("(the panic payload was not text)")
}

#[cfg(test)]
mod tests {
    use std::panic::{catch_unwind, panic_any};

    use super::*;

    fn payload_of(f: impl FnOnce() + std::panic::UnwindSafe) -> Box<dyn Any + Send> {
        catch_unwind(f).unwrap_err()
    }

    #[test]
    fn a_str_or_string_payload_is_its_text() {
        assert_eq!(
            panic_text(&*payload_of(|| panic!("literal"))),
            Some("literal")
        );
        let n = 3;
        assert_eq!(
            panic_text(&*payload_of(|| panic!("formatted {n}"))),
            Some("formatted 3")
        );
        assert_eq!(panic_text(&*payload_of(|| panic_any("lit"))), Some("lit"));
    }

    #[test]
    fn another_payload_is_not_text() {
        let fallback = "(the panic payload was not text)";
        let number = payload_of(|| panic_any(7_u8));
        let boxed = payload_of(|| panic_any(Box::new("boxed")));
        assert_eq!(panic_text(&*number), None);
        // A boxed `&str` is not a `&str`.
        assert_eq!(panic_text(&*boxed), None);
        assert_eq!(panic_message(&*number), fallback);
        assert_eq!(panic_message(&*boxed), fallback);
    }
}
