//! Disposable MariaDB HTTP acceptance for account ownership, RBAC guards and shared CMS routing.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use sqlx::{
    MySqlPool,
    mysql::{MySqlConnectOptions, MySqlPoolOptions},
};
use tower::ServiceExt;
use webshop::{
    app_state::AppState,
    config::AuthSettings,
    infrastructure::database::profile::{SiteProfile, run_profile},
    server::router::create_router_for_profile,
    shared::security::password::hash_password,
};

/// Exercise the actual router and decode JSON without bypassing authentication middleware.
async fn request(
    router: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 3_000_000).await.unwrap();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"raw":String::from_utf8_lossy(&bytes)}))
    };
    (status, json)
}
/// Login through the live auth HTTP handler rather than minting bypass tokens.
async fn login(router: &Router, name: &str) -> String {
    let (status, body) = request(
        router,
        "POST",
        "/api/auth/login",
        None,
        json!({"username":name,"password":"TestPassword$2026"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["access_token"].as_str().unwrap().into()
}
/// Create a known identity and profile for HTTP role/ownership tests.
async fn seed(pool: &MySqlPool, name: &str, admin: bool) -> u64 {
    let hash = hash_password("TestPassword$2026").unwrap();
    let id = sqlx::query("INSERT INTO users(username,email,password_hash) VALUES(?,?,?)")
        .bind(name)
        .bind(format!("{name}@example.test"))
        .bind(hash)
        .execute(pool)
        .await
        .unwrap()
        .last_insert_id();
    sqlx::query("INSERT INTO user_profiles(user_id,first_name) VALUES(?,'Original')")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_roles(user_id,role_id) SELECT ?,id FROM roles WHERE role_key=?")
        .bind(id)
        .bind(if admin { "admin" } else { "customer" })
        .execute(pool)
        .await
        .unwrap();
    id
}
/// Verify HTTP contracts on both profiles using only an explicitly disposable database socket.
#[tokio::test]
#[ignore = "Requires WEBSHOP_INSTALL_TEST_SOCKET pointing to disposable MariaDB"]
async fn accounts_and_cms_http_acceptance() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::ERROR)
        .try_init();
    let socket = std::env::var("WEBSHOP_INSTALL_TEST_SOCKET").expect("disposable socket");
    assert!(socket.starts_with("/tmp/webshop-install-db-"));
    let options = MySqlConnectOptions::new().socket(&socket).username("root");
    let admin = MySqlPoolOptions::new()
        .max_connections(1)
        .connect_with(options.clone())
        .await
        .unwrap();
    let name = format!("http_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE DATABASE `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&admin)
    .await
    .unwrap();
    let pool = MySqlPoolOptions::new()
        .max_connections(8)
        .connect_with(options.clone().database(&name))
        .await
        .unwrap();
    run_profile(&pool, SiteProfile::Shop).await.unwrap();
    let root = seed(&pool, "admin", true).await;
    let buyer = seed(&pool, "buyer", false).await;
    seed(&pool, "other", false).await;
    let state = AppState::new(
        pool.clone(),
        AuthSettings {
            jwt_secret: "test_only_secret_012345678901234567890123".into(),
            jwt_issuer: "Webshop".into(),
            jwt_audience: "Webshop API".into(),
            access_token_ttl_secs: 900,
            refresh_token_ttl_secs: 604800,
        },
    );
    let router = create_router_for_profile(state.clone(), SiteProfile::Shop);
    let root_token = login(&router, "admin").await;
    let token = login(&router, "buyer").await;
    let other = login(&router, "other").await;
    let (status, error) = request(&router, "GET", "/api/me", None, json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(error["request_id"].is_string());
    let (status, body) = request(&router, "GET", "/api/me", Some(&token), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], buyer.to_string());
    assert!(body.get("password_hash").is_none());
    assert_eq!(
        request(&router, "GET", "/api/admin/users", Some(&token), json!({}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &router,
            "PATCH",
            "/api/me/profile",
            Some(&token),
            json!({"customer_code":"HACK"})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, body) = request(
        &router,
        "PATCH",
        "/api/me/profile",
        Some(&token),
        json!({"first_name":null,"last_name":"Nguyễn","nickname":"safe"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["first_name"].is_null());
    assert_eq!(body["last_name"], "Nguyễn");
    let (status, body) = request(
        &router,
        "POST",
        "/api/me/addresses",
        Some(&token),
        json!({"address_type":"billing","address_line":"Address 1","country_code":"VN"}),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");
    let address = body["id"].as_str().unwrap().to_owned();
    assert_eq!(
        request(
            &router,
            "GET",
            &format!("/api/me/addresses/{address}"),
            Some(&other),
            json!({})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (_, body) = request(
        &router,
        "POST",
        "/api/me/addresses",
        Some(&token),
        json!({"address_type":"billing","address_line":"Address 2"}),
    )
    .await;
    let second = body["id"].as_str().unwrap().to_owned();
    let first_default = format!("/api/me/addresses/{address}/make-default");
    let second_default = format!("/api/me/addresses/{second}/make-default");
    let (left, right) = tokio::join!(
        request(&router, "POST", &first_default, Some(&token), json!({})),
        request(&router, "POST", &second_default, Some(&token), json!({}))
    );
    assert!(left.0.is_success(), "{:?}", left);
    assert!(right.0.is_success(), "{:?}", right);
    let defaults:i64=sqlx::query_scalar("SELECT COUNT(*) FROM user_addresses WHERE user_id=? AND address_type='billing' AND is_default=TRUE").bind(buyer).fetch_one(&pool).await.unwrap();
    assert_eq!(defaults, 1);
    assert_eq!(
        request(
            &router,
            "DELETE",
            &format!("/api/admin/users/{root}"),
            Some(&root_token),
            json!({})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(
            &router,
            "PUT",
            &format!("/api/admin/users/{root}/roles"),
            Some(&root_token),
            json!({"role_ids":[]})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (status, list) = request(
        &router,
        "GET",
        "/api/admin/users?per_page=2",
        Some(&root_token),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"].as_array().unwrap().len(), 2);
    assert!(!list.to_string().contains("password_hash"));
    let (status, role) = request(
        &router,
        "POST",
        "/api/admin/roles",
        Some(&root_token),
        json!({"role_key":"editor","name":"Editor"}),
    )
    .await;
    assert!(status.is_success(), "{role}");
    let role_id = role["id"].as_str().unwrap();
    assert!(
        request(
            &router,
            "PUT",
            &format!("/api/admin/roles/{role_id}/permissions"),
            Some(&root_token),
            json!({"permission_keys":["cms.articles.manage"]})
        )
        .await
        .0
        .is_success()
    );
    assert!(
        request(
            &router,
            "PUT",
            &format!("/api/admin/users/{buyer}/roles"),
            Some(&root_token),
            json!({"role_ids":[role_id]})
        )
        .await
        .0
        .is_success()
    );
    let(status,post)=request(&router,"POST","/api/admin/posts",Some(&token),json!({"content_type":"post","title":"Test post","slug":"test-post","body":"<p>Hello world</p>","excerpt":"Excerpt"})).await;
    assert!(status.is_success(), "{status}: {post}");
    let post_id = post["id"].as_str().unwrap();
    assert_eq!(post["content"]["body"], "<p>Hello world</p>");
    assert_eq!(post["content"]["version"], 1);
    assert_eq!(
        request(
            &router,
            "GET",
            &format!("/api/posts/{post_id}"),
            None,
            json!({})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let target = format!("/api/admin/posts/{post_id}/content/vi");
    assert_eq!(
        request(
            &router,
            "PUT",
            &target,
            Some(&token),
            json!({"expected_version":0,"body":"stale"})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (status, version) = request(
        &router,
        "PUT",
        &target,
        Some(&token),
        json!({"expected_version":1,"body":"<p>New body</p>","excerpt":null}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{version}");
    assert_eq!(version["version"], 2);
    let restore = format!("{target}/versions/1/restore");
    let (status, version) = request(
        &router,
        "POST",
        &restore,
        Some(&token),
        json!({"expected_version":2}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{version}");
    assert_eq!(version["version"], 3);
    assert_eq!(version["body"], "<p>Hello world</p>");
    assert!(
        request(
            &router,
            "POST",
            &format!("/api/admin/posts/{post_id}/publish"),
            Some(&token),
            json!({})
        )
        .await
        .0
        .is_success()
    );
    let blog = create_router_for_profile(state, SiteProfile::Blog);
    assert_eq!(
        request(
            &blog,
            "GET",
            &format!("/api/posts/{post_id}"),
            None,
            json!({})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        request(&blog, "GET", "/api/products", None, json!({}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(&router, "POST", "/api/cart", None, json!({}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &router,
            "POST",
            "/api/admin/content-types",
            Some(&root_token),
            json!({})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (status, body) = request(
        &router,
        "POST",
        "/api/me/password/change",
        Some(&other),
        json!({"current_password":"wrong","new_password":"NewTestPassword2026!"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    // Shared taxonomy, settings and SEO must operate on the actual new schema.
    let (status, term) = request(
        &blog,
        "POST",
        "/api/admin/terms",
        Some(&root_token),
        json!({"term_type":"category","name":"Parent","slug":"parent"}),
    )
    .await;
    assert!(status.is_success(), "{status}: {term}");
    let term_id = term["id"].as_str().unwrap();
    let (status, child) = request(
        &blog,
        "POST",
        "/api/admin/terms",
        Some(&root_token),
        json!({"term_type":"category","name":"Child","slug":"child","parent_id":term_id}),
    )
    .await;
    assert!(status.is_success(), "{status}: {child}");
    let child_id = child["id"].as_str().unwrap();
    assert_eq!(
        request(
            &blog,
            "PUT",
            &format!("/api/admin/terms/{term_id}"),
            Some(&root_token),
            json!({"term_type":"category","name":"Parent","slug":"parent","parent_id":child_id})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(
            &blog,
            "DELETE",
            &format!("/api/admin/terms/{term_id}"),
            Some(&root_token),
            json!({})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (status, relation) = request(
        &blog,
        "PUT",
        &format!("/api/admin/posts/{post_id}/terms"),
        Some(&root_token),
        json!({"term_ids":[child_id]}),
    )
    .await;
    assert!(status.is_success(), "{relation}");
    assert_eq!(
        request(
            &blog,
            "PATCH",
            "/api/admin/settings/installation.id",
            Some(&root_token),
            json!({"data":"override"})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, setting) = request(
        &blog,
        "PATCH",
        "/api/admin/settings/site.name",
        Some(&root_token),
        json!({"data":"My site"}),
    )
    .await;
    assert!(status.is_success(), "{setting}");
    let (status, settings) = request(&blog, "GET", "/api/settings/public", None, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["site.name"], "My site");
    assert!(settings.get("installation.id").is_none());
    let seo_path = format!("/api/admin/seo/post/{post_id}/vi");
    let (status, seo) = request(
        &blog,
        "PUT",
        &seo_path,
        Some(&root_token),
        json!({"meta_title":"SEO Title","robots":["index"],"schema_data":{"@type":"Article"}}),
    )
    .await;
    assert!(status.is_success(), "{status}: {seo}");
    assert_eq!(seo["robots"], json!(["index"]));
    assert!(seo.get("source_metadata").is_none());
    assert_eq!(
        request(
            &blog,
            "GET",
            &format!("/api/seo/post/{post_id}/vi"),
            None,
            json!({})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        request(
            &blog,
            "PUT",
            &seo_path,
            Some(&root_token),
            json!({"source_system":"overwrite"})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        request(
            &blog,
            "GET",
            "/api/admin/media",
            Some(&root_token),
            json!({})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, html) = request(
        &blog,
        "PUT",
        &target,
        Some(&token),
        json!({"expected_version":3,"body":"<script>alert(1)</script><p onclick=evil()>Safe</p>"}),
    )
    .await;
    assert!(!html["body"].as_str().unwrap().contains("script"));
    assert!(!html["body"].as_str().unwrap().contains("onclick"));

    let (status,product)=request(&router,"POST","/api/admin/products",Some(&root_token),json!({"product_code":"SIMPLE-1","name":"Simple","slug":"simple","sku":"SKU-1","price":"123.4500"})).await;
    assert_eq!(status, StatusCode::CREATED, "{status}: {product}");
    let product_id = product["id"].as_str().unwrap();
    let default_variant = product["variants"][0]["id"].as_str().unwrap();
    assert_eq!(product["variants"][0]["effective_price"], "123.4500");
    assert_eq!(
        request(
            &router,
            "DELETE",
            &format!("/api/admin/products/{product_id}/variants/{default_variant}"),
            Some(&root_token),
            json!({})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert!(
        request(
            &router,
            "PATCH",
            &format!("/api/admin/products/{product_id}"),
            Some(&root_token),
            json!({"status":"published"})
        )
        .await
        .0
        .is_success()
    );
    let (status, public_product) = request(
        &router,
        "GET",
        &format!("/api/products/{product_id}"),
        None,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{public_product}");
    assert!(public_product["variants"][0].get("cost_price").is_none());
    let (status, physical) = request(
        &router,
        "PATCH",
        &format!("/api/admin/products/{product_id}/meta"),
        Some(&root_token),
        json!({"weight":"2.500000","weight_unit":"kg","image_library":[]}),
    )
    .await;
    assert!(status.is_success(), "{status}: {physical}");
    assert_eq!(physical["weight"], "2.500000");
    let (_,variable)=request(&router,"POST","/api/admin/products",Some(&root_token),json!({"product_code":"VARIABLE-1","name":"Variable","slug":"variable","product_type":"variable"})).await;
    let variable_id = variable["id"].as_str().unwrap();
    let (status, attribute) = request(
        &router,
        "POST",
        "/api/admin/attributes",
        Some(&root_token),
        json!({"code":"size","name":"Size"}),
    )
    .await;
    assert!(status.is_success(), "{attribute}");
    let attribute_id = attribute["id"].as_str().unwrap();
    let (status, small) = request(
        &router,
        "POST",
        &format!("/api/admin/attributes/{attribute_id}/values"),
        Some(&root_token),
        json!({"name":"Small","slug":"small"}),
    )
    .await;
    assert!(status.is_success(), "{small}");
    let small_id = small["id"].as_str().unwrap();
    let (status,assigned)=request(&router,"PUT",&format!("/api/admin/products/{variable_id}/attributes"),Some(&root_token),json!({"attributes":[{"attribute_id":attribute_id,"is_variation":true,"value_ids":[small_id],"default_value_id":small_id}]})).await;
    assert!(status.is_success(), "{status}: {assigned}");
    let(status,variant)=request(&router,"POST",&format!("/api/admin/products/{variable_id}/variants"),Some(&root_token),json!({"sku":"VARIABLE-S","variant_name":"Small","price":"100.0000","regular_price":"100.0000","sale_price":"80.0000"})).await;
    assert_eq!(status, StatusCode::CREATED, "{variant}");
    let variant_id = variant["id"].as_str().unwrap();
    assert_eq!(variant["effective_price"], "80.0000");
    let select_path = format!("/api/admin/products/{variable_id}/variants/{variant_id}/attributes");
    let (status,selected)=request(&router,"PUT",&select_path,Some(&root_token),json!({"attributes":[{"attribute_id":attribute_id,"selection_mode":"exact","value_id":small_id}]})).await;
    assert!(status.is_success(), "{selected}");
    assert_eq!(
        request(
            &router,
            "PUT",
            &format!("/api/admin/products/{variable_id}/attributes"),
            Some(&root_token),
            json!({"attributes":[]})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (status, any) = request(
        &router,
        "PUT",
        &select_path,
        Some(&root_token),
        json!({"attributes":[{"attribute_id":attribute_id,"selection_mode":"any"}]}),
    )
    .await;
    assert!(status.is_success(), "{any}");
    assert!(any["attributes"][0]["value_id"].is_null());
    assert!(
        request(
            &blog,
            "PATCH",
            "/api/admin/settings/comments.enabled",
            Some(&root_token),
            json!({"data":true})
        )
        .await
        .0
        .is_success()
    );
    let (status, comment) = request(
        &blog,
        "POST",
        &format!("/api/posts/{post_id}/comments"),
        Some(&other),
        json!({"content":"My comment"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{comment}");
    let comment_id = comment["id"].as_str().unwrap();
    assert!(comment.get("author_email").is_none());
    assert_eq!(
        request(
            &blog,
            "GET",
            &format!("/api/me/comments/{comment_id}"),
            Some(&token),
            json!({})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert!(
        request(
            &blog,
            "PATCH",
            &format!("/api/admin/comments/{comment_id}"),
            Some(&root_token),
            json!({"status":"approved"})
        )
        .await
        .0
        .is_success()
    );
    let (status, comments) = request(
        &blog,
        "GET",
        &format!("/api/posts/{post_id}/comments"),
        None,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{comments}");
    assert_eq!(comments["items"].as_array().unwrap().len(), 1);

    let order_request = uuid::Uuid::new_v4().to_string();
    let order_body = json!({"request_id":order_request,"user_id":buyer.to_string(),"customer_email":null,"currency_code":"VND","items":[{"variant_id":default_variant,"quantity":"2.0000"}]});
    let (status, order) = request(
        &router,
        "POST",
        "/api/admin/orders",
        Some(&root_token),
        order_body.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{status}: {order}");
    let order_id = order["id"].as_str().unwrap();
    assert_eq!(order["total_amount"], "246.9000");
    assert!(order["customer_email"].is_null());
    let (status, retry) = request(
        &router,
        "POST",
        "/api/admin/orders",
        Some(&root_token),
        order_body.clone(),
    )
    .await;
    assert!(status.is_success(), "{retry}");
    assert_eq!(retry["id"], order["id"]);
    let mut changed = order_body;
    changed["items"][0]["quantity"] = json!("3.0000");
    assert_eq!(
        request(
            &router,
            "POST",
            "/api/admin/orders",
            Some(&root_token),
            changed
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(
            &router,
            "GET",
            &format!("/api/me/orders/{order_id}"),
            Some(&other),
            json!({})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (status, own_order) = request(
        &router,
        "GET",
        &format!("/api/me/orders/{order_id}"),
        Some(&token),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{own_order}");
    assert!(own_order["notes"].as_array().unwrap().is_empty());
    assert!(
        request(
            &router,
            "PUT",
            &format!("/api/admin/orders/{order_id}/addresses/billing"),
            Some(&root_token),
            json!({"recipient_name":"Order customer","country_code":"VN"})
        )
        .await
        .0
        .is_success()
    );
    let (status, pending) = request(
        &router,
        "POST",
        &format!("/api/admin/orders/{order_id}/transition"),
        Some(&root_token),
        json!({"expected_status":"draft","status":"pending"}),
    )
    .await;
    assert!(status.is_success(), "{pending}");
    let payment_request = uuid::Uuid::new_v4().to_string();
    let payment = json!({"request_id":payment_request,"amount":"246.9000","method_code":"cash"});
    let payment_path = format!("/api/admin/orders/{order_id}/payments");
    let (paid_a, paid_b) = tokio::join!(
        request(
            &router,
            "POST",
            &payment_path,
            Some(&root_token),
            payment.clone()
        ),
        request(
            &router,
            "POST",
            &payment_path,
            Some(&root_token),
            payment.clone()
        )
    );
    assert!(paid_a.0.is_success(), "{:?}", paid_a);
    assert!(paid_b.0.is_success(), "{:?}", paid_b);
    let payment_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM payments WHERE order_id=?")
        .bind(order_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(payment_count, 1);
    assert_eq!(paid_a.1["payment_status"], "paid");
    assert_eq!(request(&router,"POST",&payment_path,Some(&root_token),json!({"request_id":uuid::Uuid::new_v4().to_string(),"amount":"1.0000","method_code":"cash"})).await.0,StatusCode::CONFLICT);
    assert!(
        request(
            &router,
            "POST",
            &format!("/api/admin/orders/{order_id}/transition"),
            Some(&root_token),
            json!({"expected_status":"pending","status":"processing"})
        )
        .await
        .0
        .is_success()
    );
    let(status,shipped)=request(&router,"POST",&format!("/api/admin/orders/{order_id}/shipments"),Some(&root_token),json!({"request_id":uuid::Uuid::new_v4().to_string(),"method_code":"manual","tracking_number":"TRACK-1"})).await;
    assert!(status.is_success(), "{shipped}");
    let refund_request = uuid::Uuid::new_v4().to_string();
    let refund_body = json!({"request_id":refund_request,"amount":"10.0000","items":[{"order_item_id":order["items"][0]["id"],"amount":"10.0000"}]});
    let refund_path = format!("/api/admin/orders/{order_id}/refunds");
    let (status, refunded) = request(
        &router,
        "POST",
        &refund_path,
        Some(&root_token),
        refund_body.clone(),
    )
    .await;
    assert!(status.is_success(), "{status}: {refunded}");
    assert_eq!(refunded["refunded_amount"], "10.0000");
    assert!(
        request(
            &router,
            "POST",
            &refund_path,
            Some(&root_token),
            refund_body
        )
        .await
        .0
        .is_success()
    );
    let refund_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM refunds WHERE order_id=?")
        .bind(order_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(refund_count, 1);
    for resource in [
        "sources",
        "runs",
        "maps",
        "errors",
        "checkpoints",
        "meta-audits",
    ] {
        let (status, data) = request(
            &router,
            "GET",
            &format!("/api/admin/migrations/{resource}"),
            Some(&root_token),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{resource}: {data}");
    }

    let (status, sessions) =
        request(&router, "GET", "/api/me/sessions", Some(&other), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{sessions}");
    assert!(!sessions.to_string().contains("token_hash"));
    assert!(!sessions.to_string().contains("token_family_id"));
    let session_id = sessions["items"][0]["id"].as_str().unwrap();
    assert_eq!(
        request(
            &router,
            "DELETE",
            &format!("/api/me/sessions/{session_id}"),
            Some(&token),
            json!({})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &router,
            "DELETE",
            &format!("/api/me/sessions/{session_id}"),
            Some(&other),
            json!({})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let (status, bad) = request(
        &router,
        "POST",
        "/api/admin/products",
        Some(&root_token),
        json!({"invented_field":true}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    assert!(bad["request_id"].is_string());
    assert_eq!(
        request(
            &router,
            "GET",
            "/api/admin/users?per_page=1000",
            Some(&root_token),
            json!({})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, meta) = request(
        &blog,
        "PATCH",
        &format!("/api/admin/comments/{comment_id}/metadata"),
        Some(&root_token),
        json!({"moderation_reason":"reviewed"}),
    )
    .await;
    assert!(status.is_success(), "{meta}");

    let content_path = format!("/api/admin/products/{product_id}/content/vi");
    let (status, product_body) = request(
        &router,
        "PUT",
        &content_path,
        Some(&root_token),
        json!({"expected_version":0,"body":"<p>Product content</p>","excerpt":"Product excerpt"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{product_body}");
    assert_eq!(product_body["entity_type"], "product");
    let (status, stored_body) = request(
        &router,
        "GET",
        &format!("/api/products/{product_id}"),
        None,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stored_body["content"]["body"], "<p>Product content</p>");
    let variant_meta_path =
        format!("/api/admin/products/{product_id}/variants/{default_variant}/meta");
    let (status, inherited) = request(
        &router,
        "GET",
        &variant_meta_path,
        Some(&root_token),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{inherited}");
    assert_eq!(inherited["resolved"]["weight"], "2.500000");
    let (status, overridden) = request(
        &router,
        "PATCH",
        &variant_meta_path,
        Some(&root_token),
        json!({"weight":"1.000000","image_library":[]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{overridden}");
    assert_eq!(overridden["resolved"]["weight"], "1.000000");
    let (status, inherited) = request(
        &router,
        "PATCH",
        &variant_meta_path,
        Some(&root_token),
        json!({"weight":null}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{inherited}");
    assert_eq!(inherited["resolved"]["weight"], "2.500000");
    // Exercise real multipart file persistence only when the test process has an isolated uploads directory.
    if let Ok(directory) = std::env::var("UPLOADS_DIR") {
        assert!(directory.starts_with("/tmp/webshop-api-media-"));
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let boundary = "webshop-test-upload";
        let mut body=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"alt\"\r\n\r\nOriginal alt\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"../../source.png\"\r\nContent-Type: image/png\r\n\r\n").into_bytes();
        body.extend(encoded.into_inner());
        body.extend(format!("\r\n--{boundary}--\r\n").into_bytes());
        let response = blog
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/admin/media")
                    .header("authorization", format!("Bearer {root_token}"))
                    .header(
                        "content-type",
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
        let media: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, StatusCode::CREATED, "{media}");
        assert_eq!(media["metadata"]["width"], 2);
        assert_eq!(media["metadata"]["height"], 3);
        assert!(!media["file_name"].as_str().unwrap().contains(".."));
        let media_id = media["id"].as_str().unwrap();
        let path = std::path::Path::new(&directory).join(media["file_name"].as_str().unwrap());
        assert!(path.is_file());
        let (status, updated) = request(
            &blog,
            "PATCH",
            &format!("/api/admin/media/{media_id}"),
            Some(&root_token),
            json!({"title":"New title"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["alt"], "Original alt");
        assert_eq!(
            request(
                &blog,
                "DELETE",
                &format!("/api/admin/media/{media_id}"),
                Some(&root_token),
                json!({})
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
        assert!(path.is_file());
        assert!(
            request(
                &blog,
                "POST",
                &format!("/api/admin/media/{media_id}/restore"),
                Some(&root_token),
                json!({})
            )
            .await
            .0
            .is_success()
        );

        assert_eq!(
            request(
                &blog,
                "GET",
                &format!("/api/media/{media_id}"),
                None,
                json!({})
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        assert!(
            request(
                &blog,
                "PATCH",
                &format!("/api/admin/posts/{post_id}"),
                Some(&root_token),
                json!({"featured_image_id":media_id})
            )
            .await
            .0
            .is_success()
        );
        assert_eq!(
            request(
                &blog,
                "GET",
                &format!("/api/media/{media_id}"),
                None,
                json!({})
            )
            .await
            .0,
            StatusCode::OK
        );
        let response = blog
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/media/{media_id}/file"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        std::fs::remove_file(path).unwrap();
    }

    let (status, invalid_sale) = request(
        &router,
        "PUT",
        &format!("/api/admin/products/{product_id}/variants/{default_variant}"),
        Some(&root_token),
        json!({"sku":"SKU-1","variant_name":"Simple","price":"100.0000","sale_price":"101.0000"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid_sale}");
    let(status,invalid_user)=request(&router,"POST","/api/admin/users",Some(&root_token),json!({"username":" leading_space","email":"valid@example.test","password":"ValidPassword2026!"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid_user}");
    // WordPress importer writes article, whereas native CMS creation uses post.
    sqlx::query("UPDATE posts SET content_type='article' WHERE id=?")
        .bind(post_id)
        .execute(&pool)
        .await
        .unwrap();
    let (status, legacy) = request(&blog, "GET", "/api/posts", None, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{legacy}");
    assert!(
        legacy["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == post_id)
    );
    assert_eq!(
        request(
            &blog,
            "GET",
            &format!("/api/posts/{post_id}"),
            None,
            json!({})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, legacy_admin) = request(
        &blog,
        "GET",
        "/api/admin/posts",
        Some(&root_token),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{legacy_admin}");
    assert!(
        legacy_admin["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == post_id)
    );
    assert_eq!(
        request(
            &blog,
            "GET",
            &format!("/api/posts/{post_id}/comments"),
            None,
            json!({})
        )
        .await
        .0,
        StatusCode::OK
    );
    // A real blog-only database must support the shared domains without any commerce tables.
    let blog_name = format!("blog_http_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE DATABASE `{blog_name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&admin)
    .await
    .unwrap();
    let blog_pool = MySqlPoolOptions::new()
        .max_connections(3)
        .connect_with(options.database(&blog_name))
        .await
        .unwrap();
    run_profile(&blog_pool, SiteProfile::Blog).await.unwrap();
    seed(&blog_pool, "blog_admin", true).await;
    let blog_state = AppState::new(
        blog_pool.clone(),
        AuthSettings {
            jwt_secret: "test_only_secret_012345678901234567890123".into(),
            jwt_issuer: "Webshop".into(),
            jwt_audience: "Webshop API".into(),
            access_token_ttl_secs: 900,
            refresh_token_ttl_secs: 604800,
        },
    );
    let blog_only = create_router_for_profile(blog_state, SiteProfile::Blog);
    let blog_token = login(&blog_only, "blog_admin").await;
    for route in [
        "/api/admin/posts",
        "/api/admin/media",
        "/api/admin/terms",
        "/api/admin/seo",
        "/api/admin/settings",
        "/api/admin/users",
    ] {
        let (status, data) = request(&blog_only, "GET", route, Some(&blog_token), json!({})).await;
        assert_eq!(status, StatusCode::OK, "{route}: {data}");
    }
    for route in [
        "/api/products",
        "/api/admin/orders",
        "/api/admin/attributes",
    ] {
        assert_eq!(
            request(&blog_only, "GET", route, Some(&blog_token), json!({}))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }
    let (status, contract) = request(&blog_only, "GET", "/api/openapi.json", None, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(contract["paths"].get("/api/admin/users").is_some());
    blog_pool.close().await;
    sqlx::query(&format!("DROP DATABASE `{blog_name}`"))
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
