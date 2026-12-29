//! Notes that nobody reads without the password: AES-256 with a key that takes a while to make from it.

use windows::Win32::Security::Cryptography::*;
use windows::core::{Owned, Result};

/// Times the password is mixed. It is what makes trying many of them slow.
const ROUNDS: u64 = 600_000;
const TAG: usize = 16;
const NONCE: usize = 12;

pub type Key = [u8; 32];

pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    let status = unsafe { BCryptGenRandom(None, &mut out, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "Windows gives no random numbers");
    out
}

/// It takes a moment, on purpose.
pub fn key(password: &str, salt: &[u8]) -> Option<Key> {
    let mut out = [0u8; 32];
    let status = unsafe { BCryptDeriveKeyPBKDF2(BCRYPT_HMAC_SHA256_ALG_HANDLE, Some(password.as_bytes()), Some(salt), ROUNDS, &mut out, 0) };
    status.is_ok().then_some(out)
}

struct Cipher {
    _algorithm: Owned<BCRYPT_ALG_HANDLE>,
    key: Owned<BCRYPT_KEY_HANDLE>,
}

fn cipher(key: &Key) -> Result<Cipher> {
    unsafe {
        let mut algorithm = BCRYPT_ALG_HANDLE::default();
        BCryptOpenAlgorithmProvider(&mut algorithm, BCRYPT_AES_ALGORITHM, None, Default::default()).ok()?;
        let algorithm = Owned::new(algorithm);
        let mode: Vec<u8> = BCRYPT_CHAIN_MODE_GCM.as_wide().iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect();
        BCryptSetProperty((*algorithm).into(), BCRYPT_CHAINING_MODE, &mode, 0).ok()?;
        let mut made = BCRYPT_KEY_HANDLE::default();
        BCryptGenerateSymmetricKey(*algorithm, &mut made, None, key, 0).ok()?;
        Ok(Cipher { _algorithm: algorithm, key: Owned::new(made) })
    }
}

fn mode(nonce: &mut [u8], tag: &mut [u8]) -> BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
        pbNonce: nonce.as_mut_ptr(),
        cbNonce: nonce.len() as u32,
        pbTag: tag.as_mut_ptr(),
        cbTag: tag.len() as u32,
        ..Default::default()
    }
}

/// The nonce, the proof that nobody has touched it, and then what was closed.
pub fn close(key: &Key, data: &[u8]) -> Option<Vec<u8>> {
    let cipher = cipher(key).ok()?;
    let (mut nonce, mut tag) = (random::<NONCE>(), [0u8; TAG]);
    let mut out = vec![0u8; data.len()];
    let info = mode(&mut nonce, &mut tag);
    let mut written = 0;
    let status = unsafe { BCryptEncrypt(*cipher.key, Some(data), Some((&raw const info).cast()), None, Some(&mut out), &mut written, Default::default()) };
    status.is_ok().then(|| [&nonce[..], &tag[..], &out[..]].concat())
}

/// `None` with another key, or if someone has changed it.
pub fn open(key: &Key, closed: &[u8]) -> Option<Vec<u8>> {
    let (head, data) = closed.split_at_checked(NONCE + TAG)?;
    let cipher = cipher(key).ok()?;
    let (mut nonce, mut tag) = (head[..NONCE].to_vec(), head[NONCE..].to_vec());
    let mut out = vec![0u8; data.len()];
    let info = mode(&mut nonce, &mut tag);
    let mut written = 0;
    let status = unsafe { BCryptDecrypt(*cipher.key, Some(data), Some((&raw const info).cast()), None, Some(&mut out), &mut written, Default::default()) };
    status.is_ok().then_some(out)
}

pub fn to_text(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_text(text: &str) -> Option<Vec<u8>> {
    let digits: Vec<u8> = text.bytes().map(|b| (b as char).to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
    digits.len().is_multiple_of(2).then(|| digits.chunks(2).map(|p| p[0] << 4 | p[1]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_password_opens_it() {
        let salt = random::<16>();
        let (good, bad) = (key("correct horse", &salt).unwrap(), key("correct house", &salt).unwrap());
        let closed = close(&good, "A secret: ñ".as_bytes()).unwrap();
        assert!(!closed.windows(6).any(|w| w == b"secret"));
        assert_eq!(open(&good, &closed).as_deref(), Some("A secret: ñ".as_bytes()));
        assert_eq!(open(&bad, &closed), None);
        // Nor with a single bit changed.
        let mut touched = closed.clone();
        *touched.last_mut().unwrap() ^= 1;
        assert_eq!(open(&good, &touched), None);
        assert_eq!(open(&good, &[1, 2, 3]), None);
        assert_ne!(close(&good, b"x"), close(&good, b"x"));
        assert_eq!(from_text(&to_text(&closed)), Some(closed));
        assert_eq!(from_text("zz"), None);
    }
}
