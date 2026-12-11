//! Random tokens from the OS random number generator.

use std::fmt::Write as _;

use crate::PlatformError;

/// Bytes of randomness in a nonce.
const NONCE_BYTES: usize = 16;

/// A fresh shell-integration nonce: 16 bytes from the OS random number
/// generator, as 32 lowercase hex characters.
///
/// # Errors
/// [`PlatformError::Random`] if the OS cannot supply random bytes.
pub fn random_nonce() -> Result<String, PlatformError> {
    let mut buf = [0u8; NONCE_BYTES];
    fill_random(&mut buf).map_err(PlatformError::Random)?;
    Ok(buf
        .iter()
        .fold(String::with_capacity(2 * NONCE_BYTES), |mut s, b| {
            // Writing to a String cannot fail.
            let _ = write!(s, "{b:02x}");
            s
        }))
}

/// Fills `buf` from `getrandom(2)`.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn fill_random(buf: &mut [u8]) -> std::io::Result<()> {
    use rustix::io::Errno;
    use rustix::rand::{GetRandomFlags, getrandom};

    let mut filled = 0;
    while filled < buf.len() {
        match getrandom(&mut buf[filled..], GetRandomFlags::empty()) {
            Ok(n) => filled += n,
            Err(Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Fills `buf` from `/dev/urandom`: Unix systems without `getrandom(2)` in
/// rustix (macOS among them).
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn fill_random(buf: &mut [u8]) -> std::io::Result<()> {
    fill_from_urandom(buf)
}

/// Reads `buf.len()` bytes from `/dev/urandom` (compiled on Linux for its test).
#[cfg(any(test, not(any(target_os = "linux", target_os = "android"))))]
fn fill_from_urandom(buf: &mut [u8]) -> std::io::Result<()> {
    use std::io::Read as _;

    std::fs::File::open("/dev/urandom")?.read_exact(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_nonce(s: &str) -> bool {
        s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }

    #[test]
    fn random_nonce_is_32_hex_and_varies() {
        let a = random_nonce().unwrap();
        let b = random_nonce().unwrap();
        assert!(is_nonce(&a), "{a:?}");
        assert!(is_nonce(&b), "{b:?}");
        assert_ne!(a, b);
    }

    #[test]
    fn the_urandom_reader_fills_the_whole_buffer() {
        // A read left all zero, or two equal reads, would mean the buffer was not filled.
        let mut a = [0u8; 32];
        let mut b = [0u8; 32];
        fill_from_urandom(&mut a).unwrap();
        fill_from_urandom(&mut b).unwrap();
        assert_ne!(a, [0u8; 32]);
        assert_ne!(a, b);
    }
}
