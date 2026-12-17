//! Verify media record isolation, zero-write preflight and HTTP/local storage on disposable MariaDB.
//! An explicit nonstandard fixture port is mandatory; application dotenv files are never read.
use sqlx::{MySqlPool, mysql::MySqlConnectOptions};
use std::collections::BTreeMap;
use webshop::{
    infrastructure::database::migration::run_migrations,
    modules::migration::{
        importer::media::import_media,
        source::{WordPressSource, WordPressSourceConfig},
    },
};

/// Encode a tiny PNG as actual file bytes rather than trusting a filename or HTTP MIME header.
fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 3)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

/// Ensure bad attachments between valid ones do not rollback good records or create dangling mappings.
#[tokio::test]
#[ignore = "requires disposable MEDIA_TEST_PORT and mapping_test fixture account"]
async fn independent_records_download_and_rerun() {
    let port: u16 = std::env::var("MEDIA_TEST_PORT").unwrap().parse().unwrap();
    assert_ne!(port, 3306);
    let options = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("mapping_test")
        .password("mapping-test-only");
    let admin = MySqlPool::connect_with(options.clone().database("mysql"))
        .await
        .unwrap();
    let db = format!("media_test_{}", uuid::Uuid::new_v4().simple());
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
    sqlx::raw_sql("CREATE TABLE wp_users(ID BIGINT UNSIGNED PRIMARY KEY); INSERT INTO wp_users VALUES(7);
        CREATE TABLE wp_options(option_id BIGINT UNSIGNED PRIMARY KEY,option_name VARCHAR(191),option_value LONGTEXT); INSERT INTO wp_options VALUES(1,'gmt_offset','0');
        CREATE TABLE wp_posts(ID BIGINT UNSIGNED PRIMARY KEY,post_type VARCHAR(30),post_title TEXT,post_mime_type VARCHAR(150),guid TEXT,post_status VARCHAR(30),post_author BIGINT UNSIGNED,post_date_gmt DATETIME,post_modified_gmt DATETIME,post_date DATETIME,post_modified DATETIME);
        CREATE TABLE wp_postmeta(meta_id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,post_id BIGINT UNSIGNED,meta_key VARCHAR(255),meta_value LONGTEXT);
        INSERT INTO wp_posts VALUES
        (1,'attachment','First','image/png','http://127.0.0.1/1.png','inherit',0,'2025-01-01','2025-01-01','2025-01-01','2025-01-01'),
        (2,'attachment','Bad','image/png','http://127.0.0.1/2.png','inherit',0,'2025-01-01','2025-01-01','2025-01-01','2025-01-01'),
        (3,'attachment','Third','image/png','http://127.0.0.1/3.png','inherit',0,'2025-01-01','2025-01-01','2025-01-01','2025-01-01');
        INSERT INTO wp_postmeta(post_id,meta_key,meta_value) VALUES(1,'_wp_attached_file','1.png'),(2,'_wp_attached_file','../bad'),(3,'_wp_attached_file','3.png'),(999,'_wp_attached_file','orphan.png');")
        .execute(&target).await.unwrap();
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
    let root = tempfile::tempdir().unwrap();
    let uploads = root.path().join("uploads");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_port = listener.local_addr().unwrap().port();
    let bytes = png();
    let app = axum::Router::new().route(
        "/{name}",
        axum::routing::get(move || {
            let bytes = bytes.clone();
            async move { bytes }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    source.set_runtime(
        BTreeMap::from([
            ("WP_MEDIA_MODE".into(), "http".into()),
            ("UPLOADS_DIR".into(), "uploads".into()),
            ("WP_MEDIA_ALLOWED_HOSTS".into(), "127.0.0.1".into()),
            (
                "WP_UPLOADS_BASE_URL".into(),
                format!("http://127.0.0.1:{http_port}"),
            ),
        ]),
        root.path().to_path_buf(),
    );
    let preflight = import_media(&source, &target, false).await.unwrap();
    assert_eq!(preflight.checked, 3);
    assert_eq!(preflight.errors, 1);
    assert_eq!(preflight.media.as_ref().unwrap().planned, 2);
    assert!(!uploads.exists());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM media_files")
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
        0
    );
    let confirmed = import_media(&source, &target, true).await.unwrap();
    assert_eq!(confirmed.inserted, 2);
    assert_eq!(confirmed.errors, 1);
    assert!(!confirmed.media.as_ref().unwrap().complete);
    assert_eq!(confirmed.media.as_ref().unwrap().orphan_metadata, 1);
    let paths: Vec<(String, String, u64)> = sqlx::query_as(
        "SELECT storage_disk,storage_path,file_size FROM media_metadata ORDER BY id",
    )
    .fetch_all(&target)
    .await
    .unwrap();
    for (disk, path, size) in paths {
        assert_eq!(disk, "local");
        assert!(path.starts_with("media/"));
        assert_eq!(std::fs::metadata(uploads.join(path)).unwrap().len(), size);
    }
    // Rerun works while HTTP server is down: verified local files are reused.
    server.abort();
    let rerun = import_media(&source, &target, true).await.unwrap();
    assert_eq!(rerun.existing, 2);
    assert_eq!(rerun.inserted, 0);
    assert_eq!(rerun.media.unwrap().reused_local, 2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_entity_maps")
            .fetch_one(&target)
            .await
            .unwrap(),
        4
    );
    // Failure at metadata write rolls back the new file row and mapping, then the next attachment succeeds.
    sqlx::raw_sql("INSERT INTO wp_posts SELECT 4,post_type,'Fourth',post_mime_type,'http://127.0.0.1/4.png',post_status,post_author,post_date_gmt,post_modified_gmt,post_date,post_modified FROM wp_posts WHERE ID=1;
        INSERT INTO wp_posts SELECT 5,post_type,'Fifth',post_mime_type,'http://127.0.0.1/5.png',post_status,post_author,post_date_gmt,post_modified_gmt,post_date,post_modified FROM wp_posts WHERE ID=1;
        INSERT INTO wp_postmeta(post_id,meta_key,meta_value) VALUES(4,'_wp_attached_file','4.png'),(5,'_wp_attached_file','5.png');
        CREATE TRIGGER reject_fourth BEFORE INSERT ON media_metadata FOR EACH ROW BEGIN IF NEW.storage_path='4.png' THEN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT='fixture rejection'; END IF; END;")
        .execute(&target).await.unwrap();
    source.set_runtime(BTreeMap::new(), root.path().to_path_buf());
    let last = import_media(&source, &target, true).await.unwrap();
    assert_eq!(last.inserted, 1);
    assert_eq!(last.errors, 4);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM media_files WHERE source_id='4'")
            .fetch_one(&target)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM media_files WHERE source_id='5'")
            .fetch_one(&target)
            .await
            .unwrap(),
        1
    );
    source.pool().close().await;
    target.close().await;
    sqlx::query(&format!("DROP DATABASE `{db}`"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}
