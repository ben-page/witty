//! The single shift 3 introducer, which only the input encoders write.

use crate::encode::ESC;

/// Appends the single shift 3 introducer, `ESC O`.
pub(super) fn push_ss3(out: &mut Vec<u8>) {
    out.extend_from_slice(&[ESC, b'O']);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn introducer() {
        let mut out = Vec::new();
        push_ss3(&mut out);
        assert_eq!(out, b"\x1bO");
    }
}
