use crate::{
    audit,
    auth::extractor::AdminUser,
    error::{AppError, AppResult},
    models::users::{User, UserRole},
    normalize_phone_no,
    pagination::{Page, clamp, like_pattern},
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, patch},
};
use serde::Deserialize;
use serde_json::json;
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
    let (page, per_page) = clamp(p.page, p.per_page);
    let q =
        p.q.as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| &q[..q.len().min(100)]);
    // Admins type 0712...; the DB stores 254712...
    let text = q.map(like_pattern);
    let phone_q =
        q.map(|q| like_pattern(&normalize_phone_no::normalize(q).unwrap_or_else(|| q.to_string())));

    const FILTER: &str =
        "($1::text IS NULL OR full_name ILIKE $1 OR email ILIKE $1 OR phone LIKE $2)";

    let (total,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM users WHERE {FILTER}"
    )))
    .bind(&text)
    .bind(&phone_q)
    .fetch_one(&state.db)
    .await?;

    let items = sqlx::query_as::<_, User>(sqlx::AssertSqlSafe(format!(
        "SELECT * FROM users WHERE {FILTER} ORDER BY created_at DESC LIMIT $3 OFFSET $4"
    )))
    .bind(&text)
    .bind(&phone_q)
    .bind(per_page)
    .bind((page - 1) * per_page)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(Page {
        items,
        page,
        per_page,
        total,
    }))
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
    if id == admin.id {
        return Err(AppError::Validation(
            "you cannot change your own role".into(),
        ));
    }
    let mut tx = state.db.begin().await?;

    let current: Option<(UserRole,)> =
        sqlx::query_as("SELECT role FROM users WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (old_role,) = current.ok_or(AppError::NotFound("user"))?;
    if old_role == req.role {
        return Err(AppError::Conflict("user already has that role".into()));
    }

    let user = sqlx::query_as::<_, User>(
        "UPDATE users SET role = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(req.role)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;

    audit::record(
        &mut *tx,
        Some(admin.id),
        "user.role_changed",
        Some(("user", id.to_string())),
        json!({ "from": old_role, "to": req.role }),
    )
    .await?;
    tx.commit().await?;

    tracing::info!(actor = %admin.id, target = %id, from = ?old_role, to = ?req.role, "user role changed");
    Ok(Json(user))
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
    if id == admin.id {
        return Err(AppError::Validation(
            "you cannot deactivate your own account".into(),
        ));
    }
    let mut tx = state.db.begin().await?;
    let user = sqlx::query_as::<_, User>(
        "UPDATE users SET is_active = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(req.is_active)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::NotFound("user"))?;

    if !req.is_active {
        sqlx::query("UPDATE refresh_tokens SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL")
            .bind(id).execute(&mut *tx).await?;
    }
    audit::record(
        &mut *tx,
        Some(admin.id),
        "user.active_changed",
        Some(("user", id.to_string())),
        json!({ "is_active": req.is_active }),
    )
    .await?;
    tx.commit().await?;

    tracing::info!(actor = %admin.id, target = %id, is_active = req.is_active, "user active flag changed");
    Ok(Json(user))
}
