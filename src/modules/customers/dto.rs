//! Customer API request and response DTOs.
//! DTO request/response cho API customer.

use serde::{Deserialize, Serialize};

/// Request body for creating a customer profile.
/// Payload tạo hồ sơ customer.
#[derive(Debug, Deserialize)]
pub struct CreateCustomerRequest {
    pub user_id: Option<u64>,
    pub customer_code: String,
    pub full_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub status: Option<String>,
}

/// Public customer response returned by the API.
/// Dữ liệu customer công khai trả về từ API.
#[derive(Debug, Serialize)]
pub struct CustomerResponse {
    pub id: u64,
    pub user_id: Option<u64>,
    pub customer_code: String,
    pub full_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub status: String,
}

/// Request body for creating a customer address.
/// Payload tạo địa chỉ customer.
#[derive(Debug, Deserialize)]
pub struct CreateCustomerAddressRequest {
    pub recipient_name: String,
    pub phone: String,
    pub address_line: String,
    pub ward: Option<String>,
    pub district: Option<String>,
    pub province: String,
    pub country_code: Option<String>,
    pub postal_code: Option<String>,
    pub is_default: Option<bool>,
}

/// Public customer address response.
/// Dữ liệu địa chỉ customer trả về từ API.
#[derive(Debug, Serialize)]
pub struct CustomerAddressResponse {
    pub id: u64,
    pub customer_id: u64,
    pub recipient_name: String,
    pub phone: String,
    pub address_line: String,
    pub ward: Option<String>,
    pub district: Option<String>,
    pub province: String,
    pub country_code: String,
    pub postal_code: Option<String>,
    pub is_default: bool,
}
