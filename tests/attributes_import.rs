//! Exercise the complete attribute importer and real migrations on disposable MariaDB.
//! Kiểm tra importer thuộc tính đầy đủ và migration thật trên MariaDB tạm.
use sqlx::{MySqlPool, Row};
use webshop::modules::migration::{
    MigrationModule, MigrationOrchestrator,
    importer::common,
    source::{WordPressSource, WordPressSourceConfig},
};

/// Encode fixture strings with PHP byte lengths, including Unicode.
/// Mã hóa chuỗi fixture theo độ dài byte PHP, kể cả Unicode.
fn string(v: &str) -> String {
    format!("s:{}:\"{}\";", v.len(), v)
}
/// Encode one product attribute definition without handwritten byte lengths.
/// Tạo định nghĩa thuộc tính fixture không ghi tay độ dài byte.
fn definition(name: &str, value: &str, taxonomy: bool) -> String {
    format!(
        "a:6:{{{}{}{}{}{}i:0;{}i:1;{}i:1;{}i:{};}}",
        string("name"),
        string(name),
        string("value"),
        string(value),
        string("position"),
        string("is_visible"),
        string("is_variation"),
        string("is_taxonomy"),
        u8::from(taxonomy)
    )
}
/// Verify preflight, five-table confirm, idempotency, defaults/any and atomic conflict handling.
/// Kiểm tra preflight, confirm năm bảng, chống trùng, default/any và conflict nguyên tử.
#[tokio::test]
#[ignore = "requires disposable MariaDB ATTRIBUTES_TEST_PORT with cms_test/cms-test-only"]
async fn attributes_full_pipeline() {
    let port = std::env::var("ATTRIBUTES_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let opts = sqlx::mysql::MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("cms_test")
        .password("cms-test-only");
    let admin = MySqlPool::connect_with(opts.clone().database("mysql"))
        .await
        .unwrap();
    let db = format!("attr_test_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE DATABASE `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&admin)
    .await
    .unwrap();
    let pool = MySqlPool::connect_with(opts.database(&db)).await.unwrap();
    for migration in [
        include_str!("../migrations/20261215000500_create_product_brands.up.sql"),
        include_str!("../migrations/20261215000600_create_products.up.sql"),
        include_str!("../migrations/20261215000700_create_product_variants.up.sql"),
        include_str!("../migrations/20261215000800_create_product_attributes.up.sql"),
        include_str!("../migrations/20261215000900_create_product_attribute_values.up.sql"),
        include_str!("../migrations/20261215001000_create_product_attribute_assignments.up.sql"),
        include_str!(
            "../migrations/20261215001100_create_product_attribute_value_assignments.up.sql"
        ),
        include_str!("../migrations/20261215001200_create_product_variant_attribute_values.up.sql"),
        include_str!("../migrations/20261213000300_create_migration_entity_maps.up.sql"),
        include_str!("../migrations/20261213000500_create_migration_error_logs.up.sql"),
        include_str!("../migrations/20261215003400_scope_product_attributes.up.sql"),
        include_str!("../migrations/20261215003500_attribute_value_identity.up.sql"),
        include_str!("../migrations/20261215003600_attribute_defaults.up.sql"),
        include_str!("../migrations/20261215003700_variant_attribute_selection.up.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&pool).await.unwrap();
    }
    sqlx::raw_sql("CREATE TABLE wp_woocommerce_attribute_taxonomies(attribute_id BIGINT UNSIGNED,attribute_name VARCHAR(200),attribute_label VARCHAR(200),attribute_type VARCHAR(20),attribute_orderby VARCHAR(20),attribute_public INT);
        CREATE TABLE wp_terms(term_id BIGINT UNSIGNED,name VARCHAR(200),slug VARCHAR(200));
        CREATE TABLE wp_term_taxonomy(term_taxonomy_id BIGINT UNSIGNED,term_id BIGINT UNSIGNED,taxonomy VARCHAR(200),description LONGTEXT,parent BIGINT UNSIGNED);
        CREATE TABLE wp_termmeta(meta_id BIGINT AUTO_INCREMENT PRIMARY KEY,term_id BIGINT UNSIGNED,meta_key VARCHAR(200),meta_value LONGTEXT);
        CREATE TABLE wp_posts(ID BIGINT UNSIGNED,post_parent BIGINT UNSIGNED,post_type VARCHAR(30));
        CREATE TABLE wp_postmeta(meta_id BIGINT AUTO_INCREMENT PRIMARY KEY,post_id BIGINT UNSIGNED,meta_key VARCHAR(200),meta_value LONGTEXT);
        CREATE TABLE wp_term_relationships(object_id BIGINT UNSIGNED,term_taxonomy_id BIGINT UNSIGNED);
        INSERT INTO wp_woocommerce_attribute_taxonomies VALUES (1,'color','Color','select','name',1);
        INSERT INTO wp_terms VALUES(11,'Red','red'),(12,'Blue','blue');
        INSERT INTO wp_term_taxonomy VALUES(101,11,'pa_color','',0),(102,12,'pa_color','',0);
        INSERT INTO wp_posts VALUES(10,0,'product'),(20,10,'product_variation'),(21,10,'product_variation'),(99,999,'product_variation');
        INSERT INTO wp_term_relationships VALUES(10,102);
        INSERT INTO products(id,product_code,name,slug) VALUES(100,'p','Product','product');
        INSERT INTO product_variants(id,product_id,sku,variant_name) VALUES(200,100,'v20','Red'),(201,100,'v21','Any');").execute(&pool).await.unwrap();
    let product = format!(
        "a:2:{{{}{}{}{}}}",
        string("pa_color"),
        definition("pa_color", "", true),
        string("size"),
        definition("size", "Small | Large", false)
    );
    let defaults = format!(
        "a:2:{{{}{}{}{}}}",
        string("pa_color"),
        string("red"),
        string("size"),
        string("Small")
    );
    for (id, key, value) in [
        (10, "_product_attributes", product.as_str()),
        (10, "_default_attributes", defaults.as_str()),
        (20, "attribute_pa_color", "red"),
        (20, "attribute_color", ""),
        (20, "attribute_size", "Small"),
        (21, "attribute_pa_color", ""),
        // Deliberately omit attribute_size on variation 21: WooCommerce wildcard.
    ] {
        sqlx::query("INSERT INTO wp_postmeta(post_id,meta_key,meta_value) VALUES(?,?,?)")
            .bind(id)
            .bind(key)
            .bind(value)
            .execute(&pool)
            .await
            .unwrap();
    }
    let source = WordPressSource::connect(WordPressSourceConfig {
        host: "127.0.0.1".into(),
        port,
        database: db.clone(),
        user: "cms_test".into(),
        password: "cms-test-only".into(),
        prefix: "wp_".into(),
    })
    .await
    .unwrap();
    let mut tx = pool.begin().await.unwrap();
    for (kind, sid, table, id) in [
        ("products", 10, "products", 100),
        ("product_variations", 20, "product_variants", 200),
        ("product_variations", 21, "product_variants", 201),
    ] {
        common::save(
            &mut tx,
            source.identity(),
            kind,
            sid,
            table,
            id,
            &"0".repeat(64),
            &uuid::Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let importer = MigrationOrchestrator::new(pool.clone());
    let module = MigrationModule::parse("attributes").unwrap();
    let dry = importer.run(&source, module, false).await.unwrap();
    let detail = dry.attributes.unwrap();
    assert!(detail.ready_to_confirm);
    assert_eq!(detail.local_attributes, 1);
    assert_eq!(detail.any_selections, 2);
    assert!(
        detail
            .warnings
            .iter()
            .any(|w| w.contains("missing term relationship")
                && w.contains("variation 20 explicit selection"))
    );
    assert!(
        detail
            .warnings
            .iter()
            .any(|w| w.contains("variation 21: missing attribute selection size"))
    );
    assert_eq!(
        (
            detail.definitions.checked,
            detail.values.checked,
            detail.product_assignments.checked,
            detail.allowed_values.checked,
            detail.variant_selections.checked
        ),
        (2, 4, 2, 4, 4)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM product_attributes")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_entity_maps")
            .fetch_one(&pool)
            .await
            .unwrap(),
        3
    );
    let report = importer.run(&source, module, true).await.unwrap();
    assert_eq!(report.inserted, 16);
    assert_eq!(report.skipped, 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM product_attribute_value_assignments WHERE is_default=1"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        2
    );
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT COUNT(*) FROM product_variant_attribute_values WHERE selection_mode='any' AND attribute_value_id IS NULL").fetch_one(&pool).await.unwrap(),2);
    let global = sqlx::query("SELECT sort_by,is_public FROM product_attributes WHERE code='color'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(global.get::<String, _>("sort_by"), "name");
    assert!(global.get::<bool, _>("is_public"));
    let repeat = importer.run(&source, module, true).await.unwrap();
    assert_eq!((repeat.inserted, repeat.existing), (0, 16));
    sqlx::query("UPDATE wp_postmeta SET meta_value='missing' WHERE post_id=20 AND meta_key='attribute_size'").execute(&pool).await.unwrap();
    assert!(
        importer
            .run(&source, module, false)
            .await
            .unwrap_err()
            .contains("outside product allowed")
    );
    sqlx::query(
        "UPDATE wp_postmeta SET meta_value='Small' WHERE post_id=20 AND meta_key='attribute_size'",
    )
    .execute(&pool)
    .await
    .unwrap();
    // Remove ownership to ensure coincidentally matching rows cannot be silently adopted.
    sqlx::query("UPDATE product_attributes SET name='Edited' WHERE code='color'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        importer
            .run(&source, module, true)
            .await
            .unwrap_err()
            .contains("fields changed")
    );
    sqlx::query("UPDATE product_attributes SET name='Color' WHERE code='color'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM migration_error_logs WHERE error_code='ATTRIBUTE_ORPHAN_VARIANT'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    // Force a late conflict after earlier new definitions were inserted in the write path.
    sqlx::query("INSERT INTO wp_woocommerce_attribute_taxonomies VALUES (2,'znew','New attribute','select','menu_order',0)").execute(&pool).await.unwrap();
    sqlx::query("UPDATE product_variant_attribute_values SET selection_mode='any',attribute_value_id=NULL WHERE product_variant_id=200").execute(&pool).await.unwrap();
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migration_entity_maps")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        webshop::modules::migration::importer::attributes::import_attributes(&source, &pool, true)
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM product_attributes WHERE code='znew'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_entity_maps")
            .fetch_one(&pool)
            .await
            .unwrap(),
        before
    );
    // Restore selections, then validate that a target without mapping is never adopted.
    sqlx::raw_sql("DELETE FROM migration_entity_maps WHERE source_entity_type='wc_variant_attribute'; DELETE FROM product_variant_attribute_values;").execute(&pool).await.unwrap();
    webshop::modules::migration::importer::attributes::import_attributes(&source, &pool, true)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM migration_entity_maps WHERE source_entity_type='wc_variant_attribute'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        importer
            .run(&source, module, false)
            .await
            .unwrap_err()
            .contains("without source mapping")
    );
    source.pool().close().await;
    pool.close().await;
    sqlx::query(&format!("DROP DATABASE `{db}`"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}
