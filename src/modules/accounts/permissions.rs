//! Application-owned permission catalog; operators can assign known actions but cannot invent ineffective keys.

/// Every permission exposed by the newly mounted domain APIs.
pub const CATALOG: &[(&str, &str)] = &[
    ("users.view", "View accounts"),
    ("users.manage", "Manage accounts"),
    ("roles.view", "View roles and permissions"),
    ("roles.manage", "Manage roles"),
    ("cms.articles.manage", "Manage posts and pages"),
    ("cms.pages.manage", "Manage pages"),
    ("terms.manage", "Manage taxonomy terms"),
    ("comments.manage", "Moderate comments"),
    ("media.manage", "Manage media"),
    ("seo.manage", "Manage SEO"),
    ("settings.manage", "Manage public site settings"),
    ("products.view", "View administrative catalog"),
    ("products.create", "Create products"),
    ("products.update", "Update products and attributes"),
    ("products.delete", "Archive products"),
    ("orders.view", "View orders"),
    ("orders.manage", "Manage draft orders"),
    ("payments.manage", "Record manual payments"),
    ("shipments.manage", "Record shipments"),
    ("refunds.manage", "Record manual refunds"),
    ("migration.reports.view", "View migration summaries"),
];
