//! Customer persistence models.
//! Model dữ liệu customer dùng cho persistence.

use serde::{Deserialize, Serialize};

/// Customer profile associated with an optional Webshop user.
/// Hồ sơ customer có thể liên kết với tài khoản Webshop.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Customer {
    pub id: u64,
    pub user_id: Option<u64>,
    pub customer_code: String,
    pub full_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub status: String,
}

/// Input required to create a customer profile.
/// Dữ liệu cần để tạo hồ sơ customer.
#[derive(Debug, Clone)]
pub struct NewCustomer {
    pub user_id: Option<u64>,
    pub customer_code: String,
    pub full_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub status: String,
}

/// Customer address stored independently from mutable customer profile data.
/// Địa chỉ customer được lưu riêng khỏi hồ sơ có thể thay đổi.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct CustomerAddress {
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

/// Input required to create a customer address.
/// Dữ liệu cần để tạo địa chỉ customer.
#[derive(Debug, Clone)]
pub struct NewCustomerAddress {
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
