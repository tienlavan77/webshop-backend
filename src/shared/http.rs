//! HTTP input extractors convert malformed API JSON into the shared AppError response contract.
use crate::shared::error::AppError;
use axum::{
    Json,
    extract::{FromRequest, Request},
};
use serde::de::DeserializeOwned;

/// Typed JSON body preserving DTO validation and denying unknown fields where the DTO requests it.
pub struct Payload<T>(pub T);
impl<S, T> FromRequest<S> for Payload<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    /// Decode a bounded Axum JSON body and return a safe uniform 400 for syntax/schema/content-type failures.
    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        Json::<T>::from_request(request, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(|_| {
                AppError::BadRequest(
                    "Invalid JSON request body; check required fields and value types".into(),
                )
            })
    }
    type Rejection = AppError;
}
