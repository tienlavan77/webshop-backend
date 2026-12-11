//! Run the production CMS pipeline against a disposable MariaDB schema.
//! Kiểm tra pipeline CMS thật trên schema MariaDB tạm, không dùng database ứng dụng.
use sqlx::{MySqlPool, Row};
use webshop::modules::migration::{
    importer::{cms::import_cms, common},
    source::{WordPressSource, WordPressSourceConfig},
};

/// Build source fixtures and apply the real destination migrations in a test schema.
/// Tạo fixture nguồn và áp dụng migration đích thật trong schema test.
async fn fixture(pool: &MySqlPool) {
    for migration in [
        include_str!("../migrations/20261126000100_create_users.up.sql"),
        include_str!("../migrations/20261215000100_create_media_files.up.sql"),
        include_str!("../migrations/20261215001400_create_terms.up.sql"),
        include_str!("../migrations/20261215001500_create_term_assignments.up.sql"),
        include_str!("../migrations/20261215001600_create_posts.up.sql"),
        include_str!("../migrations/20261215001700_create_contents.up.sql"),
        include_str!("../migrations/20261215002100_version_contents.up.sql"),
        include_str!("../migrations/20261213000300_create_migration_entity_maps.up.sql"),
        include_str!("../migrations/20261213000500_create_migration_error_logs.up.sql"),
    ] {
        sqlx::raw_sql(migration).execute(pool).await.unwrap();
    }
    sqlx::raw_sql(
        "CREATE TABLE wp_users (ID BIGINT UNSIGNED PRIMARY KEY);
        INSERT INTO wp_users VALUES (7);
        CREATE TABLE wp_options (option_name VARCHAR(191),option_value LONGTEXT);
        INSERT INTO wp_options VALUES ('gmt_offset','7'),('timezone_string','');
        CREATE TABLE wp_posts (
            ID BIGINT UNSIGNED PRIMARY KEY, post_type VARCHAR(30), post_author BIGINT UNSIGNED,
            post_parent BIGINT UNSIGNED, post_title TEXT, post_name VARCHAR(255),
            post_content LONGTEXT, post_excerpt TEXT, post_status VARCHAR(30), post_password TEXT,
            post_date_gmt DATETIME, post_modified_gmt DATETIME
        );
        CREATE TABLE wp_postmeta (meta_id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,post_id BIGINT UNSIGNED,meta_key VARCHAR(255),meta_value LONGTEXT);
        CREATE TABLE wp_term_taxonomy (term_taxonomy_id BIGINT UNSIGNED PRIMARY KEY,term_id BIGINT UNSIGNED,taxonomy VARCHAR(100));
        CREATE TABLE wp_term_relationships (object_id BIGINT UNSIGNED,term_taxonomy_id BIGINT UNSIGNED,term_order INT);
        INSERT INTO wp_posts VALUES
            (10,'post',7,0,'Article','article','<p>Xin chào anh</p>','Tóm tắt','publish','','2025-01-01','2025-01-02'),
            (20,'page',1,10,'Page','','<p>Nội dung trang</p>','Tóm tắt trang','pending','','2025-01-01','2025-01-02'),
            (30,'revision',7,10,'Revision','revision','OLD','OLD','inherit','','2025-01-01','2025-01-02');
        INSERT INTO wp_postmeta (post_id,meta_key,meta_value) VALUES (10,'_thumbnail_id','99');
        INSERT INTO wp_term_taxonomy VALUES (101,11,'category'),(102,12,'post_tag'),(103,13,'pa_color');
        INSERT INTO wp_term_relationships VALUES (10,101,2),(10,102,0),(10,103,0);
        INSERT INTO users (id,username,email,password_hash) VALUES (70,'author','author@example.test','fixture');"
    ).execute(pool).await.unwrap();
}

/// Verify writes, dry runs, duplicate prevention, safe backfills and atomic rollback.
/// Kiểm tra ghi dữ liệu, preflight, chống trùng, bổ sung an toàn và rollback nguyên tử.
#[tokio::test]
#[ignore = "requires disposable MariaDB on CMS_TEST_PORT, cms_test/cms-test-only fixture account"]
async fn cms_atomic_import_and_backfill() {
    let port: u16 = std::env::var("CMS_TEST_PORT")
        .expect("disposable server port")
        .parse()
        .unwrap();
    let options = sqlx::mysql::MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("cms_test")
        .password("cms-test-only");
    let admin = MySqlPool::connect_with(options.clone().database("mysql"))
        .await
        .unwrap();
    let database = format!("cms_test_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE DATABASE `{database}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&admin)
    .await
    .unwrap();
    let target = MySqlPool::connect_with(options.database(&database))
        .await
        .unwrap();
    fixture(&target).await;
    let source = WordPressSource::connect(WordPressSourceConfig {
        host: "127.0.0.1".into(),
        port,
        database: database.clone(),
        user: "cms_test".into(),
        password: "cms-test-only".into(),
        prefix: "wp_".into(),
    })
    .await
    .unwrap();
    sqlx::query("INSERT INTO media_files (id,file_name,source_system,source_id) VALUES (990,'fixture.jpg',?,'99')")
        .bind(source.identity()).execute(&target).await.unwrap();
    for (id, sid, taxonomy, kind) in [
        (110, 11, "category", "category"),
        (120, 12, "post_tag", "tag"),
    ] {
        sqlx::query("INSERT INTO terms (id,term_type,name,slug,source_system,source_id,source_taxonomy) VALUES (?,?,?,?,?,?,?)")
            .bind(id).bind(kind).bind(kind).bind(kind).bind(source.identity()).bind(sid.to_string()).bind(taxonomy)
            .execute(&target).await.unwrap();
    }
    let mut tx = target.begin().await.unwrap();
    for (kind, sid, table, id) in [
        ("users", 7, "users", 70),
        ("attachments", 99, "media_files", 990),
        ("term_taxonomy", 101, "terms", 110),
        ("term_taxonomy", 102, "terms", 120),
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
    sqlx::raw_sql("ALTER TABLE wp_posts ADD post_date DATETIME, ADD post_modified DATETIME;
        UPDATE wp_posts SET post_date='2021-09-14 10:36:10',post_modified='2021-09-14 10:36:10';
        SET SESSION sql_mode='';
        UPDATE wp_posts SET post_date_gmt='0000-00-00 00:00:00',post_modified_gmt='0000-00-00 00:00:00' WHERE ID=20;")
        .execute(&target).await.unwrap();
    let dry = import_cms(&source, &target, false).await.unwrap();
    assert_eq!((dry.checked, dry.inserted), (2, 0));
    assert_eq!(dry.cms_timestamp_fallbacks, Some(2));
    assert_eq!(dry.cms_generated_slugs, Some(1));
    assert_eq!(dry.cms_missing_authors, Some(1));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_error_logs")
            .fetch_one(&target)
            .await
            .unwrap(),
        0
    );
    assert_eq!(dry.cms_featured_images_pending, Some(1));
    assert_eq!(dry.cms_term_assignments_pending, Some(2));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM posts")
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
        4
    );
    assert_eq!(
        import_cms(&source, &target, true).await.unwrap().inserted,
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, Option<u64>>("SELECT author_id FROM posts WHERE source_id='20'")
            .fetch_one(&target)
            .await
            .unwrap(),
        None
    );
    let audit: String = sqlx::query_scalar(
        "SELECT message FROM migration_error_logs WHERE error_code='CMS_SOURCE_AUTHOR_MISSING'",
    )
    .fetch_one(&target)
    .await
    .unwrap();
    assert!(audit.contains("Source author ID 1 absent"));
    let post: u64 = sqlx::query_scalar("SELECT id FROM posts WHERE source_id='10'")
        .fetch_one(&target)
        .await
        .unwrap();
    let page = sqlx::query("SELECT parent_id,status,slug,created_at,updated_at,published_at FROM posts WHERE source_id='20'")
        .fetch_one(&target)
        .await
        .unwrap();
    assert_eq!(page.get::<Option<u64>, _>("parent_id"), Some(post));
    assert_eq!(page.get::<String, _>("status"), "pending_review");
    assert_eq!(page.get::<String, _>("slug"), "wp-page-20");
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT post_name FROM wp_posts WHERE ID=20")
            .fetch_one(&target)
            .await
            .unwrap(),
        ""
    );
    let expected =
        chrono::NaiveDateTime::parse_from_str("2021-09-14 03:36:10", "%Y-%m-%d %H:%M:%S").unwrap();
    assert_eq!(
        page.get::<chrono::DateTime<chrono::Utc>, _>("created_at")
            .naive_utc(),
        expected
    );
    assert_eq!(
        page.get::<chrono::DateTime<chrono::Utc>, _>("updated_at")
            .naive_utc(),
        expected
    );
    assert_eq!(
        page.get::<Option<chrono::NaiveDateTime>, _>("published_at"),
        None
    );
    let image: Option<u64> = sqlx::query_scalar("SELECT featured_image_id FROM posts WHERE id=?")
        .bind(post)
        .fetch_one(&target)
        .await
        .unwrap();
    assert_eq!(image, Some(990));
    let content = sqlx::query("SELECT excerpt,body,content_hash,word_count,reading_time_seconds,created_by FROM contents WHERE relation_id=? AND entity_type='post'")
        .bind(post).fetch_one(&target).await.unwrap();
    assert_eq!(content.get::<String, _>("excerpt"), "Tóm tắt");
    assert_eq!(content.get::<String, _>("body"), "<p>Xin chào anh</p>");
    assert_eq!(content.get::<u32, _>("word_count"), 3);
    assert_eq!(content.get::<u32, _>("reading_time_seconds"), 1);
    assert_eq!(
        content.get::<String, _>("content_hash"),
        common::fingerprint(&("Tóm tắt", "<p>Xin chào anh</p>", "html")).unwrap()
    );
    assert_eq!(content.get::<Option<u64>, _>("created_by"), Some(70));
    let assignments: Vec<(u64, i32)> =
        sqlx::query_as("SELECT term_id,sort_order FROM term_assignments ORDER BY term_id")
            .fetch_all(&target)
            .await
            .unwrap();
    assert_eq!(assignments, vec![(110, 2), (120, 0)]);
    let repeat = import_cms(&source, &target, true).await.unwrap();
    assert_eq!((repeat.inserted, repeat.existing), (0, 2));
    assert_eq!(repeat.cms_term_assignments_inserted, Some(0));

    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_error_logs")
            .fetch_one(&target)
            .await
            .unwrap(),
        1
    );
    // A present source author must still have a migration mapping.
    sqlx::query("INSERT INTO wp_users VALUES (1)")
        .execute(&target)
        .await
        .unwrap();
    assert!(
        import_cms(&source, &target, false)
            .await
            .unwrap_err()
            .contains("missing users mapping for source ID 1")
    );
    sqlx::query("DELETE FROM wp_users WHERE ID=1")
        .execute(&target)
        .await
        .unwrap();

    // Incomplete historical state is simulated only in this disposable database.
    sqlx::raw_sql(
        "DELETE FROM migration_entity_maps WHERE source_entity_type='cms_details';
        UPDATE posts SET featured_image_id=NULL;
        DELETE FROM term_assignments;
        UPDATE contents SET content_hash=NULL,word_count=NULL,reading_time_seconds=NULL;",
    )
    .execute(&target)
    .await
    .unwrap();
    assert_eq!(
        import_cms(&source, &target, false)
            .await
            .unwrap()
            .cms_contents_pending,
        Some(2)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM contents WHERE content_hash IS NOT NULL"
        )
        .fetch_one(&target)
        .await
        .unwrap(),
        0
    );
    let repaired = import_cms(&source, &target, true).await.unwrap();
    assert_eq!((repaired.inserted, repaired.existing), (0, 2));
    assert_eq!(repaired.cms_term_assignments_inserted, Some(2));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM contents")
            .fetch_one(&target)
            .await
            .unwrap(),
        2
    );

    sqlx::query("UPDATE contents SET body='edited' WHERE relation_id=?")
        .bind(post)
        .execute(&target)
        .await
        .unwrap();
    assert!(
        import_cms(&source, &target, false)
            .await
            .unwrap_err()
            .contains("content differs")
    );
    assert!(import_cms(&source, &target, true).await.is_err());
    sqlx::query("UPDATE contents SET body='<p>Xin chào anh</p>' WHERE relation_id=?")
        .bind(post)
        .execute(&target)
        .await
        .unwrap();
    sqlx::query("UPDATE wp_postmeta SET meta_value='100'")
        .execute(&target)
        .await
        .unwrap();
    assert!(import_cms(&source, &target, false).await.is_err());
    sqlx::query("UPDATE wp_postmeta SET meta_value='99'")
        .execute(&target)
        .await
        .unwrap();

    // A conflict in the second page must roll back a prior repair for the first post.
    sqlx::query("DELETE FROM term_assignments WHERE term_id=110")
        .execute(&target)
        .await
        .unwrap();
    sqlx::query("UPDATE contents SET body='edited page' WHERE relation_id=(SELECT id FROM posts WHERE source_id='20')").execute(&target).await.unwrap();
    assert!(import_cms(&source, &target, true).await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM term_assignments WHERE term_id=110")
            .fetch_one(&target)
            .await
            .unwrap(),
        0
    );
    source.pool().close().await;
    target.close().await;
    sqlx::query(&format!("DROP DATABASE `{database}`"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}
