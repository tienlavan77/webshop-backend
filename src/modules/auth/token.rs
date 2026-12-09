use std::time::{SystemTime, UNIX_EPOCH};

use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde::{Deserialize, Serialize};

use crate::config::AuthSettings;
use crate::shared::error::AppError;

/// JWT claims chứa thông tin xác thực người dùng.
/// JWT claims containing user authentication information.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessTokenClaims {
    /// ID của người dùng.
    /// User identifier.
    pub sub: String,

    /// ID duy nhất của token.
    /// Unique token identifier.
    pub jti: String,

    /// Đơn vị phát hành token.
    /// Token issuer.
    pub iss: String,

    /// Đối tượng sử dụng token.
    /// Token audience.
    pub aud: String,

    /// Thời điểm phát hành token (Unix timestamp).
    /// Token issued-at time (Unix timestamp).
    pub iat: u64,

    /// Thời điểm token hết hạn (Unix timestamp).
    /// Token expiration time (Unix timestamp).
    pub exp: u64,
}

/// Kết quả chứa access token sau khi tạo.
/// Result containing the generated access token.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessToken {
    pub access_token: String,
    pub token_type: String,
    pub expires_in: u64,
}

/// Tạo JWT Access Token bằng thuật toán HS256.
/// Generate a JWT Access Token using the HS256 algorithm.
pub fn generate_access_token(
    user_id: u64,
    settings: &AuthSettings,
) -> Result<AccessToken, AppError> {
    // Lấy thời gian hiện tại theo Unix timestamp.
    // Get the current Unix timestamp.
    let issued_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AppError::InternalServerError("System clock is before Unix epoch".into()))?
        .as_secs();

    // Tính thời điểm token hết hạn.
    // Calculate the token expiration timestamp.
    let expires_at = issued_at
        .checked_add(settings.access_token_ttl_secs)
        .ok_or_else(|| {
            AppError::InternalServerError("Access token expiration timestamp overflow".into())
        })?;

    // Tạo JWT claims.
    // Build JWT claims.
    let claims = AccessTokenClaims {
        sub: user_id.to_string(),
        jti: uuid::Uuid::new_v4().to_string(),
        iss: settings.jwt_issuer.clone(),
        aud: settings.jwt_audience.clone(),
        iat: issued_at,
        exp: expires_at,
    };

    // Sử dụng HS256 để ký JWT bằng secret cấu hình.
    // Sign the JWT using HS256 and the configured secret.
    let header = Header::new(Algorithm::HS256);

    let encoding_key = EncodingKey::from_secret(settings.jwt_secret.as_bytes());

    let token = encode(&header, &claims, &encoding_key)
        .map_err(|_| AppError::InternalServerError("Failed to generate access token".into()))?;

    // Trả về token cùng loại và thời hạn sử dụng.
    // Return the token with its type and lifetime.
    Ok(AccessToken {
        access_token: token,
        token_type: "Bearer".to_string(),
        expires_in: settings.access_token_ttl_secs,
    })
}
/// Xác minh JWT Access Token và trả về claims hợp lệ.
/// Verify a JWT Access Token and return its validated claims.
pub fn verify_access_token(
    token: &str,
    settings: &AuthSettings,
) -> Result<AccessTokenClaims, AppError> {
    if token.trim().is_empty() {
        return Err(AppError::Unauthorized);
    }

    let decoding_key = DecodingKey::from_secret(settings.jwt_secret.as_bytes());

    // Chỉ chấp nhận thuật toán HS256.
    // Accept only the HS256 signing algorithm.
    let mut validation = Validation::new(Algorithm::HS256);
    validation.algorithms = vec![Algorithm::HS256];

    // Kiểm tra issuer và audience phải khớp cấu hình.
    // Require issuer and audience to match the application configuration.
    validation.set_issuer(&[settings.jwt_issuer.as_str()]);
    validation.set_audience(&[settings.jwt_audience.as_str()]);

    // Không chấp nhận token đã hết hạn, kể cả trong khoảng leeway mặc định.
    // Reject expired tokens without the default expiration leeway.
    validation.validate_exp = true;
    validation.leeway = 0;

    let token_data = decode::<AccessTokenClaims>(token, &decoding_key, &validation)
        .map_err(|_| AppError::Unauthorized)?;

    let claims = token_data.claims;

    // Subject phải là user ID hợp lệ và lớn hơn 0.
    // Require the subject to be a valid user ID greater than zero.
    let user_id = claims
        .sub
        .parse::<u64>()
        .map_err(|_| AppError::Unauthorized)?;

    if user_id == 0 {
        return Err(AppError::Unauthorized);
    }

    // JTI phải có định dạng UUID hợp lệ.
    // Require JTI to contain a valid UUID.
    uuid::Uuid::parse_str(&claims.jti).map_err(|_| AppError::Unauthorized)?;

    // Thời điểm phát hành không được nằm trong tương lai.
    // The issued-at timestamp must not be in the future.
    let current_time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AppError::InternalServerError("System clock is before Unix epoch".into()))?
        .as_secs();

    if claims.iat > current_time {
        return Err(AppError::Unauthorized);
    }

    // Thời điểm hết hạn phải sau thời điểm phát hành.
    // The expiration timestamp must be later than the issued-at timestamp.
    if claims.exp <= claims.iat {
        return Err(AppError::Unauthorized);
    }

    Ok(claims)
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};

    use crate::config::AuthSettings;

    use super::{AccessTokenClaims, generate_access_token, verify_access_token};

    /// Tạo cấu hình JWT dành riêng cho unit test.
    /// Create JWT settings specifically for unit tests.
    fn test_auth_settings() -> AuthSettings {
        AuthSettings {
            jwt_secret: "test-secret-with-at-least-32-bytes".to_string(),
            jwt_issuer: "Webshop".to_string(),
            jwt_audience: "Webshop API".to_string(),
            access_token_ttl_secs: 900,
            refresh_token_ttl_secs: 604800,
        }
    }

    /// Tạo JWT tùy chỉnh để kiểm thử các trường hợp token không hợp lệ.
    /// Create a custom JWT for testing invalid token scenarios.
    fn create_test_token(claims: &AccessTokenClaims, settings: &AuthSettings) -> String {
        let header = Header::new(Algorithm::HS256);
        let encoding_key = EncodingKey::from_secret(settings.jwt_secret.as_bytes());

        encode(&header, claims, &encoding_key).expect("Test JWT generation should succeed")
    }

    /// Lấy Unix timestamp hiện tại cho unit test.
    /// Get the current Unix timestamp for unit tests.
    fn current_timestamp() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("System clock should be after Unix epoch")
            .as_secs()
    }

    /// Tạo claims hợp lệ dùng chung trong các unit test.
    /// Create valid claims shared across unit tests.
    fn test_claims() -> AccessTokenClaims {
        let now = current_timestamp();

        AccessTokenClaims {
            sub: "1".to_string(),
            jti: uuid::Uuid::new_v4().to_string(),
            iss: "Webshop".to_string(),
            aud: "Webshop API".to_string(),
            iat: now,
            exp: now + 900,
        }
    }

    #[test]
    /// Kiểm tra generate access token thành công.
    /// Verify successful access token generation.
    fn generate_access_token_success() {
        let settings = test_auth_settings();

        let result = generate_access_token(1, &settings);

        assert!(result.is_ok());

        let token = result.unwrap();

        assert!(!token.access_token.is_empty());
        assert_eq!(token.token_type, "Bearer");
        assert_eq!(token.expires_in, 900);
    }

    #[test]
    /// Kiểm tra verify access token hợp lệ thành công.
    /// Verify successful validation of a valid access token.
    fn verify_access_token_success() {
        let settings = test_auth_settings();

        let token = generate_access_token(1, &settings).unwrap();

        let claims = verify_access_token(&token.access_token, &settings).unwrap();

        assert_eq!(claims.sub, "1");
        assert_eq!(claims.iss, settings.jwt_issuer);
        assert_eq!(claims.aud, settings.jwt_audience);
        assert!(!claims.jti.is_empty());
        assert!(claims.exp > claims.iat);
    }

    #[test]
    /// Kiểm tra token có đầy đủ các claims cần thiết.
    /// Verify that the token contains all required claims.
    fn generated_access_token_contains_valid_claims() {
        let settings = test_auth_settings();

        let token = generate_access_token(123, &settings).unwrap();

        let claims = verify_access_token(&token.access_token, &settings).unwrap();

        assert_eq!(claims.sub, "123");
        assert!(uuid::Uuid::parse_str(&claims.jti).is_ok());
        assert_eq!(claims.iss, "Webshop");
        assert_eq!(claims.aud, "Webshop API");
        assert!(claims.iat > 0);
        assert!(claims.exp > claims.iat);
        assert_eq!(claims.exp - claims.iat, 900);
    }

    #[test]
    /// Kiểm tra từ chối token đã hết hạn.
    /// Verify that expired tokens are rejected.
    fn verify_expired_access_token_fails() {
        let settings = test_auth_settings();
        let now = current_timestamp();

        let claims = AccessTokenClaims {
            sub: "1".to_string(),
            jti: uuid::Uuid::new_v4().to_string(),
            iss: settings.jwt_issuer.clone(),
            aud: settings.jwt_audience.clone(),
            iat: now - 200,
            exp: now - 100,
        };

        let token = create_test_token(&claims, &settings);

        assert!(verify_access_token(&token, &settings).is_err());
    }

    #[test]
    /// Kiểm tra từ chối token được ký bằng secret khác.
    /// Verify that tokens signed with a different secret are rejected.
    fn verify_access_token_with_wrong_secret_fails() {
        let settings = test_auth_settings();

        let token = generate_access_token(1, &settings).unwrap();

        let wrong_settings = AuthSettings {
            jwt_secret: "another-secret-with-at-least-32-bytes".to_string(),
            ..settings
        };

        assert!(verify_access_token(&token.access_token, &wrong_settings).is_err());
    }

    #[test]
    /// Kiểm tra từ chối token có issuer không đúng.
    /// Verify that tokens with an incorrect issuer are rejected.
    fn verify_access_token_with_wrong_issuer_fails() {
        let settings = test_auth_settings();

        let mut claims = test_claims();
        claims.iss = "WrongIssuer".to_string();

        let token = create_test_token(&claims, &settings);

        assert!(verify_access_token(&token, &settings).is_err());
    }

    #[test]
    /// Kiểm tra từ chối token có audience không đúng.
    /// Verify that tokens with an incorrect audience are rejected.
    fn verify_access_token_with_wrong_audience_fails() {
        let settings = test_auth_settings();

        let mut claims = test_claims();
        claims.aud = "WrongAudience".to_string();

        let token = create_test_token(&claims, &settings);

        assert!(verify_access_token(&token, &settings).is_err());
    }

    #[test]
    /// Kiểm tra từ chối token rỗng.
    /// Verify that empty tokens are rejected.
    fn verify_empty_access_token_fails() {
        let settings = test_auth_settings();

        assert!(verify_access_token("", &settings).is_err());
        assert!(verify_access_token("   ", &settings).is_err());
    }

    #[test]
    /// Kiểm tra từ chối token đã bị chỉnh sửa chữ ký.
    /// Verify that tokens with modified signatures are rejected.
    fn verify_tampered_access_token_fails() {
        let settings = test_auth_settings();

        let token = generate_access_token(1, &settings).unwrap();

        let mut parts: Vec<&str> = token.access_token.split('.').collect();

        assert_eq!(parts.len(), 3);

        let mut tampered_signature = parts[2].to_string();

        let first_char = tampered_signature.remove(0);
        let replacement = if first_char == 'A' { 'B' } else { 'A' };

        tampered_signature.insert(0, replacement);

        parts[2] = &tampered_signature;

        let tampered_token = parts.join(".");

        assert!(verify_access_token(&tampered_token, &settings).is_err());
    }
}
