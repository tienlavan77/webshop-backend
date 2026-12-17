//! Settings contract tests cover strict JSON, value validation and atomic storage in a disposable schema.
use super::{dto, registry, service};
use serde_json::{Value, json};

/// Resolve a reviewed key for focused validation cases.
fn definition(key: &str) -> registry::Definition {
    registry::definitions()
        .into_iter()
        .find(|d| d.key == key)
        .unwrap()
}

/// Reject incorrect types, unknown codes and unsupported formats without coercing media IDs.
#[test]
fn validates_catalog_types_and_codes() {
    for (key, value) in [
        ("site.name", json!(" ")),
        ("site.url", json!("https://user:pass@example.com")),
        ("site.timezone", json!("unknown")),
        ("shop.country", json!("ZZ")),
        ("shop.currency", json!("ZZZ")),
        ("shop.weight_unit", json!("stone")),
        ("shop.dimension_unit", json!("km")),
        ("shop.email", json!("bad@@example.com")),
        ("shop.phone", json!("phone")),
        ("site.logo_media_id", json!(123)),
        ("site.locale", json!("xx")),
        ("shop.address", json!({"address_line":"x"})),
    ] {
        assert!(
            registry::validate(&definition(key), &value).is_err(),
            "{key}"
        );
    }
    assert_eq!(
        registry::validate(&definition("shop.currency"), &json!("vnd")).unwrap(),
        json!("VND")
    );
    assert_eq!(
        registry::validate(&definition("shop.tax_code"), &json!("00123456")).unwrap(),
        json!("00123456")
    );
    assert!(registry::validate(&definition("site.favicon_media_id"), &Value::Null).is_ok());
    assert!(registry::validate(&definition("shop.email"), &json!("admin@example.com")).is_ok());
    assert!(registry::validate(&definition("site.name"), &json!("ắ".repeat(255))).is_ok());
    assert!(registry::validate(&definition("site.name"), &json!("ắ".repeat(256))).is_err());
    let mut address = registry::address("VN");
    address["extra"] = json!(true);
    assert!(registry::validate(&definition("shop.address"), &address).is_err());
}

/// Preserve space grouping, support disabled grouping and reject ambiguous formatting pairs.
#[test]
fn number_separator_contract() {
    for value in [".", ",", " ", ""] {
        assert_eq!(
            registry::validate(&definition("shop.thousand_separator"), &json!(value)).unwrap(),
            json!(value)
        );
    }
    for value in ["", " ", ";", ".."] {
        assert!(registry::validate(&definition("shop.decimal_separator"), &json!(value)).is_err());
    }
    assert!(
        service::prepare(
            json!({"shop.thousand_separator":".","shop.decimal_separator":"."})
                .as_object()
                .unwrap()
                .clone()
        )
        .is_err()
    );
    assert!(
        service::prepare(
            json!({"shop.thousand_separator":",","shop.decimal_separator":"."})
                .as_object()
                .unwrap()
                .clone()
        )
        .is_ok()
    );
}

/// Currency presentation settings accept bounded integers and explicit symbol positions.
#[test]
fn currency_format_contract() {
    for value in [json!(0), json!(2), json!(4)] {
        assert!(registry::validate(&definition("shop.number_of_decimals"), &value).is_ok());
    }
    for value in [json!(-1), json!(5), json!(2.5), json!("2"), Value::Null] {
        assert!(registry::validate(&definition("shop.number_of_decimals"), &value).is_err());
    }
    for value in ["left", "right", "left_space", "right_space"] {
        assert!(registry::validate(&definition("shop.currency_position"), &json!(value)).is_ok());
    }
    assert!(registry::validate(&definition("shop.currency_position"), &json!("top")).is_err());
}

/// Malformed envelopes, excessive bodies and duplicate JSON keys are rejected at every depth.
#[test]
fn strict_json_and_collected_errors() {
    for input in [
        r#"{"settings":{"site.name":"one","site.name":"two"}}"#,
        r#"{"settings":{"shop.address":{"ward":"a","ward":"b"}}}"#,
        r#"{"settings":{},"extra":true}"#,
    ] {
        assert!(dto::parse::<dto::Batch>(input.as_bytes()).is_err());
    }
    assert!(dto::parse::<Value>(&vec![b' '; 32769]).is_err());
    let result = service::prepare(
        json!({"DATABASE_URL":"secret","shop.currency":"BAD"})
            .as_object()
            .unwrap()
            .clone(),
    );
    let Err(dto::SettingsError::Validation(issues)) = result else {
        panic!("expected errors");
    };
    assert_eq!(issues.len(), 2);
    assert!(service::validate_group(Some("commerce")).is_ok());
    assert!(service::validate_group(Some("unknown")).is_err());
}

/// Parse settings CLI selectors and reject ambiguous mutation inputs before connecting.
#[test]
fn cli_contract() {
    use crate::cli::command::Cli;
    use clap::Parser;
    for args in [
        vec!["webshop", "settings", "list", "--site", "print"],
        vec![
            "webshop",
            "settings",
            "schema",
            "--env-file",
            "/tmp/shop.env",
        ],
        vec![
            "webshop",
            "settings",
            "set",
            "site.name",
            "--value",
            "Shop",
            "--check",
        ],
        vec![
            "webshop",
            "settings",
            "apply",
            "--file",
            "settings.json",
            "--check",
        ],
    ] {
        assert!(Cli::try_parse_from(args).is_ok());
    }
    for args in [
        vec!["webshop", "settings", "set", "site.name"],
        vec![
            "webshop",
            "settings",
            "set",
            "site.name",
            "--value",
            "x",
            "--json",
            "null",
        ],
        vec![
            "webshop",
            "settings",
            "list",
            "--site",
            "a",
            "--env-file",
            "b",
        ],
    ] {
        assert!(Cli::try_parse_from(args).is_err());
    }
}

/// Send HTTP requests through the actual settings/media routers with optional signed tokens.
async fn http(
    app: &axum::Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> (axum::http::StatusCode, Value) {
    use tower::ServiceExt;
    let mut request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(
            request
                .body(axum::body::Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, value)
}

/// Prove real transaction rollback, check mode, defaults and public isolation in an isolated database.
/// Run explicitly with SETTINGS_TEST_DATABASE_URL pointing to an account allowed to create test schemas.
#[tokio::test]
#[ignore = "requires SETTINGS_TEST_DATABASE_URL; creates and drops one disposable database"]
async fn disposable_settings_contract() {
    let url = std::env::var("SETTINGS_TEST_DATABASE_URL").expect("test database URL");
    let admin = sqlx::MySqlPool::connect(&url).await.unwrap();
    let name = format!("settings_test_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE `{name}`"))
        .execute(&admin)
        .await
        .unwrap();
    let mut parsed = url::Url::parse(&url).unwrap();
    parsed.set_path(&name);
    let pool = sqlx::MySqlPool::connect(parsed.as_str()).await.unwrap();
    sqlx::query(include_str!(
        "../../../migrations/20261215003900_create_settings.up.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("CREATE TABLE media_files(id BIGINT UNSIGNED PRIMARY KEY, mime_type VARCHAR(100), status VARCHAR(30) NOT NULL DEFAULT 'active', deleted_at DATETIME NULL)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO media_files(id,mime_type,deleted_at) VALUES(1,'image/png',NULL),(2,'image/png',NOW())")
        .execute(&pool)
        .await
        .unwrap();
    let good=json!({"site.name":"Shop", "site.url":"https://example.com", "shop.currency":"vnd", "site.logo_media_id":"1"}).as_object().unwrap().clone();
    service::apply(&pool, good.clone(), true, false)
        .await
        .unwrap();
    assert_eq!(super::repository::stored(&pool).await.unwrap().len(), 0);
    service::apply(&pool, good.clone(), false, false)
        .await
        .unwrap();
    service::apply(&pool, good, false, false).await.unwrap();
    assert_eq!(super::repository::stored(&pool).await.unwrap().len(), 4);
    assert!(
        service::apply(
            &pool,
            json!({"site.name":"changed","site.logo_media_id":"2"})
                .as_object()
                .unwrap()
                .clone(),
            false,
            false
        )
        .await
        .is_err()
    );
    assert_eq!(
        service::values(&pool, None, false).await.unwrap()["site.name"],
        "Shop"
    );
    service::init(&pool, false).await.unwrap();
    assert_eq!(
        service::values(&pool, None, false).await.unwrap()["site.name"],
        "Shop"
    );
    sqlx::query("INSERT INTO settings(`key`,data) VALUES('installation.id','\"private\"')")
        .execute(&pool)
        .await
        .unwrap();
    let public = service::values(&pool, None, true).await.unwrap();
    assert!(public.get("installation.id").is_none());
    assert_eq!(public["shop.currency"], "VND");
    // Force a write failure after an earlier key has been written; both must roll back.
    sqlx::query("ALTER TABLE settings ADD CONSTRAINT test_reject CHECK (`key` <> 'shop.phone')")
        .execute(&pool)
        .await
        .unwrap_err();
    sqlx::query("DELETE FROM settings WHERE `key`='shop.phone'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE settings ADD CONSTRAINT test_reject CHECK (`key` <> 'shop.phone')")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        service::apply(
            &pool,
            json!({"shop.email":"new@example.com","shop.phone":"123"})
                .as_object()
                .unwrap()
                .clone(),
            false,
            false
        )
        .await
        .is_err()
    );
    assert_eq!(
        service::values(&pool, None, false).await.unwrap()["shop.email"],
        ""
    );
    // Exercise real routing, authentication, permission checks and structured API validation.
    for sql in [
        "CREATE TABLE users(id BIGINT UNSIGNED PRIMARY KEY, username VARCHAR(100), email VARCHAR(191), is_active BOOLEAN, account_status VARCHAR(30))",
        "CREATE TABLE roles(id BIGINT UNSIGNED PRIMARY KEY, role_key VARCHAR(100), name VARCHAR(100))",
        "CREATE TABLE user_roles(user_id BIGINT UNSIGNED,role_id BIGINT UNSIGNED)",
        "CREATE TABLE role_permissions(role_id BIGINT UNSIGNED, permission_id BIGINT UNSIGNED)",
        "CREATE TABLE permissions(id BIGINT UNSIGNED PRIMARY KEY,permission_key VARCHAR(100))",
        "INSERT INTO users VALUES(1,'admin','admin@example.com',TRUE,'active'),(2,'buyer','buyer@example.com',TRUE,'active')",
        "INSERT INTO roles VALUES(1,'admin','Admin')",
        "INSERT INTO user_roles VALUES(1,1)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let auth = crate::config::AuthSettings {
        jwt_secret: "settings_test_secret_012345678901234567890".into(),
        jwt_issuer: "test".into(),
        jwt_audience: "test".into(),
        access_token_ttl_secs: 900,
        refresh_token_ttl_secs: 3600,
    };
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        &json!({"sub":"1","iss":"test","aud":"test","exp":chrono::Utc::now().timestamp()+900}),
        &jsonwebtoken::EncodingKey::from_secret(auth.jwt_secret.as_bytes()),
    )
    .unwrap();
    let buyer = jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        &json!({"sub":"2","iss":"test","aud":"test","exp":chrono::Utc::now().timestamp()+900}),
        &jsonwebtoken::EncodingKey::from_secret(auth.jwt_secret.as_bytes()),
    )
    .unwrap();
    let state = crate::app_state::AppState::new(pool.clone(), auth);
    let app = super::routes(state.clone())
        .merge(crate::modules::media::routes(state.clone()))
        .with_state(state);
    assert_eq!(
        http(&app, "GET", "/api/admin/settings", None, "").await.0,
        axum::http::StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        http(&app, "GET", "/api/admin/settings", Some(&buyer), "")
            .await
            .0,
        axum::http::StatusCode::FORBIDDEN
    );
    let (status, schema) = http(&app, "GET", "/api/admin/settings/schema", Some(&token), "").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{schema}");
    assert!(schema.is_array());
    assert_eq!(
        http(
            &app,
            "GET",
            "/api/admin/settings?group=nope",
            Some(&token),
            ""
        )
        .await
        .0,
        axum::http::StatusCode::BAD_REQUEST
    );
    assert_eq!(
        http(
            &app,
            "GET",
            "/api/admin/settings/installation.id",
            Some(&token),
            ""
        )
        .await
        .0,
        axum::http::StatusCode::NOT_FOUND
    );
    let (status, error) = http(
        &app,
        "PATCH",
        "/api/admin/settings",
        Some(&token),
        r#"{"settings":{"site.name":"Bad batch","shop.currency":"ZZZ"}}"#,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(error["error"]["errors"][0]["key"], "shop.currency");
    assert_eq!(
        http(
            &app,
            "PATCH",
            "/api/admin/settings/site.name",
            Some(&token),
            r#"{"data":"One","data":"Two"}"#
        )
        .await
        .0,
        axum::http::StatusCode::BAD_REQUEST
    );
    let (status, value) = http(
        &app,
        "PATCH",
        "/api/admin/settings",
        Some(&token),
        r#"{"settings":{"site.name":"Updated shop","shop.currency":"usd"}}"#,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{value}");
    assert_eq!(value["settings"]["shop.currency"], "USD");
    assert_eq!(
        http(&app, "DELETE", "/api/admin/media/1", Some(&token), "")
            .await
            .0,
        axum::http::StatusCode::CONFLICT
    );
    assert_eq!(
        http(
            &app,
            "PATCH",
            "/api/admin/settings/site.logo_media_id",
            Some(&token),
            r#"{"data":null}"#
        )
        .await
        .0,
        axum::http::StatusCode::OK
    );
    assert_eq!(
        http(&app, "DELETE", "/api/admin/media/1", Some(&token), "")
            .await
            .0,
        axum::http::StatusCode::NO_CONTENT
    );
    assert!(
        service::apply(
            &pool,
            json!({"site.logo_media_id":"1"})
                .as_object()
                .unwrap()
                .clone(),
            false,
            false
        )
        .await
        .is_err()
    );
    // Single-field edits validate against the stored counterpart; swap both atomically.
    assert!(
        service::apply(
            &pool,
            json!({"shop.thousand_separator":","})
                .as_object()
                .unwrap()
                .clone(),
            false,
            false
        )
        .await
        .is_err()
    );
    assert_eq!(
        service::values(&pool, Some("units"), false).await.unwrap()["shop.thousand_separator"],
        "."
    );
    service::apply(
        &pool,
        json!({"shop.thousand_separator":",","shop.decimal_separator":"."})
            .as_object()
            .unwrap()
            .clone(),
        true,
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        service::values(&pool, Some("units"), false).await.unwrap()["shop.decimal_separator"],
        ","
    );
    service::apply(
        &pool,
        json!({"shop.thousand_separator":",","shop.decimal_separator":"."})
            .as_object()
            .unwrap()
            .clone(),
        false,
        false,
    )
    .await
    .unwrap();
    assert!(
        service::apply(
            &pool,
            json!({"shop.decimal_separator":","})
                .as_object()
                .unwrap()
                .clone(),
            false,
            false
        )
        .await
        .is_err()
    );
    // Another isolated database must not inherit this shop's values or defaults as stored rows.
    let other_name = format!("{name}_other");
    sqlx::query(&format!("CREATE DATABASE `{other_name}`"))
        .execute(&admin)
        .await
        .unwrap();
    parsed.set_path(&other_name);
    let other = sqlx::MySqlPool::connect(parsed.as_str()).await.unwrap();
    sqlx::query(include_str!(
        "../../../migrations/20261215003900_create_settings.up.sql"
    ))
    .execute(&other)
    .await
    .unwrap();
    assert!(service::values(&other, None, false).await.unwrap()["site.name"].is_null());
    other.close().await;
    sqlx::query(&format!("DROP DATABASE `{other_name}`"))
        .execute(&admin)
        .await
        .unwrap();
    pool.close().await;
    sqlx::query(&format!("DROP DATABASE `{name}`"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}
