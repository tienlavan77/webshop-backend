//! Verify isolated terms import and relation backfill against disposable MariaDB.
//! An explicit fixture port is required; no application environment or live database is read.
use sqlx::{MySqlPool, mysql::MySqlConnectOptions};
use webshop::{
    infrastructure::database::migration::run_migrations,
    modules::migration::{
        MigrationModule, MigrationOrchestrator,
        importer::common,
        source::{WordPressSource, WordPressSourceConfig},
    },
};

/// Count rows only in fixture tables selected by the test code.
async fn count(pool: &MySqlPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Exercise collation copies, source verification, record rollback, reruns and relation ownership.
#[tokio::test]
#[ignore = "requires disposable TERMS_TEST_PORT and mapping_test fixture account"]
async fn independent_terms_and_relations() {
    let port: u16 = std::env::var("TERMS_TEST_PORT").unwrap().parse().unwrap();
    assert_ne!(port, 3306);
    let options = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("mapping_test")
        .password("mapping-test-only");
    let admin = MySqlPool::connect_with(options.clone().database("mysql"))
        .await
        .unwrap();
    let db = format!("terms_test_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE DATABASE `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&admin)
    .await
    .unwrap();
    let target = MySqlPool::connect_with(options.database(&db))
        .await
        .unwrap();
    run_migrations(&target).await.unwrap();
    // No term_relationships table: definitions must not depend on object assignments.
    sqlx::raw_sql("CREATE TABLE wp_terms(term_id BIGINT UNSIGNED PRIMARY KEY,name VARCHAR(255),slug VARCHAR(255));
        CREATE TABLE wp_term_taxonomy(term_taxonomy_id BIGINT UNSIGNED PRIMARY KEY,term_id BIGINT UNSIGNED,taxonomy VARCHAR(100),description LONGTEXT,parent BIGINT UNSIGNED);
        CREATE TABLE wp_termmeta(meta_id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,term_id BIGINT UNSIGNED,meta_key VARCHAR(255),meta_value LONGTEXT);
        CREATE TABLE wp_posts(ID BIGINT UNSIGNED PRIMARY KEY,post_type VARCHAR(30));
        INSERT INTO wp_terms VALUES(1,'Child','café'),(2,'Parent','CAFE'),(3,'',''),(4,'Orphan parent','four'),(5,'Cycle five','five'),(6,'Cycle six','six'),(7,'Invalid image','seven'),(8,'Missing attachment','eight'),(9,'Failure','nine'),(10,'After failure','ten'),(11,'Attribute','attribute'),(12,'No taxonomy','twelve'),(13,'Ambiguous image','thirteen');
        INSERT INTO wp_term_taxonomy VALUES(101,1,'category','Description',2),(102,2,'category','',0),(103,3,'category','',0),(104,4,'category','',999),(105,5,'category','',6),(106,6,'category','',5),(107,7,'category','',0),(108,8,'category','',0),(109,9,'category','',0),(110,10,'category','',0),(111,11,'pa_size','',0),(113,13,'category','',0),(201,1,'post_tag','',2),(300,999,'category','',0);
        INSERT INTO wp_posts VALUES(50,'attachment');
        INSERT INTO wp_termmeta(term_id,meta_key,meta_value) VALUES(1,'thumbnail_id','50'),(7,'thumbnail_id','oops'),(8,'thumbnail_id','51'),(13,'thumbnail_id','50'),(13,'thumbnail_id','51'),(999,'custom','orphan');
        CREATE TRIGGER reject_nine BEFORE INSERT ON terms FOR EACH ROW BEGIN IF NEW.source_id='9' THEN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT='fixture rejection'; END IF; END;")
        .execute(&target).await.unwrap();
    let source = WordPressSource::connect(WordPressSourceConfig {
        host: "127.0.0.1".into(),
        port,
        database: db.clone(),
        user: "mapping_test".into(),
        password: "mapping-test-only".into(),
        prefix: "wp_".into(),
    })
    .await
    .unwrap();
    let orchestrator = MigrationOrchestrator::new(target.clone());
    let preflight = orchestrator
        .run(&source, MigrationModule::Taxonomy, false)
        .await
        .unwrap();
    let detail = preflight.terms.as_ref().unwrap();
    assert_eq!(detail.planned, 12);
    assert_eq!(detail.copied, 1);
    assert_eq!(detail.defaulted, 2);
    assert_eq!(detail.parent_invalid, 4);
    assert_eq!(detail.image_pending, 2);
    assert_eq!(detail.orphan_taxonomies, 1);
    assert_eq!(detail.orphan_terms, 1);
    assert_eq!(detail.orphan_meta, 1);
    assert_eq!(detail.unsupported_taxonomies.get("pa_size"), Some(&1));
    assert_eq!(count(&target, "terms").await, 0);
    assert_eq!(count(&target, "migration_entity_maps").await, 0);
    let imported = orchestrator
        .run(&source, MigrationModule::Taxonomy, true)
        .await
        .unwrap();
    assert_eq!(imported.inserted, 11);
    assert!(!imported.terms.as_ref().unwrap().complete);
    assert!(
        imported
            .terms
            .as_ref()
            .unwrap()
            .issues
            .iter()
            .any(|i| i.taxonomy_id == 109 && i.code == "core_deferred")
    );
    assert_eq!(count(&target, "term_assignments").await, 0);
    let parent: Option<String> = sqlx::query_scalar("SELECT p.source_id FROM terms t LEFT JOIN terms p ON p.id=t.parent_id WHERE t.source_id='1' AND t.source_taxonomy='category'")
        .fetch_one(&target).await.unwrap();
    assert_eq!(parent.as_deref(), Some("2"));
    let null_parents: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM terms WHERE source_id IN ('4','5','6') AND parent_id IS NULL",
    )
    .fetch_one(&target)
    .await
    .unwrap();
    assert_eq!(null_parents, 3);
    let copies: String = sqlx::query_scalar("SELECT slug FROM terms WHERE source_id='2'")
        .fetch_one(&target)
        .await
        .unwrap();
    assert_eq!(copies, "wp-term-102");
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_entity_maps WHERE source_entity_type='term_taxonomy' AND source_entity_id='109'").fetch_one(&target).await.unwrap(), 0);
    let maps = count(&target, "migration_entity_maps").await;
    let rerun = orchestrator
        .run(&source, MigrationModule::Taxonomy, true)
        .await
        .unwrap();
    assert_eq!(rerun.inserted, 0);
    assert_eq!(rerun.existing, 11);
    assert_eq!(count(&target, "migration_entity_maps").await, maps);
    // A real media mapping unlocks backfill without creating another term core row.
    let mut tx = target.begin().await.unwrap();
    let media_id = sqlx::query(
        "INSERT INTO media_files(file_name,source_system,source_id) VALUES('fixture.png',?,'50')",
    )
    .bind(source.identity())
    .execute(&mut *tx)
    .await
    .unwrap()
    .last_insert_id();
    common::save(
        &mut tx,
        source.identity(),
        "attachments",
        50,
        "media_files",
        media_id,
        "fixture",
        "fixture",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    sqlx::query("DROP TRIGGER reject_nine")
        .execute(&target)
        .await
        .unwrap();
    let repaired = orchestrator
        .run(&source, MigrationModule::Taxonomy, true)
        .await
        .unwrap();
    assert_eq!(repaired.inserted, 1);
    assert_eq!(repaired.terms.as_ref().unwrap().image_linked, 2); // shared term's category and tag
    assert_eq!(repaired.terms.as_ref().unwrap().image_pending, 0);
    assert_eq!(count(&target, "terms").await, 12);
    // A target edit is reported and preserved. Other definitions still reconcile.
    sqlx::query("UPDATE terms SET name='Local edit' WHERE source_id='10'")
        .execute(&target)
        .await
        .unwrap();
    let changed = orchestrator
        .run(&source, MigrationModule::Taxonomy, true)
        .await
        .unwrap();
    assert!(
        changed
            .terms
            .as_ref()
            .unwrap()
            .issues
            .iter()
            .any(|i| i.taxonomy_id == 110 && i.code == "core_deferred")
    );
    assert_eq!(count(&target, "terms").await, 12);
    // Old canonical mappings are accepted, with destination tracking added on confirm only.
    sqlx::query("DELETE FROM migration_entity_maps WHERE source_system=? AND source_entity_type='term_destination_v1' AND source_entity_id='103'").bind(source.identity()).execute(&target).await.unwrap();
    let before = count(&target, "migration_entity_maps").await;
    orchestrator
        .run(&source, MigrationModule::Taxonomy, false)
        .await
        .unwrap();
    assert_eq!(count(&target, "migration_entity_maps").await, before);
    orchestrator
        .run(&source, MigrationModule::Taxonomy, true)
        .await
        .unwrap();
    assert_eq!(count(&target, "migration_entity_maps").await, before + 1);
    assert_eq!(count(&target, "term_assignments").await, 0);
    source.pool().close().await;
    target.close().await;
    sqlx::query(&format!("DROP DATABASE `{db}`"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}
