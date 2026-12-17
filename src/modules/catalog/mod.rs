//! Product catalog module for products and catalog routes.
//! Module catalog sản phẩm và các route catalog.
pub mod dto;
pub mod handler;
pub mod model;
pub mod repository;
pub mod service;

#[cfg(test)]
mod tests;

mod api;
mod content_api;
use crate::app_state::AppState;
pub use api::decimal;
use axum::Router;
/// Mount schema-aligned catalog endpoints with separate public and administrative contracts.
pub fn routes(state: AppState) -> Router<AppState> {
    api::routes(state.clone()).merge(content_api::routes(state))
}
