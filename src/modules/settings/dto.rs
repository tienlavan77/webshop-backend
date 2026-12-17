//! Strict settings request parsing rejects duplicate JSON keys before conversion to typed payloads.
use crate::shared::error::AppError;
use axum::{
    Json,
    extract::{FromRequest, Request},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{
    Deserialize,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;
use std::fmt;

/// One setting update preserves the existing data envelope.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub data: Value,
}

/// Atomic batch updates accept only the settings envelope.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub settings: serde_json::Map<String, Value>,
}

/// Validation failures identify each offending setting for administrative clients.
#[derive(Debug, serde::Serialize)]
pub struct Issue {
    pub key: String,
    pub code: &'static str,
    pub message: String,
}

/// Settings-specific errors retain normal application errors and structured validation details.
#[derive(Debug)]
pub enum SettingsError {
    App(AppError),
    Validation(Vec<Issue>),
}
impl From<AppError> for SettingsError {
    /// Preserve the existing application error contract.
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}
impl From<sqlx::Error> for SettingsError {
    /// Delegate database error sanitization to the common application error.
    fn from(error: sqlx::Error) -> Self {
        Self::App(error.into())
    }
}
impl IntoResponse for SettingsError {
    /// Return actionable validation fields without exposing database credentials.
    fn into_response(self) -> Response {
        match self {
            Self::App(error) => error.into_response(),
            Self::Validation(errors) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":{"code":"BAD_REQUEST","message":"Invalid settings","errors":errors}}))).into_response(),
        }
    }
}

/// Intermediate JSON tree prevents silent replacement of duplicate object members at any depth.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    /// Reject duplicate object members while decoding JSON recursively.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueVisitor)
    }
}
/// JSON visitor preserving exact JSON value types and rejecting duplicate keys.
struct UniqueVisitor;
impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Unique;
    /// Describe the strict input expected by the JSON parser.
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON without duplicate keys")
    }
    /// Decode an object without allowing one key to overwrite another.
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
        let mut result = serde_json::Map::new();
        while let Some((key, Unique(value))) = map.next_entry::<String, Unique>()? {
            if result.insert(key.clone(), value).is_some() {
                return Err(de::Error::custom(format!("Duplicate JSON key: {key}")));
            }
        }
        Ok(Unique(result.into()))
    }
    /// Decode arrays while validating nested objects.
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
        let mut result = Vec::new();
        while let Some(Unique(value)) = seq.next_element()? {
            result.push(value);
        }
        Ok(Unique(result.into()))
    }
    /// Preserve boolean JSON values.
    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Unique, E> {
        Ok(Unique(v.into()))
    }
    /// Preserve signed integer JSON values.
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Unique, E> {
        Ok(Unique(v.into()))
    }
    /// Preserve unsigned integer JSON values.
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Unique, E> {
        Ok(Unique(v.into()))
    }
    /// Preserve finite floating point JSON values for later type validation.
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Unique, E> {
        Ok(Unique(
            serde_json::Number::from_f64(v)
                .ok_or_else(|| E::custom("Invalid number"))?
                .into(),
        ))
    }
    /// Preserve string JSON values.
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Unique, E> {
        Ok(Unique(v.into()))
    }
    /// Preserve JSON null.
    fn visit_unit<E: de::Error>(self) -> Result<Unique, E> {
        Ok(Unique(Value::Null))
    }
}

/// Parse bounded settings JSON, rejecting duplicates and extra envelopes.
pub fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, AppError> {
    if bytes.len() > 32768 {
        return Err(AppError::BadRequest(
            "Settings payload exceeds 32 KiB".into(),
        ));
    }
    let Unique(value) = serde_json::from_slice(bytes)
        .map_err(|e| AppError::BadRequest(format!("Invalid settings JSON: {e}")))?;
    serde_json::from_value(value)
        .map_err(|_| AppError::BadRequest("Invalid settings payload shape".into()))
}

/// HTTP settings bodies use the same strict JSON rules as CLI files.
pub struct SettingsPayload<T>(pub T);
impl<S: Send + Sync, T: serde::de::DeserializeOwned> FromRequest<S> for SettingsPayload<T> {
    type Rejection = AppError;
    /// Bound body size before buffering and require a JSON content type.
    async fn from_request(request: Request, _state: &S) -> Result<Self, AppError> {
        let content = request
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !content
            .split(';')
            .next()
            .is_some_and(|s| s.trim() == "application/json" || s.trim().ends_with("+json"))
        {
            return Err(AppError::BadRequest("Expected application/json".into()));
        }
        let bytes = axum::body::to_bytes(request.into_body(), 32768)
            .await
            .map_err(|_| {
                AppError::BadRequest("Settings body exceeds 32 KiB or could not be read".into())
            })?;
        Ok(Self(parse(&bytes)?))
    }
}
