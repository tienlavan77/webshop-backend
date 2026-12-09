//! Password verification for Argon2id and bounded WordPress legacy formats.
//! Xác minh Argon2id/PHPass/bcrypt WordPress với giới hạn tài nguyên; không ghi log credential.

use std::convert::TryFrom;

use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};

/// Hash mật khẩu bằng thuật toán Argon2id.
/// Hash a password using the Argon2id algorithm.
pub fn hash_password(password: &str) -> Result<String, String> {
    if password.is_empty() {
        return Err("Password cannot be empty".to_string());
    }

    // Tạo salt ngẫu nhiên bằng bộ sinh số an toàn của hệ điều hành.
    // Generate a random salt using the operating system's secure RNG.
    let salt = SaltString::generate(&mut OsRng);

    // Khởi tạo Argon2 với cấu hình mặc định của thư viện.
    // Initialize Argon2 using the library's default configuration.
    let argon2 = Argon2::default();

    // Hash mật khẩu và trả về chuỗi PHC chứa thuật toán, salt và hash.
    // Hash the password and return a PHC string containing algorithm, salt and hash.
    let password_hash = argon2
        .hash_password(password.as_bytes(), &salt)
        .map_err(|error| error.to_string())?;

    Ok(password_hash.to_string())
}

/// Xác minh mật khẩu với password hash đã lưu.
/// Verify a password against its stored password hash.
pub fn verify_password(password: &str, stored_hash: &str) -> Result<bool, String> {
    if password.is_empty() || stored_hash.is_empty() {
        return Ok(false);
    }
    validate_import_hash(stored_hash)?;
    if stored_hash.starts_with("$P$") || stored_hash.starts_with("$H$") {
        let normalized = format!("$P${}", &stored_hash[3..]);
        let legacy =
            phpass::PhPass::try_from(normalized.as_str()).map_err(|_| "invalid PHPass hash")?;
        return Ok(legacy.verify(password).is_ok());
    }
    if let Some(bcrypt_hash) = stored_hash.strip_prefix("$wp") {
        use base64::Engine;
        use hmac::{Hmac, Mac};
        use sha2::Sha384;
        let mut mac = Hmac::<Sha384>::new_from_slice(b"wp-sha384")
            .map_err(|_| "HMAC initialization failed")?;
        mac.update(
            password
                .trim_matches([' ', '\t', '\n', '\r', '\0', '\u{000b}'])
                .as_bytes(),
        );
        let encoded = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
        return bcrypt::verify(encoded, bcrypt_hash)
            .map_err(|_| "invalid WordPress bcrypt hash".into());
    }
    if stored_hash.starts_with("$2") {
        return bcrypt::verify(password, stored_hash).map_err(|_| "invalid bcrypt hash".into());
    }
    let parsed = PasswordHash::new(stored_hash).map_err(|_| "invalid Argon2 hash")?;
    match Argon2::default().verify_password(password.as_bytes(), &parsed) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::Password) => Ok(false),
        Err(_) => Err("password verification failed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{hash_password, verify_password};

    /// Kiểm tra hash mật khẩu hợp lệ.
    /// Test hashing a valid password.
    #[test]
    fn hash_password_returns_valid_hash() {
        let password = "Webshop@2026";

        let result = hash_password(password);

        assert!(result.is_ok());

        let hash = result.unwrap();

        assert!(hash.starts_with("$argon2id$"));
    }

    /// Kiểm tra cùng mật khẩu tạo ra hai hash khác nhau.
    /// Test that hashing the same password produces different hashes.
    #[test]
    fn hash_password_generates_different_salts() {
        let password = "Webshop@2026";

        let first_hash = hash_password(password).unwrap();
        let second_hash = hash_password(password).unwrap();

        assert_ne!(first_hash, second_hash);
    }

    /// Kiểm tra xác minh mật khẩu chính xác.
    /// Test verifying the correct password.
    #[test]
    fn verify_password_returns_true_for_correct_password() {
        let password = "Webshop@2026";
        let hash = hash_password(password).unwrap();

        let result = verify_password(password, &hash);

        assert_eq!(result.unwrap(), true);
    }

    /// Kiểm tra xác minh mật khẩu không chính xác.
    /// Test verifying an incorrect password.
    #[test]
    fn verify_password_returns_false_for_incorrect_password() {
        let hash = hash_password("Webshop@2026").unwrap();

        let result = verify_password("WrongPassword@2026", &hash);

        assert_eq!(result.unwrap(), false);
    }

    /// Kiểm tra không cho phép hash mật khẩu rỗng.
    /// Test that empty passwords cannot be hashed.
    #[test]
    fn hash_password_rejects_empty_password() {
        let result = hash_password("");

        assert!(result.is_err());
    }

    /// Kiểm tra xử lý password hash không hợp lệ.
    /// Test handling an invalid password hash.
    #[test]
    fn verify_password_rejects_invalid_hash() {
        let result = verify_password("Webshop@2026", "this-is-not-a-valid-argon2-hash");

        assert!(result.is_err());
    }

    /// Kiểm tra mật khẩu rỗng khi xác minh.
    /// Test verifying an empty password.
    #[test]
    fn verify_password_rejects_empty_password() {
        let hash = hash_password("Webshop@2026").unwrap();

        let result = verify_password("", &hash);

        assert_eq!(result.unwrap(), false);
    }

    /// Verify that a WordPress PHPass hash can authenticate before rehashing.
    #[test]
    fn verify_password_supports_wordpress_phpass() {
        let result = verify_password("development", "$P$BgUdq1RzEBYd9Tm/uZC7mz/l5F.x4N1");

        assert_eq!(result.unwrap(), true);
    }
}

/// Kiểm tra password hash thực tế trong database.
/// Verify a real password hash retrieved from the database.
pub fn verify_stored_password(password: &str, stored_hash: &str) -> Result<bool, String> {
    verify_password(password, stored_hash)
}

/// Validate an imported password hash without logging or exposing its value.
/// Kiểm tra hash mật khẩu nhập vào mà không ghi log hoặc làm lộ giá trị hash.
pub fn validate_import_hash(stored_hash: &str) -> Result<(), String> {
    const ALPHABET: &[u8] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    if stored_hash.starts_with("$P$") || stored_hash.starts_with("$H$") {
        if !stored_hash.is_ascii()
            || stored_hash.len() != 34
            || !stored_hash.as_bytes()[3..]
                .iter()
                .all(|b| ALPHABET.contains(b))
        {
            return Err("malformed PHPass hash".into());
        }
        let cost = ALPHABET
            .iter()
            .position(|b| *b == stored_hash.as_bytes()[3])
            .ok_or("invalid PHPass cost")?;
        if !(7..=20).contains(&cost) {
            return Err(
                "PHPass work factor outside supported range 7..20; review explicitly".into(),
            );
        }
        let normalized = format!("$P${}", &stored_hash[3..]);
        phpass::PhPass::try_from(normalized.as_str()).map_err(|_| "invalid PHPass hash")?;
        return Ok(());
    }
    let bcrypt_hash = stored_hash.strip_prefix("$wp").unwrap_or(stored_hash);
    if bcrypt_hash.starts_with("$2") {
        let bytes = bcrypt_hash.as_bytes();
        if !bcrypt_hash.is_ascii()
            || bytes.len() != 60
            || !["$2a$", "$2b$", "$2y$"]
                .iter()
                .any(|prefix| bcrypt_hash.starts_with(prefix))
            || bytes[6] != b'$'
            || !bytes[7..].iter().all(|b| ALPHABET.contains(b))
        {
            return Err("malformed bcrypt hash".into());
        }
        let cost: u32 = bcrypt_hash[4..6]
            .parse()
            .map_err(|_| "invalid bcrypt cost")?;
        if !(4..=16).contains(&cost) {
            return Err(
                "bcrypt work factor outside supported range 4..16; review explicitly".into(),
            );
        }
        return Ok(());
    }
    if stored_hash.starts_with("$argon2id$") {
        let parsed = PasswordHash::new(stored_hash).map_err(|_| "invalid Argon2 hash")?;
        if parsed.version != Some(19) || parsed.salt.is_none() || parsed.hash.is_none() {
            return Err("incomplete Argon2id hash".into());
        }
        let m = parsed
            .params
            .get_decimal("m")
            .ok_or("Argon2 memory missing")?;
        let t = parsed
            .params
            .get_decimal("t")
            .ok_or("Argon2 iterations missing")?;
        let p = parsed
            .params
            .get_decimal("p")
            .ok_or("Argon2 parallelism missing")?;
        if m == 0 || m > 262144 || t == 0 || t > 10 || p == 0 || p > 16 {
            return Err("Argon2 work factor outside supported bounds".into());
        }
        return Ok(());
    }
    Err("unsupported legacy password format; review/reset policy is required (plaintext/MD5 are not accepted)".into())
}

#[cfg(test)]
mod legacy_tests {
    use super::*;

    /// Validate compatibility with bcrypt, WordPress 6.8 prehashing and PHPass prefixes.
    /// Kiểm tra bcrypt, prehash WordPress 6.8 và định dạng PHPass.
    #[test]
    fn supports_legacy_hashes_and_denies_wrong_passwords() {
        let raw = bcrypt::hash("fixture-password", 4).unwrap();
        assert!(verify_password("fixture-password", &raw).unwrap());
        assert!(!verify_password("wrong", &raw).unwrap());
        assert!(verify_password("development", "$H$BgUdq1RzEBYd9Tm/uZC7mz/l5F.x4N1").unwrap());
        use base64::Engine;
        use hmac::{Hmac, Mac};
        let mut mac = Hmac::<sha2::Sha384>::new_from_slice(b"wp-sha384").unwrap();
        mac.update(b"fixture-password");
        let prehash = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
        let hash = format!("$wp{}", bcrypt::hash(prehash, 4).unwrap());
        assert!(verify_password("fixture-password", &hash).unwrap());
        assert!(verify_password(" fixture-password ", &hash).unwrap());
        assert!(!verify_password("wrong", &hash).unwrap());
    }

    /// Reject malformed Unicode, plaintext/MD5 and excessive imported work factors without panic.
    /// Từ chối Unicode hỏng định dạng, plaintext/MD5 và cost quá cao trước khi tính hash.
    #[test]
    fn import_hash_validation_is_bounded() {
        for hash in [
            "plaintext",
            "d41d8cd98f00b204e9800998ecf8427e",
            "$P$ééééééééééééééééééé",
            "$P$zgUdq1RzEBYd9Tm/uZC7mz/l5F.x4N1",
            "$2y$31$.....................................................",
        ] {
            assert!(validate_import_hash(hash).is_err());
        }
    }
}
