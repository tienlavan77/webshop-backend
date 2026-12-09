//! SQLx repository for customer profiles and groups.
//! Repository SQLx cho hồ sơ và nhóm customer.

use super::model::{Customer, CustomerAddress, NewCustomer, NewCustomerAddress};
use sqlx::MySqlPool;

/// Customer repository operations.
/// Các thao tác repository customer.
pub struct CustomerRepository;

impl CustomerRepository {
    /// Insert a customer profile and return the persisted row.
    /// Thêm customer và trả về bản ghi đã lưu.
    pub async fn create(pool: &MySqlPool, customer: &NewCustomer) -> Result<Customer, sqlx::Error> {
        let result = sqlx::query("INSERT INTO customers (user_id,customer_code,full_name,email,phone,status) VALUES (?,?,?,?,?,?)")
            .bind(customer.user_id).bind(&customer.customer_code).bind(&customer.full_name)
            .bind(&customer.email).bind(&customer.phone).bind(&customer.status)
            .execute(pool).await?;
        Self::find_by_id(pool, result.last_insert_id())
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    /// Find one customer by its Webshop identifier.
    /// Tìm customer theo ID Webshop.
    pub async fn find_by_id(pool: &MySqlPool, id: u64) -> Result<Option<Customer>, sqlx::Error> {
        sqlx::query_as("SELECT id,user_id,customer_code,full_name,email,phone,status FROM customers WHERE id=? LIMIT 1")
            .bind(id).fetch_optional(pool).await
    }

    /// List customers in deterministic ID order.
    /// Liệt kê customer theo thứ tự ID ổn định.
    pub async fn find_all(pool: &MySqlPool) -> Result<Vec<Customer>, sqlx::Error> {
        sqlx::query_as("SELECT id,user_id,customer_code,full_name,email,phone,status FROM customers ORDER BY id ASC")
            .fetch_all(pool).await
    }

    /// Insert a customer address and return the persisted row.
    /// Thêm địa chỉ customer và trả về bản ghi đã lưu.
    pub async fn create_address(
        pool: &MySqlPool,
        address: &NewCustomerAddress,
    ) -> Result<CustomerAddress, sqlx::Error> {
        let mut tx = pool.begin().await?;
        let customer_exists: Option<u64> =
            sqlx::query_scalar("SELECT id FROM customers WHERE id=?")
                .bind(address.customer_id)
                .fetch_optional(&mut *tx)
                .await?;
        if customer_exists.is_none() {
            return Err(sqlx::Error::RowNotFound);
        }
        if address.is_default {
            sqlx::query("UPDATE customer_addresses SET is_default=FALSE WHERE customer_id=?")
                .bind(address.customer_id)
                .execute(&mut *tx)
                .await?;
        }
        let result = sqlx::query("INSERT INTO customer_addresses (customer_id,recipient_name,phone,address_line,ward,district,province,country_code,postal_code,is_default) VALUES (?,?,?,?,?,?,?,?,?,?)")
            .bind(address.customer_id).bind(&address.recipient_name).bind(&address.phone).bind(&address.address_line)
            .bind(&address.ward).bind(&address.district).bind(&address.province).bind(&address.country_code)
            .bind(&address.postal_code).bind(address.is_default).execute(&mut *tx).await?;
        let row: CustomerAddress = sqlx::query_as("SELECT id,customer_id,recipient_name,phone,address_line,ward,district,province,country_code,postal_code,is_default FROM customer_addresses WHERE id=?")
            .bind(result.last_insert_id()).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(row)
    }

    /// List all addresses belonging to a customer.
    /// Liệt kê địa chỉ của một customer.
    pub async fn find_addresses(
        pool: &MySqlPool,
        customer_id: u64,
    ) -> Result<Vec<CustomerAddress>, sqlx::Error> {
        sqlx::query_as("SELECT id,customer_id,recipient_name,phone,address_line,ward,district,province,country_code,postal_code,is_default FROM customer_addresses WHERE customer_id=? ORDER BY is_default DESC,id ASC")
            .bind(customer_id).fetch_all(pool).await
    }
}
