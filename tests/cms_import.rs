//! Exercise per-entity CMS migration using real migrations on disposable MariaDB.
//! Kiểm thử CMS từng bài/quan hệ trên MariaDB tạm; không đọc dotenv ứng dụng.
use sqlx::{MySqlPool, Row, mysql::MySqlConnectOptions};
use std::collections::BTreeMap;
use webshop::{
    infrastructure::database::migration::run_migrations,
    modules::migration::{
        MigrationModule, MigrationOrchestrator,
        importer::common,
        source::{WordPressSource, WordPressSourceConfig},
    },
};

/// Count fixture rows in code-owned table names.
/// Đếm row trong bảng fixture do test chọn.
async fn count(pool: &MySqlPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Create source tables and import dependencies through typed mappings.
/// Tạo bảng nguồn và dependency fixture có mapping đúng kiểu.
async fn fixture(pool: &MySqlPool) {
    run_migrations(pool).await.unwrap();
    sqlx::raw_sql("CREATE TABLE wp_users(ID BIGINT UNSIGNED PRIMARY KEY); INSERT INTO wp_users VALUES(7),(8);
        CREATE TABLE wp_options(option_name VARCHAR(191),option_value LONGTEXT); INSERT INTO wp_options VALUES('gmt_offset','7'),('timezone_string','');
        CREATE TABLE wp_posts(ID BIGINT UNSIGNED PRIMARY KEY,post_type VARCHAR(30),post_author BIGINT UNSIGNED,post_parent BIGINT UNSIGNED,post_title TEXT,post_name TEXT,post_content LONGTEXT,post_excerpt LONGTEXT,post_status VARCHAR(30),post_password TEXT,post_date_gmt DATETIME,post_modified_gmt DATETIME,post_date DATETIME,post_modified DATETIME);
        CREATE TABLE wp_postmeta(meta_id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,post_id BIGINT UNSIGNED,meta_key VARCHAR(255),meta_value LONGTEXT);
        CREATE TABLE wp_terms(term_id BIGINT UNSIGNED PRIMARY KEY);
        CREATE TABLE wp_term_taxonomy(term_taxonomy_id BIGINT UNSIGNED PRIMARY KEY,term_id BIGINT UNSIGNED,taxonomy VARCHAR(100));
        CREATE TABLE wp_term_relationships(object_id BIGINT UNSIGNED,term_taxonomy_id BIGINT UNSIGNED,term_order BIGINT);
        INSERT INTO wp_posts(ID,post_type,post_author,post_parent,post_title,post_name,post_content,post_excerpt,post_status,post_password) VALUES
        (1,'post',7,0,'Article','café','<p>Xin chào anh</p><script>hidden</script>','Tóm tắt','publish',''),
        (2,'page',1,3,'Child','CAFE','<p>Page body</p>','','pending',''),
        (3,'page',8,0,'Parent','parent','parent body','','publish',''),
        (4,'page',0,999,'Missing parent','four','four','','draft',''),
        (5,'page',0,6,'Cycle five','five','five','','draft',''),
        (6,'page',0,5,'Cycle six','six','six','','draft',''),
        (7,'post',0,0,'Protected','protected','private body','','publish','private-password-fixture'),
        (8,'post',0,0,'','',NULL,NULL,'custom-status',''),
        (9,'post',0,0,'Fail content','nine','nine','','draft',''),
        (10,'post',0,0,'After failure','ten','ten','','draft',''),
        (11,'page',0,0,'Builder only','eleven','','','publish',''),
        (12,'e-landing-page',0,0,'Landing','landing','<h1>Landing body</h1>','','publish',''),
        (13,'revision',0,1,'Revision','revision','old','','inherit',''),
        (16,'post',0,0,'Conflicting image','sixteen','sixteen','','draft',''),
        (50,'attachment',0,0,'Image','image','','','inherit','');
        UPDATE wp_posts SET post_date_gmt='2025-01-01',post_modified_gmt='2025-01-02',post_date='2025-01-01 07:00:00',post_modified='2025-01-02 07:00:00' WHERE ID<>8;
        INSERT INTO wp_postmeta(post_id,meta_key,meta_value) VALUES(1,'_thumbnail_id','50'),(2,'_thumbnail_id','51'),(11,'_elementor_data','[{\"id\":\"fixture\"}]'),(16,'_thumbnail_id','50'),(16,'_thumbnail_id','51');
        INSERT INTO wp_terms VALUES(11),(12),(15),(16);
        INSERT INTO wp_term_taxonomy VALUES(101,11,'category'),(102,12,'post_tag'),(103,999,'category'),(104,15,'pa_size'),(105,16,'category');
        INSERT INTO wp_term_relationships VALUES(1,101,2),(1,102,0),(1,103,0),(1,104,0),(1,105,1),(1,105,2),(2,101,0),(12,101,0),(999,101,0);
        CREATE TRIGGER fail_content BEFORE INSERT ON contents FOR EACH ROW BEGIN IF NEW.body='nine' THEN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT='fixture failure'; END IF; END;")
        .execute(pool).await.unwrap();
}

/// Verify isolated core/link failures, nullable values, pending backfills, provenance and reruns.
/// Kiểm tra lỗi từng bài/link, NULL, backfill, provenance và chạy lại không nhân bản.
#[tokio::test]
#[ignore = "requires disposable CMS_TEST_PORT with mapping_test fixture account"]
async fn cms_records_and_relations() {
    let port: u16 = std::env::var("CMS_TEST_PORT").unwrap().parse().unwrap();
    assert_ne!(port, 3306);
    let opts = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("mapping_test")
        .password("mapping-test-only");
    let admin = MySqlPool::connect_with(opts.clone().database("mysql"))
        .await
        .unwrap();
    let db = format!("cms_test_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE DATABASE `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&admin)
    .await
    .unwrap();
    let target = MySqlPool::connect_with(opts.database(&db)).await.unwrap();
    fixture(&target).await;
    let mut source = WordPressSource::connect(WordPressSourceConfig {
        host: "127.0.0.1".into(),
        port,
        database: db.clone(),
        user: "mapping_test".into(),
        password: "mapping-test-only".into(),
        prefix: "wp_".into(),
    })
    .await
    .unwrap();
    source.set_runtime(
        BTreeMap::from([("WP_CMS_LANDING_POST_TYPES".into(), "e-landing-page".into())]),
        std::env::temp_dir(),
    );
    let mut tx = target.begin().await.unwrap();
    sqlx::query("INSERT INTO users(id,username,email,password_hash) VALUES(70,'author','author@example.test','fixture')").execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO terms(id,term_type,name,slug,source_system,source_id,source_taxonomy) VALUES(110,'category','Category','category',?,'11','category')").bind(source.identity()).execute(&mut *tx).await.unwrap();
    for (namespace, sid, table, id) in [
        ("users", 7, "users", 70),
        ("term_taxonomy", 101, "terms", 110),
    ] {
        common::save(
            &mut tx,
            source.identity(),
            namespace,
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
    let orchestrator = MigrationOrchestrator::new(target.clone());
    let dry = orchestrator
        .run(&source, MigrationModule::Cms, false)
        .await
        .unwrap();
    let d = dry.cms.unwrap();
    assert_eq!(d.checked, 13);
    assert_eq!(d.planned, 12);
    assert_eq!(d.copied, 1);
    assert_eq!(d.parents_invalid, 3);
    assert_eq!(d.authors_pending, 1);
    assert_eq!(d.images_pending, 1);
    assert_eq!(d.term_links_planned, 3);
    assert_eq!(d.term_links_pending, 1);
    assert_eq!(d.term_links_invalid, 2);
    assert_eq!(d.orphan_relationships, 1);
    assert_eq!(d.builder_only, 1);
    assert_eq!(count(&target, "posts").await, 0);
    assert_eq!(count(&target, "contents").await, 0);
    assert_eq!(count(&target, "term_assignments").await, 0);
    assert_eq!(count(&target, "migration_entity_maps").await, 2);
    let imported = orchestrator
        .run(&source, MigrationModule::Cms, true)
        .await
        .unwrap();
    assert_eq!(imported.inserted, 11);
    let detail = imported.cms.unwrap();
    assert_eq!(detail.deferred, 2);
    assert_eq!(detail.term_links_inserted, 3);
    assert!(!detail.complete);
    assert_eq!(count(&target, "posts").await, 11);
    assert_eq!(count(&target, "contents").await, 11);
    assert_eq!(count(&target, "term_assignments").await, 3);
    let child=sqlx::query("SELECT p.slug,parent.source_id AS parent_source FROM posts p LEFT JOIN posts parent ON parent.id=p.parent_id WHERE p.source_id='2'").fetch_one(&target).await.unwrap();
    assert_eq!(child.get::<String, _>("slug"), "wp-page-2");
    assert_eq!(child.get::<String, _>("parent_source"), "3");
    let nulls:(Option<String>,Option<String>,String,u32,Option<u64>)=sqlx::query_as("SELECT c.body,c.excerpt,p.visibility,c.word_count,c.created_by FROM contents c JOIN posts p ON p.id=c.relation_id WHERE p.source_id='8'").fetch_one(&target).await.unwrap();
    assert_eq!(nulls, (None, None, "private".into(), 0, None));
    let created_by:Option<u64>=sqlx::query_scalar("SELECT c.created_by FROM contents c JOIN posts p ON p.id=c.relation_id WHERE p.source_id='1'").fetch_one(&target).await.unwrap();
    assert_eq!(created_by, Some(70));
    let failed:i64=sqlx::query_scalar("SELECT COUNT(*) FROM migration_entity_maps WHERE source_entity_type='posts' AND source_entity_id='9'").fetch_one(&target).await.unwrap();
    assert_eq!(failed, 0);
    assert!(
        detail
            .issues
            .iter()
            .any(|i| i.source_id == 9 && i.code == "core_deferred")
    );
    let maps = count(&target, "migration_entity_maps").await;
    let again = orchestrator
        .run(&source, MigrationModule::Cms, true)
        .await
        .unwrap();
    assert_eq!(again.inserted, 0);
    assert_eq!(again.existing, 11);
    assert_eq!(count(&target, "migration_entity_maps").await, maps);
    // Add genuine dependency mappings and keep one term insert failing: other links and cores must succeed.
    let mut tx = target.begin().await.unwrap();
    sqlx::query("INSERT INTO users(id,username,email,password_hash) VALUES(80,'late-author','late@example.test','fixture')").execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO media_files(id,file_name,source_system,source_id) VALUES(500,'fixture.png',?,'50')").bind(source.identity()).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO terms(id,term_type,name,slug,source_system,source_id,source_taxonomy) VALUES(120,'tag','Tag','tag',?,'12','post_tag')").bind(source.identity()).execute(&mut *tx).await.unwrap();
    for (namespace, sid, table, id) in [
        ("users", 8, "users", 80),
        ("attachments", 50, "media_files", 500),
        ("term_taxonomy", 102, "terms", 120),
    ] {
        common::save(
            &mut tx,
            source.identity(),
            namespace,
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
    sqlx::raw_sql("DROP TRIGGER fail_content; CREATE TRIGGER reject_tag BEFORE INSERT ON term_assignments FOR EACH ROW BEGIN IF NEW.term_id=120 THEN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT='fixture link failure'; END IF; END;").execute(&target).await.unwrap();
    let repaired = orchestrator
        .run(&source, MigrationModule::Cms, true)
        .await
        .unwrap();
    assert_eq!(repaired.inserted, 1);
    assert_eq!(repaired.cms.as_ref().unwrap().authors_pending, 0);
    assert_eq!(repaired.cms.as_ref().unwrap().images_pending, 0);
    assert_eq!(repaired.cms.as_ref().unwrap().term_links_pending, 1);
    let author: Option<u64> = sqlx::query_scalar("SELECT author_id FROM posts WHERE source_id='3'")
        .fetch_one(&target)
        .await
        .unwrap();
    assert_eq!(author, Some(80));
    let historical:Option<u64>=sqlx::query_scalar("SELECT c.created_by FROM contents c JOIN posts p ON p.id=c.relation_id WHERE p.source_id='3'").fetch_one(&target).await.unwrap();
    assert_eq!(historical, None);
    sqlx::query("DROP TRIGGER reject_tag")
        .execute(&target)
        .await
        .unwrap();
    let linked = orchestrator
        .run(&source, MigrationModule::Cms, true)
        .await
        .unwrap();
    assert_eq!(linked.cms.unwrap().term_links_inserted, 1);
    assert_eq!(count(&target, "term_assignments").await, 4);
    // Destination/source edits are reported per row. No overwrite and no new copy on rerun.
    sqlx::query("UPDATE contents c JOIN posts p ON p.id=c.relation_id SET c.body='edited' WHERE p.source_id='10'").execute(&target).await.unwrap();
    sqlx::query(
        "UPDATE term_assignments SET sort_order=99 WHERE term_id=110 AND source_object_id='2'",
    )
    .execute(&target)
    .await
    .unwrap();
    sqlx::query("UPDATE wp_posts SET post_title='source changed' WHERE ID=1")
        .execute(&target)
        .await
        .unwrap();
    let changed = orchestrator
        .run(&source, MigrationModule::Cms, true)
        .await
        .unwrap();
    let issues = changed.cms.unwrap().issues;
    assert!(
        issues
            .iter()
            .any(|i| i.source_id == 10 && i.phase == "core")
    );
    assert!(issues.iter().any(|i| i.source_id == 1 && i.phase == "core"));
    assert!(
        issues
            .iter()
            .any(|i| i.source_id == 2 && i.phase == "term_assignments")
    );
    assert_eq!(count(&target, "posts").await, 12);
    assert_eq!(count(&target, "contents").await, 12);
    // Removing new auxiliary maps models a legacy canonical row; preflight cannot repair maps.
    sqlx::query("DELETE FROM migration_entity_maps WHERE source_entity_id='8' AND source_entity_type NOT IN ('posts')").execute(&target).await.unwrap();
    let maps = count(&target, "migration_entity_maps").await;
    orchestrator
        .run(&source, MigrationModule::Cms, false)
        .await
        .unwrap();
    assert_eq!(count(&target, "migration_entity_maps").await, maps);
    let legacy = orchestrator
        .run(&source, MigrationModule::Cms, true)
        .await
        .unwrap();
    assert!(
        !legacy
            .cms
            .unwrap()
            .issues
            .iter()
            .any(|i| i.source_id == 8 && i.code == "core_deferred")
    );
    assert_eq!(count(&target, "posts").await, 12);
    source.pool().close().await;
    target.close().await;
    sqlx::query(&format!("DROP DATABASE `{db}`"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}
