use crate::{
    auth::extractor::AdminUser,
    error::AppResult,
    models::{
        mpesa::{MpesaAccount, UpdateMpesaAccount},
        payment::{Payment, PaymentStatus},
    },
    pagination::Page,
    repositories::payments::Filter,
    services::{mpesa_account, payments},
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post},
};
use serde::Deserialize;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/payments", get(list))
        .route("/payments/{id}/resolve", post(resolve))
        .route("/settings/mpesa", get(get_account).patch(update_account))
}

#[derive(Deserialize)]
struct Params {
    problem: Option<bool>,
    status: Option<PaymentStatus>,
    page: Option<i64>,
    per_page: Option<i64>,
}

async fn list(
    State(s): State<AppState>,
    _a: AdminUser,
    Query(p): Query<Params>,
) -> AppResult<Json<Page<Payment>>> {
    let filter = Filter {
        problem: p.problem.unwrap_or(false),
        status: p.status,
    };
    Ok(Json(
        payments::admin_list(&s.db, filter, p.page, p.per_page).await?,
    ))
}

#[derive(Deserialize, Default)]
struct Resolve {
    #[serde(default)]
    note: Option<String>,
}

async fn resolve(
    State(s): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(b): Json<Resolve>,
) -> AppResult<Json<Payment>> {
    Ok(Json(
        payments::resolve_review(&s.db, a.id, id, b.note).await?,
    ))
}

async fn get_account(State(s): State<AppState>, _a: AdminUser) -> AppResult<Json<MpesaAccount>> {
    Ok(Json(mpesa_account::get(&s.db).await?))
}

async fn update_account(
    State(s): State<AppState>,
    AdminUser(a): AdminUser,
    Json(req): Json<UpdateMpesaAccount>,
) -> AppResult<Json<MpesaAccount>> {
    Ok(Json(mpesa_account::update(&s.db, a.id, req).await?))
}
