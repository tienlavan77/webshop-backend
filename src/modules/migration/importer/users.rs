//! Complete WordPress users/customer import with profile, address and RBAC mappings.
//! Import đầy đủ user/customer với profile, address và RBAC.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common, user_source,
};
use sqlx::MySqlPool;

/// Import identities and all approved profile/address fields atomically.
pub async fn import_users(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let (users, audit) = user_source::load(source).await?;
    let run_id = uuid::Uuid::new_v4().to_string();
    let mut report = MigrationReport {
        run_id: run_id.clone(),
        module: "users".into(),
        checked: users.len() as u64,
        ..Default::default()
    };
    let mut tx = target.begin().await.map_err(common::db_error)?;
    sqlx::query(
        "SELECT nickname,user_nicename,salutation,company_industry FROM user_profiles WHERE 1=0",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|_| "run webshop migrate: user profile extension migration is missing".to_string())?;
    sqlx::query("SELECT first_name,last_name,company_name,email,fax,address_line_2,city FROM user_addresses WHERE 1=0").fetch_all(&mut *tx).await.map_err(|_|"run webshop migrate: user address extension migration is missing".to_string())?;
    let customer: u64 = sqlx::query_scalar("SELECT id FROM roles WHERE role_key='customer'")
        .fetch_one(&mut *tx)
        .await
        .map_err(common::db_error)?;
    let admin: Option<u64> = sqlx::query_scalar("SELECT id FROM roles WHERE role_key='admin'")
        .fetch_optional(&mut *tx)
        .await
        .map_err(common::db_error)?;
    for user in users {
        let hash = user_source::identity_hash(&user);
        let mapped = common::existing(
            &mut *tx,
            source.identity(),
            "users",
            user.id,
            "users",
            &hash,
        )
        .await?;
        // Check read-only preflight too; never adopt an account by matching identity fields.
        if mapped.is_none() {
            let collision: Option<u64> =
                sqlx::query_scalar("SELECT id FROM users WHERE username=? LIMIT 1")
                    .bind(&user.username)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(common::db_error)?;
            if let Some(id) = collision {
                return Err(format!(
                    "user source ID {}: target username collision with target ID {id}; no mapping for this source. Automatic account merge is refused; duplicate emails are allowed",
                    user.id
                ));
            }
        }
        let uid = if let Some(id) = mapped {
            report.existing += 1;
            id
        } else if confirm {
            let id=sqlx::query("INSERT INTO users (username,email,password_hash,is_active,account_status,created_at,updated_at) VALUES (?,?,?,?,?,?,?)").bind(&user.username).bind(&user.email).bind(&user.password).bind(user.status==0).bind(if user.status==0{"active"}else{"blocked"}).bind(user.registered).bind(user.registered).execute(&mut *tx).await.map_err(common::db_error)?.last_insert_id();
            common::save(
                &mut *tx,
                source.identity(),
                "users",
                user.id,
                "users",
                id,
                &hash,
                &run_id,
            )
            .await?;
            report.inserted += 1;
            id
        } else {
            0
        };
        let profile = user_source::profile(&user)?;
        let profile_hash = common::fingerprint(&profile)?;
        if confirm {
            sqlx::query("INSERT INTO user_profiles (user_id,first_name,last_name,full_name,phone,company_name,company_industry,tax_number,salutation,website,bio,locale,nickname,user_nicename) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON DUPLICATE KEY UPDATE first_name=COALESCE(NULLIF(VALUES(first_name),''),first_name),last_name=COALESCE(NULLIF(VALUES(last_name),''),last_name),full_name=COALESCE(NULLIF(VALUES(full_name),''),full_name),phone=COALESCE(NULLIF(VALUES(phone),''),phone),company_name=COALESCE(NULLIF(VALUES(company_name),''),company_name),company_industry=COALESCE(NULLIF(VALUES(company_industry),''),company_industry),tax_number=COALESCE(NULLIF(VALUES(tax_number),''),tax_number),salutation=COALESCE(NULLIF(VALUES(salutation),''),salutation),website=COALESCE(NULLIF(VALUES(website),''),website),bio=COALESCE(NULLIF(VALUES(bio),''),bio),locale=COALESCE(NULLIF(VALUES(locale),''),locale),nickname=COALESCE(NULLIF(VALUES(nickname),''),nickname),user_nicename=COALESCE(NULLIF(VALUES(user_nicename),''),user_nicename)").bind(uid).bind(profile["first_name"].clone()).bind(profile["last_name"].clone()).bind(profile["full_name"].clone()).bind(profile["phone"].clone()).bind(profile["company_name"].clone()).bind(profile["company_industry"].clone()).bind(profile["tax_number"].clone()).bind(profile["salutation"].clone()).bind(profile["website"].clone()).bind(profile["bio"].clone()).bind(profile["locale"].clone()).bind(profile["nickname"].clone()).bind(profile["user_nicename"].clone()).execute(&mut *tx).await.map_err(common::db_error)?;
            common::save(
                &mut *tx,
                source.identity(),
                "user_profile_v2",
                user.id,
                "user_profiles",
                uid,
                &profile_hash,
                &run_id,
            )
            .await
            .ok();
        }
        for kind in ["billing", "shipping"] {
            if let Some(fields) = user_source::address(&user, kind)? {
                if confirm {
                    let address_id: Option<u64> = sqlx::query_scalar("SELECT id FROM user_addresses WHERE user_id=? AND address_type=? ORDER BY is_default DESC,id ASC LIMIT 1 FOR UPDATE")
                        .bind(uid).bind(kind).fetch_optional(&mut *tx).await.map_err(common::db_error)?;
                    let values = [
                        ("first_name", fields["first_name"].clone()),
                        ("last_name", fields["last_name"].clone()),
                        ("recipient_name", fields["recipient_name"].clone()),
                        ("company_name", fields["company_name"].clone()),
                        ("email", fields["email"].clone()),
                        ("phone", fields["phone"].clone()),
                        ("fax", fields["fax"].clone()),
                        ("address_line", fields["address_line"].clone()),
                        ("address_line_2", fields["address_line_2"].clone()),
                        ("city", fields["city"].clone()),
                        ("province", fields["province"].clone()),
                        ("country_code", fields["country_code"].clone()),
                        ("postal_code", fields["postal_code"].clone()),
                    ];
                    let id = if let Some(id) = address_id {
                        id
                    } else {
                        sqlx::query("INSERT INTO user_addresses (user_id,address_type,is_default) VALUES (?,?,?)")
                            .bind(uid).bind(kind).bind(kind=="billing").execute(&mut *tx).await.map_err(common::db_error)?.last_insert_id()
                    };
                    for (name, value) in values {
                        let sql = format!(
                            "UPDATE user_addresses SET {name}=COALESCE(NULLIF(?,''),{name}) WHERE id=?"
                        );
                        sqlx::query(&sql)
                            .bind(value)
                            .bind(id)
                            .execute(&mut *tx)
                            .await
                            .map_err(common::db_error)?;
                    }
                }
            }
        }
        if confirm {
            sqlx::query("INSERT INTO user_roles (user_id,role_id) VALUES (?,?) ON DUPLICATE KEY UPDATE user_id=VALUES(user_id)").bind(uid).bind(customer).execute(&mut *tx).await.map_err(common::db_error)?;
            if user_source::roles(&user, source.prefix())?.contains("admin") {
                if let Some(role) = admin {
                    sqlx::query("INSERT INTO user_roles (user_id,role_id) VALUES (?,?) ON DUPLICATE KEY UPDATE user_id=VALUES(user_id)").bind(uid).bind(role).execute(&mut *tx).await.map_err(common::db_error)?;
                }
            }
        }
    }
    if confirm {
        for (key, count) in audit {
            let (d, t) = user_source::disposition(&key, source.prefix());
            sqlx::query("INSERT INTO migration_meta_audits (source_system,source_table,meta_key,source_count,disposition,target_table,reason) VALUES (?,?,?,?,?,?,?) ON DUPLICATE KEY UPDATE source_count=VALUES(source_count),disposition=VALUES(disposition),target_table=VALUES(target_table)").bind(source.identity()).bind(format!("{}usermeta",source.prefix())).bind(key).bind(count).bind(d).bind(t).bind(if d=="review"{Some("requires review")}else{None}).execute(&mut *tx).await.map_err(common::db_error)?;
        }
        tx.commit().await.map_err(common::db_error)?
    } else {
        tx.rollback().await.map_err(common::db_error)?
    }
    Ok(report)
}
