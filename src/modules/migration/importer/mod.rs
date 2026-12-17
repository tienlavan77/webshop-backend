//! Migration module orchestration and safe preflight execution.
//! Điều phối module migration và chạy preflight an toàn.

pub mod attributes;
pub mod cms;
mod cms_contract;
mod cms_pipeline;
mod cms_source;
mod cms_target;
pub mod common;
pub mod coupons;
pub mod customers;
pub mod inventory;
pub mod media;
mod media_contract;
mod media_storage;
mod order_money;
mod order_source;
pub mod orders;
pub mod payments;
mod product_details;
#[cfg(test)]
mod product_details_tests;
pub mod product_phase;
pub mod product_relations;
pub mod products;
pub mod refunds;
pub mod seo;
pub mod shipping;
pub mod taxonomy;
mod terms_contract;
mod user_source;
mod user_target;
pub mod users;
pub mod variants;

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
    ProductTerms,
    ProductImages,
    Variants,
    Attributes,
    Inventory,
    Customers,
    Orders,
    Payments,
    Shipping,
    Refunds,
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
            "taxonomy" | "terms" => Ok(Self::Taxonomy),
            "media" => Ok(Self::Media),
            "cms" | "posts" => Ok(Self::Cms),
            "products" => Ok(Self::Products),
            "product-terms" => Ok(Self::ProductTerms),
            "product-images" => Ok(Self::ProductImages),
            "variants" => Ok(Self::Variants),
            "attributes" => Ok(Self::Attributes),
            "inventory" => Ok(Self::Inventory),
            "customers" => Ok(Self::Customers),
            "orders" => Ok(Self::Orders),
            "payments" => Ok(Self::Payments),
            "shipping" => Ok(Self::Shipping),
            "refunds" => Ok(Self::Refunds),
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
            Self::ProductTerms => "product-terms",
            Self::ProductImages => "product-images",
            Self::Variants => "variants",
            Self::Attributes => "attributes",
            Self::Inventory => "inventory",
            Self::Customers => "customers",
            Self::Orders => "orders",
            Self::Payments => "payments",
            Self::Shipping => "shipping",
            Self::Refunds => "refunds",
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
        super::policy::policies()?;
        let registry = super::registry::load()?;
        let adapter = if module == MigrationModule::Customers {
            "users"
        } else if matches!(
            module,
            MigrationModule::Payments | MigrationModule::Shipping | MigrationModule::Refunds
        ) {
            "orders"
        } else {
            module.as_str()
        };
        registry
            .validate_target(&self.target, &registry.for_modules(&[adapter]))
            .await?;
        if matches!(
            module,
            MigrationModule::Orders
                | MigrationModule::Payments
                | MigrationModule::Shipping
                | MigrationModule::Refunds
        ) {
            let mut report = orders::import_orders(source, &self.target, false).await?;
            report.module = module.as_str().into();
            return Ok(report);
        }
        if matches!(module, MigrationModule::Users | MigrationModule::Customers) {
            let mut report = users::import_users(source, &self.target, false).await?;
            report.module = module.as_str().into();
            return Ok(report);
        }
        if module == MigrationModule::Products {
            return products::import_products(source, &self.target, false).await;
        }
        if module == MigrationModule::ProductTerms {
            return product_relations::import_product_terms(source, &self.target, false).await;
        }
        if module == MigrationModule::ProductImages {
            return product_relations::import_product_images(source, &self.target, false).await;
        }
        if module == MigrationModule::Attributes {
            return attributes::import_attributes(source, &self.target, false).await;
        }
        if module == MigrationModule::Taxonomy {
            return taxonomy::import_taxonomy(source, &self.target, false).await;
        }
        if module == MigrationModule::Variants {
            return variants::import_variants(source, &self.target, false).await;
        }
        if module == MigrationModule::Cms {
            return cms::import_cms(source, &self.target, false).await;
        }
        if module == MigrationModule::Seo {
            return seo::import_seo(source, &self.target, false).await;
        }
        if module == MigrationModule::Media {
            return media::import_media(source, &self.target, false).await;
        }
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

    /// Run one module, refusing unsupported writes instead of silently changing partial data.
    /// Chạy một module và từ chối ghi nếu importer thật chưa sẵn sàng.
    pub async fn run(
        &self,
        source: &WordPressSource,
        module: MigrationModule,
        confirm: bool,
    ) -> Result<MigrationReport, String> {
        let report = self.preflight(source, module).await?;
        if !confirm {
            return Ok(report);
        }
        match module {
            MigrationModule::Attributes => {
                attributes::import_attributes(source, &self.target, true).await
            }
            MigrationModule::Users => users::import_users(source, &self.target, true).await,
            MigrationModule::Cms => cms::import_cms(source, &self.target, true).await,
            MigrationModule::Media => media::import_media(source, &self.target, true).await,
            MigrationModule::Products => {
                products::import_products(source, &self.target, true).await
            }
            MigrationModule::ProductTerms => {
                product_relations::import_product_terms(source, &self.target, true).await
            }
            MigrationModule::ProductImages => {
                product_relations::import_product_images(source, &self.target, true).await
            }
            MigrationModule::Taxonomy => {
                taxonomy::import_taxonomy(source, &self.target, true).await
            }
            MigrationModule::Seo => seo::import_seo(source, &self.target, true).await,
            MigrationModule::Coupons => coupons::import_coupons(source, &self.target, true).await,
            MigrationModule::Inventory => {
                inventory::import_inventory(source, &self.target, true).await
            }
            MigrationModule::Orders => orders::import_orders(source, &self.target, true).await,
            MigrationModule::Customers => {
                customers::import_customers(source, &self.target, true).await
            }
            MigrationModule::Variants => {
                variants::import_variants(source, &self.target, true).await
            }
            MigrationModule::Payments => {
                payments::import_payments(source, &self.target, true).await
            }
            MigrationModule::Shipping => {
                shipping::import_shipping(source, &self.target, true).await
            }
            MigrationModule::Refunds => refunds::import_refunds(source, &self.target, true).await,
            _ => Err(format!(
                "confirm importer for module '{}' is not implemented yet; preflight completed without writes",
                module.as_str()
            )),
        }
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
            MigrationModule::Variants,
            MigrationModule::Attributes,
            MigrationModule::Inventory,
            MigrationModule::Customers,
            MigrationModule::Orders,
            MigrationModule::Payments,
            MigrationModule::Shipping,
            MigrationModule::Refunds,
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
