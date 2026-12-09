//! Atomic WordPress article/page import with author, parent and metadata reconciliation.
//! Import article/page WordPress nguyên tử, đối soát author, hierarchy và metadata.

use crate::{config::Settings, infrastructure::database::pool::create_pool};
use chrono::NaiveDateTime;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{
    Connection, MySqlPool,
    mysql::{MySqlConnectOptions, MySqlPoolOptions},
};
use std::{collections::HashMap, time::Duration};
use uuid::Uuid;

type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Serialize, Default)]
struct Report {
    posts_checked: u64,
    posts_inserted: u64,
    posts_existing: u64,
    metadata_checked: u64,
    metadata_inserted: u64,
    metadata_existing: u64,
    run_id: String,
}

#[derive(sqlx::FromRow)]
struct Post {
    id: u64,
    author: u64,
    parent: u64,
    post_type: String,
    status: String,
    title: String,
    slug: String,
    body: Option<String>,
    excerpt: Option<String>,
    comment_status: String,
    ping_status: String,
    password: String,
    guid: String,
    menu_order: i32,
    post_date: String,
    post_date_gmt: String,
    modified_gmt: String,
}

#[derive(sqlx::FromRow)]
struct Meta {
    id: u64,
    post_id: u64,
    key: Option<String>,
    value: Option<String>,
}

/// Import standard WordPress posts/pages using one source snapshot and one target transaction.
/// Nhập post/page chuẩn từ snapshot nguồn và một transaction đích duy nhất.
#[allow(clippy::too_many_arguments)]
pub async fn execute(
    host: String,
    port: u16,
    database: String,
    user: String,
    prefix: String,
    source_system: String,
    source_users: String,
    posts_table: String,
    postmeta_table: Option<String>,
    batch_size: u32,
    dry_run: bool,
    confirm: bool,
) -> Result<(), Error> {
    if dry_run == confirm {
        return Err("choose exactly one of --dry-run or --confirm".into());
    }
    for value in [&prefix, &source_users, &posts_table] {
        validate_identifier(value)?;
    }
    if let Some(value) = &postmeta_table {
        validate_identifier(value)?;
    }
    if !(1..=5000).contains(&batch_size) {
        return Err("batch-size must be between 1 and 5000".into());
    }
    let password = std::env::var("WP_PASSWORD")
        .or_else(|_| rpassword::prompt_password("WordPress database password: "))?;
    let options = MySqlConnectOptions::new()
        .host(&host)
        .port(port)
        .username(&user)
        .password(&password)
        .database(&database)
        .charset("utf8mb4");
    let source = MySqlPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await?;
    let settings = Settings::from_env()?;
    let target = create_pool(&settings.database).await?;
    let result = transfer(
        &source,
        &target,
        &source_system,
        &source_users,
        &posts_table,
        postmeta_table.as_deref(),
        batch_size,
        dry_run,
    )
    .await;
    source.close().await;
    target.close().await;
    let report = result?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    println!(
        "{}",
        if dry_run {
            "Validation completed; target writes rolled back."
        } else {
            "Article/page import reconciled and committed atomically."
        }
    );
    Ok(())
}

/// Validate an interpolated source table identifier.
/// Kiểm tra tên bảng nguồn trước khi nội suy vào SQL.
fn validate_identifier(value: &str) -> Result<(), Error> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(
            "table identifiers must contain only ASCII letters, digits and underscores".into(),
        );
    }
    Ok(())
}

/// Execute the import against a repeatable-read source snapshot and reconcile every row.
/// Chạy import trên snapshot repeatable-read và đối soát toàn bộ dòng nguồn.
async fn transfer(
    source: &MySqlPool,
    target: &MySqlPool,
    system: &str,
    users: &str,
    posts: &str,
    meta: Option<&str>,
    batch: u32,
    dry_run: bool,
) -> Result<Report, Error> {
    let mut src_conn = source.acquire().await?.detach();
    let mut dst_conn = target.acquire().await?.detach();
    for conn in [&mut src_conn, &mut dst_conn] {
        sqlx::query("SET SESSION time_zone='+00:00'")
            .execute(&mut *conn)
            .await?;
        sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *conn)
            .await?;
    }
    let source_db: String = sqlx::query_scalar("SELECT DATABASE()")
        .fetch_one(&mut src_conn)
        .await?;
    let target_db: String = sqlx::query_scalar("SELECT DATABASE()")
        .fetch_one(&mut dst_conn)
        .await?;
    if source_db == target_db {
        return Err("source and target database names must differ".into());
    }
    let lock = format!(
        "wp-content-import:{:x}",
        Sha256::digest(target_db.as_bytes())
    );
    let acquired: Option<i64> = sqlx::query_scalar("SELECT GET_LOCK(?, 0)")
        .bind(&lock)
        .fetch_one(&mut dst_conn)
        .await?;
    if acquired != Some(1) {
        return Err("another WordPress content import already holds the target lock".into());
    }
    let mut src = {
        sqlx::query("SET TRANSACTION READ ONLY")
            .execute(&mut src_conn)
            .await?;
        let mut tx = src_conn.begin().await?;
        let _: i64 = sqlx::query_scalar(&format!(
            "SELECT COUNT(*) FROM `{posts}` WHERE post_type IN ('post','page')"
        ))
        .fetch_one(&mut *tx)
        .await?;
        tx
    };
    let mut dst = dst_conn.begin().await?;
    for table in [
        "content_items",
        "content_metadata",
        "legacy_id_mappings",
        "wordpress_import_runs",
    ] {
        let engine: Option<String>=sqlx::query_scalar("SELECT ENGINE FROM information_schema.tables WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=?").bind(table).fetch_optional(&mut *dst).await?;
        if engine.as_deref() != Some("InnoDB") {
            return Err(format!(
                "target table {table} must exist with InnoDB; run webshop migrate first"
            )
            .into());
        }
    }
    let run_id = Uuid::new_v4().to_string();
    let mut report = Report {
        run_id: run_id.clone(),
        ..Default::default()
    };
    let fingerprint = format!(
        "{:x}",
        Sha256::digest(format!("{system}:{source_db}:{posts}").as_bytes())
    );
    sqlx::query("INSERT INTO wordpress_import_runs (id,source_system,source_database,source_identity,selection_json) VALUES (?,?,?,?,?)").bind(&run_id).bind(system).bind(&source_db).bind(&fingerprint).bind(format!("{{\"posts\":\"{posts}\",\"postmeta\":{:?}}}",meta)).execute(&mut *dst).await?;
    let expected_posts: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM `{posts}` WHERE post_type IN ('post','page')"
    ))
    .fetch_one(&mut *src)
    .await?;
    let mut mappings = HashMap::<u64, u64>::new();
    let mut cursor = 0u64;
    loop {
        let rows:Vec<Post>=sqlx::query_as(&format!("SELECT ID id,post_author author,post_parent parent,post_type,post_status status,post_title title,post_name slug,post_content body,post_excerpt excerpt,comment_status,ping_status,post_password password,guid,menu_order,CAST(post_date AS CHAR) post_date,CAST(post_date_gmt AS CHAR) post_date_gmt,CAST(post_modified_gmt AS CHAR) modified_gmt FROM `{posts}` WHERE ID>? AND post_type IN ('post','page') ORDER BY ID LIMIT {batch}")).bind(cursor).fetch_all(&mut *src).await?;
        if rows.is_empty() {
            break;
        }
        for p in rows {
            let typ = if p.post_type == "post" {
                "article"
            } else {
                "page"
            };
            let created = NaiveDateTime::parse_from_str(&p.post_date, "%Y-%m-%d %H:%M:%S")
                .map_err(|_| format!("invalid post date for source ID {}", p.id))?;
            let author:Option<u64>=sqlx::query_scalar("SELECT target_id FROM legacy_id_mappings WHERE source_system=? AND source_table=? AND source_id=? AND target_table='users'").bind(system).bind(users).bind(p.author.to_string()).fetch_optional(&mut *dst).await?;
            if p.author != 0 && author.is_none() {
                return Err(format!("unmapped author for source post {}", p.id).into());
            }
            let existing:Option<(u64,String)>=sqlx::query_as("SELECT target_id,CAST(source_fingerprint AS CHAR) FROM legacy_id_mappings WHERE source_system=? AND source_table=? AND source_id=? AND target_table='content_items' FOR UPDATE").bind(system).bind(posts).bind(p.id.to_string()).fetch_optional(&mut *dst).await?;
            let fp = format!(
                "{:x}",
                Sha256::digest(format!("{}:{}:{}:{}", p.id, p.title, p.slug, p.status).as_bytes())
            );
            let id = if let Some((id, old)) = existing {
                if old != fp {
                    return Err(format!("source post {} changed since import", p.id).into());
                }
                report.posts_existing += 1;
                id
            } else {
                let id=sqlx::query("INSERT INTO content_items (content_type,author_id,title,slug,content,excerpt,status,comment_status,ping_status,visibility_password,source_guid,menu_order,legacy_post_parent,legacy_status,published_at,created_at,updated_at,legacy_post_date,legacy_post_date_gmt,legacy_modified_gmt) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)").bind(typ).bind(author).bind(&p.title).bind(&p.slug).bind(&p.body).bind(&p.excerpt).bind(map_status(&p.status)).bind(&p.comment_status).bind(&p.ping_status).bind(&p.password).bind(&p.guid).bind(p.menu_order).bind(p.parent).bind(&p.status).bind(if p.status=="publish"{Some(created)}else{None}).bind(created).bind(created).bind(created).bind(NaiveDateTime::parse_from_str(&p.post_date_gmt,"%Y-%m-%d %H:%M:%S").ok()).bind(NaiveDateTime::parse_from_str(&p.modified_gmt,"%Y-%m-%d %H:%M:%S").ok()).execute(&mut *dst).await?.last_insert_id();
                sqlx::query("INSERT INTO legacy_id_mappings (source_system,source_table,source_id,target_table,target_id,source_fingerprint,import_run_id) VALUES (?,?,?,'content_items',?,?,?)").bind(system).bind(posts).bind(p.id.to_string()).bind(id).bind(fp).bind(&run_id).execute(&mut *dst).await?;
                report.posts_inserted += 1;
                id
            };
            mappings.insert(p.id, id);
            cursor = p.id;
            report.posts_checked += 1;
        }
    }
    if report.posts_checked != expected_posts as u64 {
        return Err("article/page source count reconciliation failed".into());
    }
    for (source, parent) in mappings.clone() {
        let parent_source: i64 =
            sqlx::query_scalar("SELECT legacy_post_parent FROM content_items WHERE id=?")
                .bind(parent)
                .fetch_one(&mut *dst)
                .await?;
        if parent_source > 0 {
            let Some(target_parent) = mappings.get(&(parent_source as u64)) else {
                return Err(format!(
                    "unmapped parent {} for source post {}",
                    parent_source, source
                )
                .into());
            };
            if *target_parent == parent {
                return Err(format!("parent cycle at source post {}", source).into());
            };
            sqlx::query("UPDATE content_items SET parent_id=? WHERE id=?")
                .bind(target_parent)
                .bind(parent)
                .execute(&mut *dst)
                .await?;
        }
    }
    if let Some(meta_table) = meta {
        let expected_meta: i64 = sqlx::query_scalar(&format!(
            "SELECT COUNT(*) FROM `{meta_table}` m INNER JOIN `{posts}` p ON p.ID=m.post_id AND p.post_type IN ('post','page')"
        ))
        .fetch_one(&mut *src)
        .await?;
        let mut c = 0u64;
        loop {
            let rows:Vec<Meta>=sqlx::query_as(&format!("SELECT m.meta_id id,m.post_id,m.meta_key `key`,m.meta_value `value` FROM `{meta_table}` m INNER JOIN `{posts}` p ON p.ID=m.post_id AND p.post_type IN ('post','page') WHERE m.meta_id>? ORDER BY m.meta_id LIMIT {batch}")).bind(c).fetch_all(&mut *src).await?;
            if rows.is_empty() {
                break;
            }
            for m in rows {
                let Some(content_id) = mappings.get(&m.post_id) else {
                    return Err(format!(
                        "metadata {} references excluded post {}",
                        m.id, m.post_id
                    )
                    .into());
                };
                let existing: Option<(u64, Option<String>, Option<String>)> = sqlx::query_as("SELECT content_id,meta_key,meta_value FROM content_metadata WHERE source_system=? AND source_table=? AND source_meta_id=? FOR UPDATE").bind(system).bind(meta_table).bind(m.id).fetch_optional(&mut *dst).await?;
                if let Some(existing) = existing {
                    if existing != (*content_id, m.key.clone(), m.value.clone()) {
                        return Err(format!("source metadata {} changed since import", m.id).into());
                    }
                    report.metadata_existing += 1;
                } else {
                    sqlx::query("INSERT INTO content_metadata (content_id,meta_key,meta_value,value_format,source_system,source_table,source_meta_id,import_run_id) VALUES (?,?,?,'raw',?,?,?,?)").bind(content_id).bind(&m.key).bind(&m.value).bind(system).bind(meta_table).bind(m.id).bind(&run_id).execute(&mut *dst).await?;
                    report.metadata_inserted += 1;
                }
                report.metadata_checked += 1;
                c = m.id;
            }
        }
        if report.metadata_checked != expected_meta as u64 {
            return Err("postmeta source count reconciliation failed".into());
        }
    }
    sqlx::query("UPDATE wordpress_import_runs SET user_count=?,metadata_count=? WHERE id=?")
        .bind(report.posts_checked)
        .bind(report.metadata_checked)
        .bind(&run_id)
        .execute(&mut *dst)
        .await?;
    src.rollback().await?;
    if dry_run {
        dst.rollback().await?
    } else {
        dst.commit().await?
    };
    Ok(report)
}

/// Map WordPress lifecycle statuses without collapsing non-published states into drafts.
/// Ánh xạ trạng thái WordPress mà không gộp mọi trạng thái thành draft.
fn map_status(status: &str) -> &str {
    match status {
        "publish" => "published",
        "future" => "scheduled",
        "pending" => "pending_review",
        "private" => "private",
        "trash" => "trashed",
        "draft" => "draft",
        "auto-draft" => "auto_draft",
        other => other,
    }
}
