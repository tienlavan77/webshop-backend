//! WordPress-to-Webshop migration orchestration and audit boundaries.
//! Điều phối migration WordPress sang Webshop và các ranh giới audit.

pub mod extractor;
pub mod importer;
pub mod mapping;
pub mod policy;
pub mod registry;
pub mod report;
pub mod source;
pub mod transformer;
pub mod validator;

pub use importer::{MigrationModule, MigrationOrchestrator};
