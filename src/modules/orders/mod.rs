//! Order HTTP APIs separate customer reads from privileged, idempotent manual financial commands.
mod dto;
mod service;
use crate::shared::http::Payload;
use crate::{
    app_state::AppState,
    modules::{
        accounts::{
            dto::{Page, Pagination},
            service::permission,
        },
        auth::middleware::{AuthenticatedUser, authenticate_with_app_state},
    },
    shared::error::AppError,
};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    middleware,
    routing::{get, post},
};
use dto::*;
use serde_json::Value;

/// Mount shop-only orders; self-service paths always derive owner from authenticated identity.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/admin/orders", get(list).post(create))
        .route("/api/admin/orders/stats", get(stats))
        .route("/api/admin/orders/{id}", get(detail))
        .route("/api/admin/orders/{id}/transition", post(transition))
        .route("/api/admin/orders/{id}/notes", get(notes).post(add_note))
        .route(
            "/api/admin/orders/{id}/payments",
            get(payments).post(record_payment),
        )
        .route(
            "/api/admin/orders/{id}/shipments",
            get(shipments).post(record_shipment),
        )
        .route(
            "/api/admin/orders/{id}/refunds",
            get(refunds).post(record_refund),
        )
        .route("/api/admin/orders/{id}/items", get(items).post(add_item))
        .route("/api/admin/orders/{id}/addresses", get(addresses))
        .route(
            "/api/admin/orders/{id}/adjustments",
            get(adjustments).post(add_adjustment),
        )
        .route(
            "/api/admin/orders/{id}/coupons",
            get(coupons).post(add_coupon),
        )
        .route(
            "/api/admin/orders/{id}/addresses/{kind}",
            axum::routing::put(write_address),
        )
        .route(
            "/api/admin/orders/{id}/items/{item}",
            axum::routing::patch(change_quantity).delete(delete_item),
        )
        .route(
            "/api/admin/orders/{id}/refunds/{refund}/items",
            get(refund_items),
        )
        .route(
            "/api/admin/orders/{id}/adjustments/{child}",
            axum::routing::delete(delete_adjustment),
        )
        .route(
            "/api/admin/orders/{id}/coupons/{child}",
            axum::routing::delete(delete_coupon),
        )
        .route(
            "/api/admin/orders/{id}/shipments/{shipment}/transition",
            post(deliver),
        )
        .route("/api/me/orders", get(my_orders))
        .route("/api/me/orders/{id}", get(my_order))
        .route("/api/me/orders/{id}/cancel", post(cancel))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
/// List orders owned by the authenticated customer only.
async fn my_orders(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(page): Query<OrderFilter>,
) -> Result<Json<Page>, AppError> {
    Ok(Json(service::list(&state.db, page, Some(actor.id)).await?))
}
/// Read an owned order without exposing internal notes or transaction IDs.
async fn my_order(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(service::read(&state.db, id, Some(actor.id)).await?))
}
/// Cancel only a self-owned unpaid order from an allowed state.
async fn cancel(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Transition>,
) -> Result<Json<Value>, AppError> {
    if input.status != "cancelled" {
        return Err(AppError::BadRequest(
            "Only cancellation is permitted".into(),
        ));
    }
    Ok(Json(
        service::transition(&state.db, id, input, Some(actor.id)).await?,
    ))
}
/// Read administrative order headers with safe pagination and decimal projection.
async fn list(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(filter): Query<OrderFilter>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(service::list(&state.db, filter, None).await?))
}
/// Return aggregate order counts and totals grouped by order status for administration dashboards.
async fn stats(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(service::stats(&state.db).await?))
}
/// Read complete bounded administrative snapshot collections.
async fn detail(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(service::read(&state.db, id, None).await?))
}
/// Create an idempotent draft with server-priced lines and no external payment side effects.
async fn create(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(input): Payload<NewOrder>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok((
        StatusCode::CREATED,
        Json(service::create(&state.db, actor.id, input).await?),
    ))
}
/// Apply a guarded administrative state transition.
async fn transition(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Transition>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok(Json(service::transition(&state.db, id, input, None).await?))
}
/// Append immutable note content rather than overwriting financial command history.
async fn add_note(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Note>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok((
        StatusCode::CREATED,
        Json(service::note(&state.db, id, actor.id, input).await?),
    ))
}
/// Record a received manual payment; no payment gateway is invoked.
async fn record_payment(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Payment>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "payments.manage").await?;
    Ok(Json(
        service::payment(&state.db, id, actor.id, input).await?,
    ))
}
/// Record a manual whole-order shipment without contacting a carrier.
async fn record_shipment(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Shipment>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "shipments.manage").await?;
    Ok(Json(
        service::shipment(&state.db, id, actor.id, input).await?,
    ))
}
/// Record an idempotent manual refund bounded by collected funds and item allocation.
async fn record_refund(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Refund>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "refunds.manage").await?;
    Ok(Json(service::refund(&state.db, id, actor.id, input).await?))
}

/// Read the order's items collection using bounded administrative pagination.
async fn items(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(
        service::child(&state.db, id, "items", page, None).await?,
    ))
}

/// Read the order's addresses collection using bounded administrative pagination.
async fn addresses(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(
        service::child(&state.db, id, "addresses", page, None).await?,
    ))
}

/// Read the order's adjustments collection using bounded administrative pagination.
async fn adjustments(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(
        service::child(&state.db, id, "adjustments", page, None).await?,
    ))
}

/// Read the order's coupons collection using bounded administrative pagination.
async fn coupons(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(
        service::child(&state.db, id, "coupons", page, None).await?,
    ))
}

/// Read the order's notes collection using bounded administrative pagination.
async fn notes(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(
        service::child(&state.db, id, "notes", page, None).await?,
    ))
}

/// Read the order's payments collection using bounded administrative pagination.
async fn payments(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(
        service::child(&state.db, id, "payments", page, None).await?,
    ))
}

/// Read the order's shipments collection using bounded administrative pagination.
async fn shipments(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(
        service::child(&state.db, id, "shipments", page, None).await?,
    ))
}

/// Read the order's refunds collection using bounded administrative pagination.
async fn refunds(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(
        service::child(&state.db, id, "refunds", page, None).await?,
    ))
}

/// Replace one draft billing/shipping snapshot under its owning order lock.
async fn write_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, kind)): Path<(u64, String)>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok(Json(service::address(&state.db, id, &kind, value).await?))
}
/// Change the quantity of an unpaid draft line and recalculate totals exactly.
async fn change_quantity(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, item)): Path<(u64, u64)>,
    Payload(value): Payload<Quantity>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok(Json(
        service::quantity(&state.db, id, item, Some(&value.quantity)).await?,
    ))
}
/// Delete only an unpaid draft line, never a paid historical snapshot.
async fn delete_item(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, item)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok(Json(service::quantity(&state.db, id, item, None).await?))
}
/// Record a manual draft fee and recalculate order totals.
async fn add_adjustment(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok(Json(
        service::adjustment(&state.db, id, "adjustments", value).await?,
    ))
}
/// Record a manual draft coupon snapshot without pretending to evaluate a missing coupon catalog.
async fn add_coupon(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok(Json(
        service::adjustment(&state.db, id, "coupons", value).await?,
    ))
}
/// Read allocations for a refund belonging to the requested order.
async fn refund_items(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, refund)): Path<(u64, u64)>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "orders.view").await?;
    Ok(Json(
        service::refund_items(&state.db, id, refund, page).await?,
    ))
}

/// Add a server-priced variant snapshot to an unpaid draft.
async fn add_item(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Item>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok(Json(service::add_item(&state.db, id, input).await?))
}
/// Delete a manual draft fee and recalculate exact totals.
async fn delete_adjustment(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, child)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok(Json(
        service::remove_adjustment(&state.db, id, "adjustments", child).await?,
    ))
}
/// Delete a manual draft coupon snapshot and recalculate totals.
async fn delete_coupon(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, child)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "orders.manage").await?;
    Ok(Json(
        service::remove_adjustment(&state.db, id, "coupons", child).await?,
    ))
}
/// Record whole-order delivery without editing the historical shipping cost.
async fn deliver(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, shipment)): Path<(u64, u64)>,
    Payload(input): Payload<Transition>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "shipments.manage").await?;
    Ok(Json(
        service::deliver(&state.db, id, shipment, input).await?,
    ))
}
