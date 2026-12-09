//! HTTP handlers for customer administration.
//! Handler HTTP cho quản trị customer.

use super::{
    dto::{
        CreateCustomerAddressRequest, CreateCustomerRequest, CustomerAddressResponse,
        CustomerResponse,
    },
    model::{NewCustomer, NewCustomerAddress},
};
use crate::{app_state::AppState, shared::error::AppError};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::Json,
};

/// Create a customer profile through the authenticated admin API.
/// Tạo hồ sơ customer qua API admin đã xác thực.
pub async fn create(
    State(state): State<AppState>,
    Json(request): Json<CreateCustomerRequest>,
) -> Result<(StatusCode, Json<CustomerResponse>), AppError> {
    let customer = state
        .customers
        .create(NewCustomer {
            user_id: request.user_id,
            customer_code: request.customer_code,
            full_name: request.full_name,
            email: request.email,
            phone: request.phone,
            status: request.status.unwrap_or_else(|| "active".into()),
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(CustomerResponse {
            id: customer.id,
            user_id: customer.user_id,
            customer_code: customer.customer_code,
            full_name: customer.full_name,
            email: customer.email,
            phone: customer.phone,
            status: customer.status,
        }),
    ))
}

/// Return all customer profiles.
/// Trả về toàn bộ hồ sơ customer.
pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<CustomerResponse>>, AppError> {
    let customers = state.customers.find_all().await?;
    Ok(Json(
        customers
            .into_iter()
            .map(|c| CustomerResponse {
                id: c.id,
                user_id: c.user_id,
                customer_code: c.customer_code,
                full_name: c.full_name,
                email: c.email,
                phone: c.phone,
                status: c.status,
            })
            .collect(),
    ))
}

/// Return one customer profile by ID.
/// Trả về một hồ sơ customer theo ID.
pub async fn get_by_id(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<CustomerResponse>, AppError> {
    let c = state.customers.find_by_id(id).await?;
    Ok(Json(CustomerResponse {
        id: c.id,
        user_id: c.user_id,
        customer_code: c.customer_code,
        full_name: c.full_name,
        email: c.email,
        phone: c.phone,
        status: c.status,
    }))
}

/// Create an address for a customer profile.
/// Tạo địa chỉ cho hồ sơ customer.
pub async fn create_address(
    State(state): State<AppState>,
    Path(customer_id): Path<u64>,
    Json(request): Json<CreateCustomerAddressRequest>,
) -> Result<(StatusCode, Json<CustomerAddressResponse>), AppError> {
    let a = state
        .customers
        .create_address(NewCustomerAddress {
            customer_id,
            recipient_name: request.recipient_name,
            phone: request.phone,
            address_line: request.address_line,
            ward: request.ward,
            district: request.district,
            province: request.province,
            country_code: request.country_code.unwrap_or_else(|| "VN".into()),
            postal_code: request.postal_code,
            is_default: request.is_default.unwrap_or(false),
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(CustomerAddressResponse {
            id: a.id,
            customer_id: a.customer_id,
            recipient_name: a.recipient_name,
            phone: a.phone,
            address_line: a.address_line,
            ward: a.ward,
            district: a.district,
            province: a.province,
            country_code: a.country_code,
            postal_code: a.postal_code,
            is_default: a.is_default,
        }),
    ))
}

/// List all addresses for a customer profile.
/// Liệt kê toàn bộ địa chỉ của customer.
pub async fn list_addresses(
    State(state): State<AppState>,
    Path(customer_id): Path<u64>,
) -> Result<Json<Vec<CustomerAddressResponse>>, AppError> {
    let addresses = state.customers.find_addresses(customer_id).await?;
    Ok(Json(
        addresses
            .into_iter()
            .map(|a| CustomerAddressResponse {
                id: a.id,
                customer_id: a.customer_id,
                recipient_name: a.recipient_name,
                phone: a.phone,
                address_line: a.address_line,
                ward: a.ward,
                district: a.district,
                province: a.province,
                country_code: a.country_code,
                postal_code: a.postal_code,
                is_default: a.is_default,
            })
            .collect(),
    ))
}
