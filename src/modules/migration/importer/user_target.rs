//! Reconcile imported user profiles and addresses through immutable source mappings.
//! Missing values never overwrite target data; ambiguous legacy addresses and target edits are conflicts.

use super::{
    common,
    user_source::{self, Fields},
};
use sqlx::{MySqlConnection, Row, mysql::MySqlRow};

const PROFILE_FIELDS: &[&str] = &[
    "first_name",
    "last_name",
    "full_name",
    "phone",
    "company_name",
    "company_industry",
    "tax_number",
    "salutation",
    "website",
    "bio",
    "locale",
    "nickname",
    "user_nicename",
];
const ADDRESS_FIELDS: &[&str] = &[
    "first_name",
    "last_name",
    "recipient_name",
    "company_name",
    "email",
    "phone",
    "fax",
    "address_line",
    "address_line_2",
    "city",
    "province",
    "country_code",
    "postal_code",
];

/// Keep stable per-address-kind namespaces without accepting user-controlled SQL identifiers.
fn address_namespace(kind: &str) -> Result<&'static str, String> {
    match kind {
        "billing" => Ok("user_address_billing_v1"),
        "shipping" => Ok("user_address_shipping_v1"),
        _ => Err("unregistered user address kind".into()),
    }
}

/// A previously mapped address disappearing from the source is a change, not an empty backfill.
pub async fn absent_address(
    conn: &mut MySqlConnection,
    source: &str,
    source_id: u64,
    kind: &str,
) -> Result<(), String> {
    let mapped: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM migration_entity_maps WHERE source_system=? AND source_entity_type=? AND source_entity_id=?)")
        .bind(source).bind(address_namespace(kind)?).bind(source_id.to_string()).fetch_one(conn).await.map_err(common::db_error)?;
    if mapped {
        return Err(format!(
            "user source ID {source_id}: source changed; mapped {kind} address is now absent; target data preserved"
        ));
    }
    Ok(())
}

/// Validate each importer-owned field and update only an absent value on first backfill.
#[allow(clippy::too_many_arguments)]
async fn apply_fields(
    conn: &mut MySqlConnection,
    table: &str,
    key: &str,
    id: u64,
    current: Option<&MySqlRow>,
    fields: &Fields,
    allowed: &[&str],
    tracked: bool,
    confirm: bool,
) -> Result<(), String> {
    for column in allowed {
        let incoming = fields.get(column).and_then(|v| v.as_deref());
        let old = current
            .map(|row| row.try_get::<Option<String>, _>(*column))
            .transpose()
            .map_err(common::db_error)?
            .flatten();
        let update = user_source::merge(old.as_deref(), incoming, tracked)
            .map_err(|error| format!("{table}.{column}: {error}; target data preserved"))?;
        if update && confirm {
            // Every interpolated identifier is selected from the constants in this module.
            sqlx::query(&format!(
                "UPDATE `{table}` SET `{column}`=? WHERE `{key}`=?"
            ))
            .bind(incoming)
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(common::db_error)?;
        }
    }
    Ok(())
}

/// Preserve legacy profile fingerprints and backfill only compatible fields for the mapped owner.
#[allow(clippy::too_many_arguments)]
pub async fn profile(
    conn: &mut MySqlConnection,
    source: &str,
    source_id: u64,
    uid: u64,
    fields: &Fields,
    confirm: bool,
    run: &str,
) -> Result<(), String> {
    let hash = common::fingerprint(fields)?;
    let tracked = common::existing(
        conn,
        source,
        "user_profile_v2",
        source_id,
        "user_profiles",
        &hash,
    )
    .await?;
    if tracked.is_some_and(|id| id != uid) {
        return Err(format!(
            "user source ID {source_id}: profile mapping owner conflict"
        ));
    }
    let current = if uid == 0 {
        None
    } else {
        sqlx::query("SELECT * FROM user_profiles WHERE user_id=? FOR UPDATE")
            .bind(uid)
            .fetch_optional(&mut *conn)
            .await
            .map_err(common::db_error)?
    };
    if current.is_none() && confirm {
        sqlx::query("INSERT INTO user_profiles(user_id) VALUES (?)")
            .bind(uid)
            .execute(&mut *conn)
            .await
            .map_err(common::db_error)?;
    }
    apply_fields(
        conn,
        "user_profiles",
        "user_id",
        uid,
        current.as_ref(),
        fields,
        PROFILE_FIELDS,
        tracked.is_some(),
        confirm,
    )
    .await?;
    if confirm && tracked.is_none() {
        common::save(
            conn,
            source,
            "user_profile_v2",
            source_id,
            "user_profiles",
            uid,
            &hash,
            run,
        )
        .await?;
    }
    Ok(())
}

/// Track billing/shipping by stable source keys; never choose one arbitrary address from duplicates.
#[allow(clippy::too_many_arguments)]
pub async fn address(
    conn: &mut MySqlConnection,
    source: &str,
    source_id: u64,
    uid: u64,
    kind: &str,
    fields: &Fields,
    confirm: bool,
    run: &str,
) -> Result<(), String> {
    let namespace = address_namespace(kind)?;
    let hash = common::fingerprint(&user_source::InputFingerprint {
        user_id: source_id,
        kind,
        fields,
    })?;
    let tracked =
        common::existing(conn, source, namespace, source_id, "user_addresses", &hash).await?;
    let current = if let Some(id) = tracked {
        let row = sqlx::query("SELECT * FROM user_addresses WHERE id=? FOR UPDATE")
            .bind(id)
            .fetch_one(&mut *conn)
            .await
            .map_err(common::db_error)?;
        if uid == 0
            || row.try_get::<u64, _>("user_id").map_err(common::db_error)? != uid
            || row
                .try_get::<String, _>("address_type")
                .map_err(common::db_error)?
                != kind
        {
            return Err(format!(
                "user source ID {source_id}: {kind} address mapping owner conflict"
            ));
        }
        Some(row)
    } else if uid == 0 {
        None
    } else {
        let mut rows = sqlx::query("SELECT * FROM user_addresses WHERE user_id=? AND address_type=? ORDER BY id LIMIT 2 FOR UPDATE")
            .bind(uid).bind(kind).fetch_all(&mut *conn).await.map_err(common::db_error)?;
        if rows.len() > 1 {
            return Err(format!(
                "user source ID {source_id}: ambiguous legacy {kind} addresses; no row selected or changed"
            ));
        }
        rows.pop()
    };
    let id = if let Some(row) = &current {
        row.try_get::<u64, _>("id").map_err(common::db_error)?
    } else if confirm {
        sqlx::query("INSERT INTO user_addresses(user_id,address_type,is_default) VALUES (?,?,?)")
            .bind(uid)
            .bind(kind)
            .bind(kind == "billing")
            .execute(&mut *conn)
            .await
            .map_err(common::db_error)?
            .last_insert_id()
    } else {
        0
    };
    apply_fields(
        conn,
        "user_addresses",
        "id",
        id,
        current.as_ref(),
        fields,
        ADDRESS_FIELDS,
        tracked.is_some(),
        confirm,
    )
    .await?;
    if confirm && tracked.is_none() {
        common::save(
            conn,
            source,
            namespace,
            source_id,
            "user_addresses",
            id,
            &hash,
            run,
        )
        .await?;
    }
    Ok(())
}
