//! Validated settings with an explicit production file boundary.
//! Cấu hình đã kiểm tra với ranh giới file production tường minh.

use std::{env, fmt};

use crate::config::Environment;

/// Cấu hình kết nối cơ sở dữ liệu.
/// Database connection configuration.
#[derive(Debug, Clone)]
pub struct DatabaseSettings {
    pub url: String,
    pub max_connections: u32,
    pub acquire_timeout_secs: u64,
}

/// Cấu hình xác thực JWT.
/// JWT authentication configuration.
#[derive(Debug, Clone)]
pub struct AuthSettings {
    pub jwt_secret: String,
    pub jwt_issuer: String,
    pub jwt_audience: String,
    pub access_token_ttl_secs: u64,
    pub refresh_token_ttl_secs: u64,
}

/// Cấu hình tổng thể của ứng dụng.
/// Application-wide configuration.
#[derive(Debug, Clone)]
pub struct Settings {
    pub environment: Environment,
    pub host: String,
    pub port: u16,
    pub log_level: String,
    pub database: DatabaseSettings,
    pub auth: AuthSettings,
}

/// Lỗi phát sinh trong quá trình đọc hoặc kiểm tra cấu hình.
/// Errors raised while loading or validating configuration.
#[derive(Debug, Clone)]
pub struct SettingsError {
    pub message: String,
}

impl SettingsError {
    /// Tạo một lỗi cấu hình mới.
    /// Create a new configuration error.
    pub fn new(message: String) -> Self {
        Self { message }
    }
}

impl fmt::Display for SettingsError {
    /// Chuyển lỗi cấu hình thành chuỗi để hiển thị.
    /// Format the configuration error as a displayable string.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for SettingsError {}

impl Settings {
    /// Đọc cấu hình từ biến môi trường và file .env.
    /// Load configuration from environment variables and the .env file.
    pub fn from_env() -> Result<Self, SettingsError> {
        if let Some(path) = env::var_os("WEBSHOP_ENV_FILE") {
            if !std::path::Path::new(&path).is_absolute() {
                return Err(SettingsError::new(
                    "WEBSHOP_ENV_FILE must be absolute".into(),
                ));
            }
            let entries = dotenvy::from_path_iter(path)
                .map_err(|_| SettingsError::new("Cannot read explicit production config".into()))?;
            let mut values = std::collections::BTreeMap::new();
            for item in entries {
                let (key, value) = item
                    .map_err(|_| SettingsError::new("Invalid explicit production config".into()))?;
                if values.insert(key, value).is_some() {
                    return Err(SettingsError::new("Duplicate production config key".into()));
                }
            }
            return Self::from_values(&values);
        }
        // Prefer a .env in the current directory. Installed CLI commands may
        // run from another project directory, so fall back to the user's
        // Webshop config directory when required settings are absent.
        let _ = dotenvy::dotenv();
        if env::var_os("DATABASE_URL").is_none() || env::var_os("AUTH_JWT_SECRET").is_none() {
            if let Some(home) = env::var_os("HOME") {
                let config_file = std::path::PathBuf::from(home)
                    .join(".config")
                    .join("webshop")
                    .join(".env");
                let _ = dotenvy::from_path(config_file);
            }
        }

        let values = env::vars().collect();
        Self::from_values(&values)
    }

    /// Parse isolated config without mutating process environment.
    /// Đọc cấu hình độc lập, không thay đổi environment tiến trình.
    pub fn from_values(
        values: &std::collections::BTreeMap<String, String>,
    ) -> Result<Self, SettingsError> {
        let value = |key: &str| values.get(key).cloned().ok_or(());
        let environment_value = value("APP_ENV").unwrap_or_else(|_| "development".to_string());

        let environment = Environment::parse(&environment_value).map_err(SettingsError::new)?;

        let host = value("APP_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());

        let port = value("APP_PORT")
            .unwrap_or_else(|_| "3300".to_string())
            .parse::<u16>()
            .map_err(|_| SettingsError::new("APP_PORT must be a valid port number.".to_string()))?;

        let default_log_level = match environment {
            Environment::Development => "debug",
            Environment::Production => "info",
            Environment::Test => "warn",
        };

        let log_level = value("LOG_LEVEL").unwrap_or_else(|_| default_log_level.to_string());

        let database_url = value("DATABASE_URL")
            .map_err(|_| SettingsError::new("DATABASE_URL is required.".to_string()))?;

        let max_connections = value("DB_MAX_CONNECTIONS")
            .unwrap_or_else(|_| "10".to_string())
            .parse::<u32>()
            .map_err(|_| {
                SettingsError::new("DB_MAX_CONNECTIONS must be a positive integer.".to_string())
            })?;

        let acquire_timeout_secs = value("DB_ACQUIRE_TIMEOUT_SECS")
            .unwrap_or_else(|_| "5".to_string())
            .parse::<u64>()
            .map_err(|_| {
                SettingsError::new(
                    "DB_ACQUIRE_TIMEOUT_SECS must be a positive integer.".to_string(),
                )
            })?;

        // Load JWT configuration.
        // Đọc cấu hình xác thực JWT.
        let jwt_secret = value("AUTH_JWT_SECRET")
            .map_err(|_| SettingsError::new("AUTH_JWT_SECRET is required.".to_string()))?;

        let jwt_issuer = value("AUTH_JWT_ISSUER").unwrap_or_else(|_| "Webshop".to_string());

        let jwt_audience = value("AUTH_JWT_AUDIENCE").unwrap_or_else(|_| "Webshop API".to_string());

        let access_token_ttl_secs = value("AUTH_ACCESS_TOKEN_TTL_SECS")
            .unwrap_or_else(|_| "900".to_string())
            .parse::<u64>()
            .map_err(|_| {
                SettingsError::new(
                    "AUTH_ACCESS_TOKEN_TTL_SECS must be a positive integer.".to_string(),
                )
            })?;
        // Load Refresh Token lifetime.
        // Đọc thời hạn sử dụng của Refresh Token.
        let refresh_token_ttl_secs = value("AUTH_REFRESH_TOKEN_TTL_SECS")
            .unwrap_or_else(|_| "604800".to_string())
            .parse::<u64>()
            .map_err(|_| {
                SettingsError::new(
                    "AUTH_REFRESH_TOKEN_TTL_SECS must be a positive integer.".to_string(),
                )
            })?;

        let settings = Self {
            environment,
            host,
            port,
            log_level,
            database: DatabaseSettings {
                url: database_url,
                max_connections,
                acquire_timeout_secs,
            },
            auth: AuthSettings {
                jwt_secret,
                jwt_issuer,
                jwt_audience,
                access_token_ttl_secs,
                refresh_token_ttl_secs,
            },
        };

        settings.validate()?;

        Ok(settings)
    }

    /// Kiểm tra tính hợp lệ của toàn bộ cấu hình ứng dụng.
    /// Validate all application configuration settings.
    pub fn validate(&self) -> Result<(), SettingsError> {
        // Validate application host.
        // Kiểm tra địa chỉ host không được để trống.
        if self.host.trim().is_empty() {
            return Err(SettingsError::new(
                "APP_HOST must not be empty.".to_string(),
            ));
        }

        // Validate application port.
        // Kiểm tra port phải lớn hơn 0.
        if self.port == 0 {
            return Err(SettingsError::new(
                "APP_PORT must be greater than 0.".to_string(),
            ));
        }

        // Validate log level.
        // Chỉ chấp nhận các mức log được hỗ trợ.
        let valid_log_levels = ["trace", "debug", "info", "warn", "error", "off"];

        let normalized_log_level = self.log_level.trim().to_lowercase();

        if !valid_log_levels.contains(&normalized_log_level.as_str()) {
            return Err(SettingsError::new(
                "LOG_LEVEL must be one of: trace, debug, info, warn, error, off.".to_string(),
            ));
        }

        // Validate database URL.
        // Kiểm tra URL phải sử dụng MySQL/MariaDB protocol.
        if self.database.url.trim().is_empty() || !self.database.url.starts_with("mysql://") {
            return Err(SettingsError::new(
                "DATABASE_URL must be a valid mysql:// connection URL.".to_string(),
            ));
        }

        // Validate database connection pool size.
        // Số lượng kết nối tối đa phải lớn hơn 0.
        if self.database.max_connections == 0 {
            return Err(SettingsError::new(
                "DB_MAX_CONNECTIONS must be greater than 0.".to_string(),
            ));
        }

        // Validate database acquire timeout.
        // Thời gian chờ kết nối database phải lớn hơn 0.
        if self.database.acquire_timeout_secs == 0 {
            return Err(SettingsError::new(
                "DB_ACQUIRE_TIMEOUT_SECS must be greater than 0.".to_string(),
            ));
        }

        // Validate JWT secret.
        // Secret JWT phải có ít nhất 32 bytes.
        if self.auth.jwt_secret.trim().is_empty() || self.auth.jwt_secret.as_bytes().len() < 32 {
            return Err(SettingsError::new(
                "AUTH_JWT_SECRET must contain at least 32 bytes.".to_string(),
            ));
        }

        // Validate JWT issuer.
        // JWT issuer không được để trống.
        if self.auth.jwt_issuer.trim().is_empty() {
            return Err(SettingsError::new(
                "AUTH_JWT_ISSUER must not be empty.".to_string(),
            ));
        }

        // Validate JWT audience.
        // JWT audience không được để trống.
        if self.auth.jwt_audience.trim().is_empty() {
            return Err(SettingsError::new(
                "AUTH_JWT_AUDIENCE must not be empty.".to_string(),
            ));
        }

        // Validate access token lifetime.
        // Thời gian sống của access token phải lớn hơn 0.
        if self.auth.access_token_ttl_secs == 0 {
            return Err(SettingsError::new(
                "AUTH_ACCESS_TOKEN_TTL_SECS must be greater than 0.".to_string(),
            ));
        }

        Ok(())
    }
}
