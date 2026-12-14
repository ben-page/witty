//! The panic guard around every adapter call.

use std::panic::{AssertUnwindSafe, catch_unwind};

/// Runs `f`, turning a panic into `None` (logged with the call's label and the panic message): a
/// misbehaving adapter loses its terminal, never the host (standards §2, panics).
pub(crate) fn guarded<R>(what: &str, f: impl FnOnce() -> R) -> Option<R> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => Some(r),
        Err(payload) => {
            tracing::error!(
                what,
                message = jetty_core::panic_message(&*payload),
                "agent adapter panicked"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::panic::resume_unwind;

    use super::*;

    #[test]
    fn a_panic_is_none_and_a_value_is_some() {
        assert_eq!(guarded("ok", || 5), Some(5));
        assert_eq!(
            guarded("boom", || -> u8 { resume_unwind(Box::new("x")) }),
            None
        );
    }
}
