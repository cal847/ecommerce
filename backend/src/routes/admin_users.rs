use crate::{
    auth::extractor::AdminUser,
    error::AppResult,
    models::users::{User, UserRole},
    pagination::Page,
    services,
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, patch},
};
use serde::Deserialize;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/users", get(list_users))
        .route("/users/{id}/role", patch(set_role))
        .route("/users/{id}/active", patch(set_active))
}

#[derive(Deserialize)]
struct UserListParams {
    q: Option<String>, // name, email or phone fragment
    page: Option<i64>,
    per_page: Option<i64>,
}

async fn list_users(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(p): Query<UserListParams>,
) -> AppResult<Json<Page<User>>> {
    Ok(Json(
        services::admin_users::list(&state, p.q, p.page, p.per_page).await?,
    ))
}

#[derive(Deserialize)]
struct SetRole {
    role: UserRole,
}

async fn set_role(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<SetRole>,
) -> AppResult<Json<User>> {
    Ok(Json(
        services::admin_users::set_role(&state, &admin, id, req.role).await?,
    ))
}

#[derive(Deserialize)]
struct SetActive {
    is_active: bool,
}

async fn set_active(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<SetActive>,
) -> AppResult<Json<User>> {
    Ok(Json(
        services::admin_users::set_active(&state, &admin, id, req.is_active).await?,
    ))
}
