use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use pbkdf2::pbkdf2_hmac;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

const PBKDF2_ITERATIONS: u32 = 100_000;
const SALT_LENGTH: usize = 16;
const IV_LENGTH: usize = 12;
const TAG_LENGTH: usize = 16;
const FORMAT_HEADER: [u8; 4] = [0x46, 0x46, 0x45, 0x01];

#[derive(Debug, thiserror::Error, Serialize, Deserialize)]
pub enum CryptoError {
    #[error("invalid base64")]
    InvalidBase64,
    #[error("payload too short")]
    TooShort,
    #[error("unsupported format header")]
    UnsupportedFormat,
    #[error("decryption failed: wrong password or corrupted payload")]
    DecryptFailed,
    #[error("random source unavailable")]
    RandomUnavailable,
    #[error("encryption failed")]
    EncryptFailed,
}

fn derive_key(password: &str, salt: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, PBKDF2_ITERATIONS, &mut key);
    key
}

fn encrypt_with(password: &str, plaintext: &[u8], salt: [u8; SALT_LENGTH], iv: [u8; IV_LENGTH]) -> Result<String, CryptoError> {
    let key = derive_key(password, &salt);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| CryptoError::EncryptFailed)?;
    let nonce = Nonce::from_slice(&iv);
    let mut out = Vec::with_capacity(4 + SALT_LENGTH + IV_LENGTH + TAG_LENGTH + plaintext.len());
    out.extend_from_slice(&FORMAT_HEADER);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&iv);
    // aes-gcm 的 encrypt 输出 ciphertext || tag；旧格式是 tag || ciphertext，需重排。
    let sealed = cipher
        .encrypt(nonce, Payload { msg: plaintext, aad: &[] })
        .map_err(|_| CryptoError::EncryptFailed)?;
    if sealed.len() < TAG_LENGTH {
        return Err(CryptoError::EncryptFailed);
    }
    let (ciphertext, tag) = sealed.split_at(sealed.len() - TAG_LENGTH);
    out.extend_from_slice(tag);
    out.extend_from_slice(ciphertext);
    Ok(BASE64.encode(out))
}

/// 与 `user/src/utils/crypto-utils.ts` 完全兼容的 AES-256-GCM + PBKDF2-SHA256 加密。
pub fn encrypt_content(plaintext: &str, password: &str) -> Result<String, CryptoError> {
    let mut salt = [0u8; SALT_LENGTH];
    let mut iv = [0u8; IV_LENGTH];
    getrandom::getrandom(&mut salt).map_err(|_| CryptoError::RandomUnavailable)?;
    getrandom::getrandom(&mut iv).map_err(|_| CryptoError::RandomUnavailable)?;
    encrypt_with(password, plaintext.as_bytes(), salt, iv)
}

/// 测试与构建缓存用：给定 salt/iv 得到确定性密文。
pub fn encrypt_deterministic(plaintext: &str, password: &str, salt: [u8; SALT_LENGTH], iv: [u8; IV_LENGTH]) -> Result<String, CryptoError> {
    encrypt_with(password, plaintext.as_bytes(), salt, iv)
}

pub fn decrypt_content(payload: &str, password: &str) -> Result<String, CryptoError> {
    let raw = BASE64.decode(payload.trim()).map_err(|_| CryptoError::InvalidBase64)?;
    if raw.len() < 4 + SALT_LENGTH + IV_LENGTH + TAG_LENGTH {
        return Err(CryptoError::TooShort);
    }
    if raw[..4] != FORMAT_HEADER {
        return Err(CryptoError::UnsupportedFormat);
    }
    let salt = &raw[4..4 + SALT_LENGTH];
    let iv = &raw[4 + SALT_LENGTH..4 + SALT_LENGTH + IV_LENGTH];
    let tag = &raw[4 + SALT_LENGTH + IV_LENGTH..4 + SALT_LENGTH + IV_LENGTH + TAG_LENGTH];
    let ciphertext = &raw[4 + SALT_LENGTH + IV_LENGTH + TAG_LENGTH..];
    let key = derive_key(password, salt);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| CryptoError::DecryptFailed)?;
    let nonce = Nonce::from_slice(iv);
    let mut sealed = Vec::with_capacity(ciphertext.len() + TAG_LENGTH);
    sealed.extend_from_slice(ciphertext);
    sealed.extend_from_slice(tag);
    let plaintext = cipher
        .decrypt(nonce, Payload { msg: &sealed, aad: &[] })
        .map_err(|_| CryptoError::DecryptFailed)?;
    String::from_utf8(plaintext).map_err(|_| CryptoError::DecryptFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let cipher = encrypt_content("你好，冬天。", "snow").unwrap();
        assert_eq!(decrypt_content(&cipher, "snow").unwrap(), "你好，冬天。");
    }

    #[test]
    fn wrong_password_fails() {
        let cipher = encrypt_content("secret", "right").unwrap();
        assert!(matches!(decrypt_content(&cipher, "wrong"), Err(CryptoError::DecryptFailed)));
    }

    #[test]
    fn rejects_unknown_header() {
        let raw = BASE64.encode([0u8; 60]);
        assert!(matches!(decrypt_content(&raw, "x"), Err(CryptoError::UnsupportedFormat)));
    }

    #[test]
    fn deterministic_output_is_stable() {
        let a = encrypt_deterministic("hello", "p", [7u8; 16], [3u8; 12]).unwrap();
        let b = encrypt_deterministic("hello", "p", [7u8; 16], [3u8; 12]).unwrap();
        assert_eq!(a, b);
        assert_eq!(decrypt_content(&a, "p").unwrap(), "hello");
    }
}
