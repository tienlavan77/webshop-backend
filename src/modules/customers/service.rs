//! Customer business service and validation.
//! Service nghiệp vụ và validation customer.

use super::{
    model::{Customer, CustomerAddress, NewCustomer, NewCustomerAddress},
    repository::CustomerRepository,
};
use crate::shared::error::AppError;
use sqlx::MySqlPool;

/// Customer service coordinating validation and persistence.
/// Service customer điều phối validation và persistence.
#[derive(Clone)]
pub struct CustomerService {
    pool: MySqlPool,
}

impl CustomerService {
    /// Create a customer service from the shared pool.
    /// Tạo service customer từ pool dùng chung.
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }

    /// Validate and create a customer profile.
    /// Kiểm tra và tạo hồ sơ customer.
    pub async fn create(&self, customer: NewCustomer) -> Result<Customer, AppError> {
        if customer.customer_code.trim().is_empty() || customer.full_name.trim().is_empty() {
            return Err(AppError::BadRequest(
                "Customer code and full name are required".into(),
            ));
        }
        if customer.customer_code.len() > 64 || customer.full_name.len() > 255 {
            return Err(AppError::BadRequest(
                "Customer field exceeds allowed length".into(),
            ));
        }
        CustomerRepository::create(&self.pool, &customer)
            .await
            .map_err(Self::map_error)
    }

    /// Find a customer by ID or return a public not-found error.
    /// Tìm customer theo ID hoặc trả lỗi không tìm thấy.
    pub async fn find_by_id(&self, id: u64) -> Result<Customer, AppError> {
        CustomerRepository::find_by_id(&self.pool, id)
            .await
            .map_err(Self::map_error)?
            .ok_or(AppError::NotFound)
    }

    /// List all customer profiles.
    /// Liệt kê toàn bộ hồ sơ customer.
    pub async fn find_all(&self) -> Result<Vec<Customer>, AppError> {
        CustomerRepository::find_all(&self.pool)
            .await
            .map_err(Self::map_error)
    }

    /// Validate and create a customer address atomically.
    /// Kiểm tra và tạo địa chỉ customer theo transaction nguyên tử.
    pub async fn create_address(
        &self,
        address: NewCustomerAddress,
    ) -> Result<CustomerAddress, AppError> {
        if address.recipient_name.trim().is_empty()
            || address.phone.trim().is_empty()
            || address.address_line.trim().is_empty()
            || address.province.trim().is_empty()
        {
            return Err(AppError::BadRequest(
                "Recipient, phone, address and province are required".into(),
            ));
        }
        if address.country_code.len() != 2 {
            return Err(AppError::BadRequest(
                "Country code must contain two letters".into(),
            ));
        }
        CustomerRepository::create_address(&self.pool, &address)
            .await
            .map_err(Self::map_error)
    }

    /// List addresses after confirming the customer exists.
    /// Liệt kê địa chỉ sau khi xác nhận customer tồn tại.
    pub async fn find_addresses(&self, customer_id: u64) -> Result<Vec<CustomerAddress>, AppError> {
        self.find_by_id(customer_id).await?;
        CustomerRepository::find_addresses(&self.pool, customer_id)
            .await
            .map_err(Self::map_error)
    }

    /// Convert database failures into safe API errors.
    /// Chuyển lỗi database thành lỗi API an toàn.
    fn map_error(error: sqlx::Error) -> AppError {
        match error {
            sqlx::Error::Database(e) if e.is_unique_violation() => {
                AppError::Conflict("Customer code or user already exists".into())
            }
            other => {
                tracing::error!(error=%other, "Customer database operation failed");
                AppError::InternalServerError("Database operation failed".into())
            }
        }
    }
}
