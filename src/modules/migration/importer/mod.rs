//! Migration module orchestration and safe preflight execution.
//! Điều phối module migration và chạy preflight an toàn.

use std::collections::BTreeSet;

use serde::Serialize;
use sqlx::MySqlPool;
use uuid::Uuid;

use super::{extractor, report::MigrationReport, source::WordPressSource, validator};

/// Supported migration modules in dependency order.
/// Các module migration được hỗ trợ theo thứ tự phụ thuộc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum MigrationModule {
    Users,
    Taxonomy,
    Media,
    Cms,
    Products,
    Inventory,
    Customers,
    Orders,
    Payments,
    Coupons,
    Seo,
    Validate,
}

impl MigrationModule {
    /// Parse a CLI module name.
    /// Phân tích tên module từ CLI.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "users" => Ok(Self::Users),
            "taxonomy" => Ok(Self::Taxonomy),
            "media" => Ok(Self::Media),
            "cms" => Ok(Self::Cms),
            "products" => Ok(Self::Products),
            "inventory" => Ok(Self::Inventory),
            "customers" => Ok(Self::Customers),
            "orders" => Ok(Self::Orders),
            "payments" => Ok(Self::Payments),
            "coupons" => Ok(Self::Coupons),
            "seo" => Ok(Self::Seo),
            "validate" => Ok(Self::Validate),
            other => Err(format!("unsupported migration module: {other}")),
        }
    }

    /// Return the stable module name used in reports and checkpoints.
    /// Trả về tên module ổn định dùng trong report và checkpoint.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Users => "users",
            Self::Taxonomy => "taxonomy",
            Self::Media => "media",
            Self::Cms => "cms",
            Self::Products => "products",
            Self::Inventory => "inventory",
            Self::Customers => "customers",
            Self::Orders => "orders",
            Self::Payments => "payments",
            Self::Coupons => "coupons",
            Self::Seo => "seo",
            Self::Validate => "validate",
        }
    }
}

/// Coordinates source validation and target migration boundaries.
/// Điều phối kiểm tra nguồn và ranh giới migration đích.
#[derive(Clone)]
pub struct MigrationOrchestrator {
    target: MySqlPool,
}

impl MigrationOrchestrator {
    /// Create an orchestrator bound to the target Webshop database.
    /// Tạo orchestrator gắn với database Webshop đích.
    pub fn new(target: MySqlPool) -> Self {
        Self { target }
    }

    /// Run a non-mutating preflight for one migration module.
    /// Chạy preflight không ghi dữ liệu cho một module migration.
    pub async fn preflight(
        &self,
        source: &WordPressSource,
        module: MigrationModule,
    ) -> Result<MigrationReport, String> {
        let name = module.as_str();
        validator::validate_source(source, name).await?;
        let checked = if module == MigrationModule::Validate {
            0
        } else {
            extractor::count_module_rows(source, name).await?
        };
        let _ = &self.target;
        Ok(MigrationReport {
            run_id: Uuid::new_v4().to_string(),
            module: name.to_string(),
            checked,
            ..Default::default()
        })
    }

    /// Return the dependency-safe order for a requested module set.
    /// Trả về thứ tự an toàn theo dependency cho tập module được yêu cầu.
    pub fn order(modules: &[MigrationModule]) -> Vec<MigrationModule> {
        let order = [
            MigrationModule::Users,
            MigrationModule::Taxonomy,
            MigrationModule::Media,
            MigrationModule::Cms,
            MigrationModule::Products,
            MigrationModule::Inventory,
            MigrationModule::Customers,
            MigrationModule::Orders,
            MigrationModule::Payments,
            MigrationModule::Coupons,
            MigrationModule::Seo,
            MigrationModule::Validate,
        ];
        let requested: BTreeSet<_> = modules.iter().map(|m| m.as_str()).collect();
        order
            .into_iter()
            .filter(|m| requested.contains(m.as_str()))
            .collect()
    }
}
