//! Verify the SEO production pipeline on real schema and a disposable copy of the dump.
//! Kiểm tra pipeline SEO thật trên schema thực và bản dump tạm biệt lập.
use sqlx::MySqlPool;
use webshop::modules::migration::{
    MigrationModule, MigrationOrchestrator,
    importer::common,
    source::{WordPressSource, WordPressSourceConfig},
};

/// Import all eligible SEO entities, verify retry and force a late transactional failure.
/// Import mọi entity SEO hợp lệ, kiểm tra chạy lại và gây lỗi cuối transaction.
#[tokio::test]
#[ignore = "requires SEO_TEST_PORT and disposable wp_snapshot"]
async fn seo_dump_atomic_pipeline() {
    let port = std::env::var("SEO_TEST_PORT")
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
    let db = format!("seo_test_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE DATABASE `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&admin)
    .await
    .unwrap();
    let target = MySqlPool::connect_with(opts.database(&db)).await.unwrap();
    for sql in [
        include_str!("../migrations/20261126000100_create_users.up.sql"),
        include_str!("../migrations/20261215000100_create_media_files.up.sql"),
        include_str!("../migrations/20261215000500_create_product_brands.up.sql"),
        include_str!("../migrations/20261215000600_create_products.up.sql"),
        include_str!("../migrations/20261215001400_create_terms.up.sql"),
        include_str!("../migrations/20261215001600_create_posts.up.sql"),
        include_str!("../migrations/20261213000300_create_migration_entity_maps.up.sql"),
        include_str!("../migrations/20261213000500_create_migration_error_logs.up.sql"),
        include_str!("../migrations/20261213000600_create_migration_meta_audits.up.sql"),
        include_str!("../migrations/20261215003800_create_content_seo.up.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&target).await.unwrap();
    }
    let source = WordPressSource::connect(WordPressSourceConfig {
        host: "127.0.0.1".into(),
        port,
        database: "wp_snapshot".into(),
        user: "cms_test".into(),
        password: "cms-test-only".into(),
        prefix: "shop_".into(),
    })
    .await
    .unwrap();
    let posts:Vec<(u64,String)>=sqlx::query_as("SELECT ID,post_type FROM shop_posts WHERE post_type IN ('post','page','product','attachment') ORDER BY ID").fetch_all(source.pool()).await.unwrap();
    let mut tx = target.begin().await.unwrap();
    for (sid, kind) in posts {
        let (table, map, id) = match kind.as_str() {
            "product" => {
                let id = sqlx::query(
                    "INSERT INTO products(product_code,name,slug) VALUES (?,'Fixture',?)",
                )
                .bind(format!("p{sid}"))
                .bind(format!("p{sid}"))
                .execute(&mut *tx)
                .await
                .unwrap()
                .last_insert_id();
                ("products", "products", id)
            }
            "attachment" => {
                let id=sqlx::query("INSERT INTO media_files(file_name,source_system,source_id) VALUES ('fixture.jpg',?,?)").bind(source.identity()).bind(sid.to_string()).execute(&mut *tx).await.unwrap().last_insert_id();
                ("media_files", "attachments", id)
            }
            _ => {
                let id = sqlx::query(
                    "INSERT INTO posts(content_type,title,slug) VALUES ('page','Fixture',?)",
                )
                .bind(format!("p{sid}"))
                .execute(&mut *tx)
                .await
                .unwrap()
                .last_insert_id();
                ("posts", "posts", id)
            }
        };
        common::save(
            &mut tx,
            source.identity(),
            map,
            sid,
            table,
            id,
            &"0".repeat(64),
            &uuid::Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
    }
    let terms:Vec<(u64,u64,String)>=sqlx::query_as("SELECT term_taxonomy_id,term_id,taxonomy FROM shop_term_taxonomy WHERE taxonomy IN ('category','post_tag','product_cat','product_tag')").fetch_all(source.pool()).await.unwrap();
    for (tt, sid, tax) in terms {
        let kind = match tax.as_str() {
            "category" => "category",
            "post_tag" => "tag",
            "product_cat" => "product_category",
            _ => "product_tag",
        };
        let id=sqlx::query("INSERT INTO terms(term_type,name,slug,source_system,source_id,source_taxonomy) VALUES (?,'Fixture',?,?,?,?)").bind(kind).bind(format!("t{tt}")).bind(source.identity()).bind(sid.to_string()).bind(tax).execute(&mut *tx).await.unwrap().last_insert_id();
        common::save(
            &mut tx,
            source.identity(),
            "term_taxonomy",
            tt,
            "terms",
            id,
            &"0".repeat(64),
            &uuid::Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let orchestrator = MigrationOrchestrator::new(target.clone());
    let module = MigrationModule::parse("seo").unwrap();
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migration_entity_maps")
        .fetch_one(&target)
        .await
        .unwrap();
    let dry = orchestrator.run(&source, module, false).await.unwrap();
    println!(
        "SEO eligible pending: {}; excluded: {}",
        dry.seo.as_ref().unwrap().pending,
        dry.skipped
    );
    assert!(dry.seo.as_ref().unwrap().pending > 0);
    assert!(dry.seo.as_ref().unwrap().terms > 0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_meta_audits")
            .fetch_one(&target)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_error_logs")
            .fetch_one(&target)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM content_seo")
            .fetch_one(&target)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_entity_maps")
            .fetch_one(&target)
            .await
            .unwrap(),
        before
    );
    let result = orchestrator.run(&source, module, true).await.unwrap();
    assert_eq!(result.inserted, dry.seo.unwrap().pending);
    let audit_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migration_error_logs")
        .fetch_one(&target)
        .await
        .unwrap();
    let retry = orchestrator.run(&source, module, true).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_error_logs")
            .fetch_one(&target)
            .await
            .unwrap(),
        audit_before
    );
    assert_eq!(retry.inserted, 0);
    assert_eq!(retry.existing, result.inserted);
    assert!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM content_seo WHERE source_metadata IS NOT NULL"
        )
        .fetch_one(&target)
        .await
        .unwrap()
            > 0
    );
    // Remove an early SEO row and make a later one conflict; first insert must roll back.
    let first: (u64, String, String) = sqlx::query_as(
        "SELECT id,entity_type,source_entity_id FROM content_seo ORDER BY id LIMIT 1",
    )
    .fetch_one(&target)
    .await
    .unwrap();
    sqlx::query("DELETE FROM content_seo WHERE id=?")
        .bind(first.0)
        .execute(&target)
        .await
        .unwrap();
    sqlx::query("DELETE FROM migration_entity_maps WHERE source_system=? AND source_entity_type=? AND source_entity_id=?").bind(source.identity()).bind(format!("seo_{}",first.1)).bind(&first.2).execute(&target).await.unwrap();
    sqlx::query("UPDATE content_seo SET meta_title='Edited by Webshop' WHERE id=(SELECT last_id FROM (SELECT MAX(id) last_id FROM content_seo) last_row)").execute(&target).await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM content_seo")
        .fetch_one(&target)
        .await
        .unwrap();
    assert!(
        webshop::modules::migration::importer::seo::import_seo(&source, &target, true)
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM content_seo")
            .fetch_one(&target)
            .await
            .unwrap(),
        count
    );
    target.close().await;
    source.pool().close().await;
    sqlx::query(&format!("DROP DATABASE `{db}`"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}
