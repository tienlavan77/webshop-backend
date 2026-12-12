//! Disposable MariaDB coverage for product backfill, idempotency, conflict refusal and atomic rollback.
use super::{common, products::import_products};
use crate::modules::migration::source::{WordPressSource, WordPressSourceConfig};
use sqlx::{Connection, MySqlPool, Row};

/// Exercise real SQL and constraints against a throwaway schema, never the configured website database.
#[tokio::test]
#[ignore = "requires disposable MariaDB via PRODUCT_TEST_PORT"]
async fn product_details_atomic_backfill() {
    let port: u16 = std::env::var("PRODUCT_TEST_PORT")
        .expect("PRODUCT_TEST_PORT")
        .parse()
        .unwrap();
    let opts = sqlx::mysql::MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("root");
    let admin = MySqlPool::connect_with(opts.clone()).await.unwrap();
    let db = format!("product_details_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE DATABASE `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&admin)
    .await
    .unwrap();
    let pool = MySqlPool::connect_with(opts.database(&db)).await.unwrap();
    // All SQL is the actual shipped schema, including content versioning and its foreign keys.
    for sql in [
        include_str!("../../../../migrations/20261126000100_create_users.up.sql"),
        include_str!("../../../../migrations/20261215000100_create_media_files.up.sql"),
        include_str!("../../../../migrations/20261215000500_create_product_brands.up.sql"),
        include_str!("../../../../migrations/20261215000600_create_products.up.sql"),
        include_str!("../../../../migrations/20261215000700_create_product_variants.up.sql"),
        include_str!("../../../../migrations/20261215001300_create_product_meta.up.sql"),
        include_str!("../../../../migrations/20261215001400_create_terms.up.sql"),
        include_str!("../../../../migrations/20261215001500_create_term_assignments.up.sql"),
        include_str!("../../../../migrations/20261215001700_create_contents.up.sql"),
        include_str!("../../../../migrations/20261215001800_create_product_images.up.sql"),
        include_str!("../../../../migrations/20261215002100_version_contents.up.sql"),
        include_str!("../../../../migrations/20261213000300_create_migration_entity_maps.up.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&pool).await.unwrap();
    }
    sqlx::raw_sql("CREATE TABLE shop_posts (ID BIGINT UNSIGNED PRIMARY KEY,post_title TEXT,post_name TEXT,post_status TEXT,post_type TEXT,post_excerpt TEXT,post_content LONGTEXT) ENGINE=InnoDB;
        CREATE TABLE shop_wc_product_meta_lookup(product_id BIGINT UNSIGNED PRIMARY KEY,sku VARCHAR(100),min_price DOUBLE) ENGINE=InnoDB;
        CREATE TABLE shop_postmeta (meta_id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,post_id BIGINT UNSIGNED,meta_key VARCHAR(200),meta_value LONGTEXT) ENGINE=InnoDB;
        CREATE TABLE shop_options(option_name VARCHAR(200),option_value LONGTEXT) ENGINE=InnoDB;
        CREATE TABLE shop_term_taxonomy(term_id BIGINT UNSIGNED,term_taxonomy_id BIGINT UNSIGNED,taxonomy VARCHAR(100)) ENGINE=InnoDB;
        CREATE TABLE shop_term_relationships(object_id BIGINT UNSIGNED,term_taxonomy_id BIGINT UNSIGNED,term_order INT) ENGINE=InnoDB;
        INSERT INTO shop_posts VALUES (10,'Legacy','legacy','publish','product','Tóm tắt','<p>Nội dung gốc</p>'),(20,'New','new','publish','product','','<p>New body</p>');
        INSERT INTO shop_wc_product_meta_lookup VALUES(10,'legacy',12.5),(20,'new',5);
        INSERT INTO shop_options VALUES('woocommerce_weight_unit','kg'),('woocommerce_dimension_unit','cm');
        INSERT INTO shop_postmeta(post_id,meta_key,meta_value) VALUES (10,'_weight','0'),(10,'_length','2.5000'),(10,'_thumbnail_id','90'),(10,'_product_image_gallery','91,90,91'),(10,'_upsell_ids','a:1:{i:0;i:20;}'),(10,'_tax_status','taxable'),(10,'_wc_average_rating','4.50000'),(10,'_wc_review_count','7');
        INSERT INTO shop_term_taxonomy VALUES(3,30,'product_cat'),(4,40,'product_tag');
        INSERT INTO shop_term_relationships VALUES(10,30,0),(10,40,1);
        INSERT INTO products(id,product_code,name,slug,status) VALUES(100,'legacy','Legacy','legacy','published');
        INSERT INTO media_files(id,file_name) VALUES(900,'image.jpg'),(901,'gallery.jpg');").execute(&pool).await.unwrap();
    let reader = format!(
        "product_read_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    sqlx::query(&format!(
        "CREATE USER '{reader}'@'127.0.0.1' IDENTIFIED BY 'product-test-only'"
    ))
    .execute(&admin)
    .await
    .unwrap();
    sqlx::query(&format!(
        "GRANT SELECT ON `{db}`.* TO '{reader}'@'127.0.0.1'"
    ))
    .execute(&admin)
    .await
    .unwrap();
    let source = WordPressSource::connect(WordPressSourceConfig {
        host: "127.0.0.1".into(),
        port,
        database: db.clone(),
        user: reader.clone(),
        password: "product-test-only".into(),
        prefix: "shop_".into(),
    })
    .await
    .unwrap();
    // Reproduce a legacy product mapping with no metadata/body and unrelated target IDs.
    let mut conn = pool.acquire().await.unwrap();
    let legacy_hash =
        common::fingerprint(&(10u64, "Legacy", "legacy", "publish", "legacy", 12.5f64)).unwrap();
    for (kind, sid, table, id, hash) in [
        ("products", 10, "products", 100, legacy_hash.as_str()),
        ("attachments", 90, "media_files", 900, "fixture"),
        ("attachments", 91, "media_files", 901, "fixture"),
        ("term_taxonomy", 30, "terms", 300, "fixture"),
        ("term_taxonomy", 40, "terms", 400, "fixture"),
    ] {
        common::save(
            &mut conn,
            source.identity(),
            kind,
            sid,
            table,
            id,
            hash,
            "fixture",
        )
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO terms(id,term_type,name,slug,source_system,source_id,source_taxonomy) VALUES(300,'category','Cat','cat',?,'3','product_cat'),(400,'tag','Tag','tag',?,'4','product_tag')")
        .bind(source.identity()).bind(source.identity()).execute(&pool).await.unwrap();
    drop(conn);
    let pre = import_products(&source, &pool, false).await.unwrap();
    assert_eq!(pre.existing, 1);
    assert_eq!(pre.product_meta_pending, Some(2));
    assert_eq!(pre.product_dependencies_pending, Some(1));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM product_meta")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM products")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    let report = import_products(&source, &pool, true).await.unwrap();
    assert_eq!((report.inserted, report.existing), (1, 1));
    assert_eq!(report.product_meta_inserted, Some(2));
    assert_eq!(report.product_contents_written, Some(2));
    let row = sqlx::query("SELECT CAST(weight AS CHAR) weight,CAST(length AS CHAR) length,feature_image_id,image_library,upsell_product_ids,category_ids,tag_ids,legacy_review_count FROM product_meta WHERE product_id=100").fetch_one(&pool).await.unwrap();
    assert_eq!(row.get::<String, _>("weight"), "0.000000");
    assert_eq!(row.get::<String, _>("length"), "2.500000");
    assert_eq!(row.get::<u64, _>("feature_image_id"), 900);
    assert_eq!(
        row.get::<serde_json::Value, _>("image_library"),
        serde_json::json!([901, 900])
    );
    assert_eq!(
        row.get::<serde_json::Value, _>("category_ids"),
        serde_json::json!([300])
    );
    assert_eq!(
        row.get::<serde_json::Value, _>("tag_ids"),
        serde_json::json!([400])
    );
    let new_id: u64 = sqlx::query_scalar("SELECT id FROM products WHERE slug='new'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        row.get::<serde_json::Value, _>("upsell_product_ids"),
        serde_json::json!([new_id])
    );
    let text:(String,String)=sqlx::query_as("SELECT excerpt,body FROM contents WHERE entity_type='product' AND relation_id=100 AND is_current=TRUE").fetch_one(&pool).await.unwrap();
    assert_eq!(text, ("Tóm tắt".into(), "<p>Nội dung gốc</p>".into()));
    let rerun = import_products(&source, &pool, true).await.unwrap();
    assert_eq!(rerun.existing, 2);
    assert_eq!(rerun.product_meta_inserted, Some(0));
    assert_eq!(rerun.product_contents_written, Some(0));
    // A manual target edit must survive a rejected import.
    sqlx::query("UPDATE product_meta SET weight=9 WHERE product_id=100")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        import_products(&source, &pool, false)
            .await
            .unwrap_err()
            .contains("refusing overwrite")
    );
    assert!(
        import_products(&source, &pool, true)
            .await
            .unwrap_err()
            .contains("refusing overwrite")
    );
    sqlx::query("UPDATE product_meta SET weight=0 WHERE product_id=100")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE shop_posts SET post_content='changed' WHERE ID=10")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        import_products(&source, &pool, true)
            .await
            .unwrap_err()
            .contains("source changed")
    );
    sqlx::query("UPDATE shop_posts SET post_content='<p>Nội dung gốc</p>' WHERE ID=10")
        .execute(&pool)
        .await
        .unwrap();
    // A late missing reference must roll back earlier new core rows and all supplemental writes.
    sqlx::raw_sql("INSERT INTO shop_posts VALUES(30,'Rollback','rollback','publish','product','','body'); INSERT INTO shop_wc_product_meta_lookup VALUES(30,'rollback',1); INSERT INTO shop_postmeta(post_id,meta_key,meta_value) VALUES(30,'_thumbnail_id','99999');").execute(&pool).await.unwrap();
    assert!(
        import_products(&source, &pool, true)
            .await
            .unwrap_err()
            .contains("missing attachments mapping")
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM products WHERE slug='rollback'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM product_images WHERE product_id=100")
            .fetch_one(&pool)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM term_assignments WHERE entity_type='product' AND entity_id=100"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        2
    );
    source.pool().close().await;
    pool.close().await;
    let mut admin = admin.acquire().await.unwrap().detach();
    sqlx::query(&format!("DROP DATABASE `{db}`"))
        .execute(&mut admin)
        .await
        .unwrap();
    sqlx::query(&format!("DROP USER '{reader}'@'127.0.0.1'"))
        .execute(&mut admin)
        .await
        .unwrap();
    admin.close().await.unwrap();
}
