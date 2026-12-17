//! Mapping primitives and redacted errors shared by entity importers.
//! Primitive mapping và lỗi đã che dữ liệu dùng chung giữa importer.
use super::super::policy;
use sha2::{Digest, Sha256};
use sqlx::MySqlConnection;

/// Verify that a mapped ID still belongs to an allowlisted target table.
/// Table names are code constants; callers cannot interpolate arbitrary SQL identifiers.
pub async fn verify_target(conn: &mut MySqlConnection, table: &str, id: u64) -> Result<(), String> {
    if !matches!(
        table,
        "users"
            | "roles"
            | "user_profiles"
            | "user_addresses"
            | "media_files"
            | "media_metadata"
            | "terms"
            | "posts"
            | "contents"
            | "products"
            | "product_variants"
            | "product_meta"
            | "product_attributes"
            | "product_attribute_assignments"
            | "product_images"
            | "orders"
            | "order_items"
            | "order_addresses"
            | "order_adjustments"
            | "order_coupons"
            | "order_notes"
            | "payments"
            | "shipments"
            | "refunds"
            | "refund_items"
            | "comments"
            | "comment_metadata"
            | "content_seo"
            | "coupons"
    ) {
        return Err("mapping target table is not registered".into());
    }
    let key = if table == "user_profiles" {
        "user_id"
    } else {
        "id"
    };
    let found: Option<u64> = sqlx::query_scalar(&format!(
        "SELECT `{key}` FROM `{table}` WHERE `{key}`=? FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_error)?;
    if found != Some(id) || id == 0 {
        return Err(format!(
            "[dangling_target] mapped {table} target ID {id} is missing; mapping was preserved"
        ));
    }
    Ok(())
}

/// Fingerprint a serialized record with unambiguous field boundaries.
/// Tính fingerprint bản ghi có ranh giới trường rõ ràng.
pub fn fingerprint(value: &impl serde::Serialize) -> Result<String, String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).map_err(|_| "record serialization failed")?)
    ))
}

/// Redact SQL diagnostics that might contain passwords, email or content.
/// Che chẩn đoán SQL có thể chứa mật khẩu, email hoặc nội dung.
pub fn db_error(error: sqlx::Error) -> String {
    match error {
        sqlx::Error::Database(e) => format!(
            "database rejected operation (code {})",
            e.code().as_deref().unwrap_or("unknown")
        ),
        sqlx::Error::RowNotFound => "required target record is missing".into(),
        sqlx::Error::ColumnDecode { index, .. } => format!("column decode failed: {index}"),
        _ => "database connection or query failed".into(),
    }
}

/// Resolve a typed mapping without ever assuming source IDs equal target IDs.
/// Tra mapping có kiểu, không giả định source ID bằng target ID.
pub async fn resolve(
    conn: &mut MySqlConnection,
    source: &str,
    kind: &str,
    id: u64,
    target: &str,
) -> Result<u64, String> {
    let found: Option<(u64, String)> = sqlx::query_as("SELECT target_entity_id,target_entity_type FROM migration_entity_maps WHERE source_system=? AND source_entity_type=? AND source_entity_id=?")
        .bind(source).bind(kind).bind(id.to_string()).fetch_optional(&mut *conn).await.map_err(db_error)?;
    match found {
        Some((target_id, table)) if table == target => {
            verify_target(conn, target, target_id).await?;
            Ok(target_id)
        }
        Some(_) => Err(format!(
            "[mapping_conflict] {kind} source ID {id}: target type differs from {target}"
        )),
        None => Err(policy::blocked_dependency(kind, id)),
    }
}

/// Reconcile a previously imported fingerprint and mapping target type.
/// Đối soát fingerprint và kiểu đích của bản ghi đã import.
pub async fn existing(
    conn: &mut MySqlConnection,
    source: &str,
    kind: &str,
    id: u64,
    target: &str,
    hash: &str,
) -> Result<Option<u64>, String> {
    let found: Option<(u64,String,String)> = sqlx::query_as("SELECT target_entity_id,target_entity_type,source_fingerprint FROM migration_entity_maps WHERE source_system=? AND source_entity_type=? AND source_entity_id=? FOR UPDATE")
        .bind(source).bind(kind).bind(id.to_string()).fetch_optional(&mut *conn).await.map_err(db_error)?;
    match found {
        Some((target_id, ty, old)) if ty == target && old == hash => {
            verify_target(conn, target, target_id).await?;
            Ok(Some(target_id))
        }
        Some(_) => Err(format!(
            "source changed or mapping conflicts: {kind} source ID {id}"
        )),
        None => Ok(None),
    }
}

/// Insert an immutable entity mapping in the same transaction as the target row.
/// Ghi mapping bất biến cùng transaction với dòng đích.
#[allow(clippy::too_many_arguments)]
pub async fn save(
    conn: &mut MySqlConnection,
    source: &str,
    kind: &str,
    id: u64,
    target: &str,
    target_id: u64,
    hash: &str,
    run: &str,
) -> Result<(), String> {
    verify_target(conn, target, target_id).await?;
    sqlx::query("INSERT INTO migration_entity_maps (source_system,source_entity_type,source_entity_id,target_entity_type,target_entity_id,source_fingerprint,run_id) VALUES (?,?,?,?,?,?,?)")
        .bind(source).bind(kind).bind(id.to_string()).bind(target).bind(target_id).bind(hash).bind(run).execute(conn).await.map_err(db_error)?;
    Ok(())
}
