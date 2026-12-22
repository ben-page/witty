//! VT byte writers shared by the parser, the input encoders and the state writer.

mod sgr;
pub(crate) use sgr::write_sgr;

/// The escape byte.
pub(crate) const ESC: u8 = 0x1b;

/// Appends the control sequence introducer, `ESC [`.
pub(crate) fn push_csi(out: &mut Vec<u8>) {
    out.extend_from_slice(&[ESC, b'[']);
}

/// Appends `n` in ASCII decimal with no leading zeros.
pub(crate) fn push_decimal(out: &mut Vec<u8>, n: u32) {
    let mut digits = [0u8; 10];
    let mut start = digits.len();
    let mut rest = n;
    loop {
        start -= 1;
        digits[start] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    out.extend_from_slice(&digits[start..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(n: u32) -> String {
        let mut out = Vec::new();
        push_decimal(&mut out, n);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn decimals() {
        assert_eq!(decimal(0), "0");
        assert_eq!(decimal(7), "7");
        assert_eq!(decimal(10), "10");
        assert_eq!(decimal(65_536), "65536");
        assert_eq!(decimal(u32::MAX), "4294967295");
    }

    #[test]
    fn introducer() {
        let mut out = Vec::new();
        push_csi(&mut out);
        assert_eq!(out, b"\x1b[");
    }
}
