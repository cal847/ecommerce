use crate::{
    audit,
    auth::extractor::AuthUser,
    error::{AppError, AppResult},
    models::users::{User, UserRole},
    normalize_phone_no,
    pagination::{Page, clamp, like_pattern},
    repositories,
    state::AppState,
};
use serde_json::json;
use uuid::Uuid;

pub async fn list(
    state: &AppState,
    query: Option<String>,
    page: Option<i64>,
    per_page: Option<i64>,
) -> AppResult<Page<User>> {
    let (page, per_page) = clamp(page, per_page);
    let query = query
        .as_deref()
        .map(str::trim)
        .filter(|query| !query.is_empty())
        .map(|query| &query[..query.len().min(100)]);
    let text = query.map(like_pattern);
    let phone = query.map(|query| {
        like_pattern(&normalize_phone_no::normalize(query).unwrap_or_else(|| query.to_string()))
    });

    let mut conn = state.db.acquire().await?;
    let (total, items) =
        repositories::users::list(&mut conn, &text, &phone, per_page, (page - 1) * per_page)
            .await?;
    Ok(Page {
        items,
        page,
        per_page,
        total,
    })
}

pub async fn set_role(
    state: &AppState,
    admin: &AuthUser,
    id: Uuid,
    role: UserRole,
) -> AppResult<User> {
    if id == admin.id {
        return Err(AppError::Validation(
            "you cannot change your own role".into(),
        ));
    }

    let mut tx = state.db.begin().await?;
    let old_role = repositories::users::role_for_update(&mut tx, id)
        .await?
        .ok_or(AppError::NotFound("user"))?;
    if old_role == role {
        return Err(AppError::Conflict("user already has that role".into()));
    }
    if old_role == UserRole::Rider   // for set_active: also require `!req.is_active`
        && repositories::deliveries::has_active_for_rider(&mut *tx, id).await?
    {
        return Err(AppError::Conflict(
            "this rider has active deliveries; reassign them first".into(),
        ));
    }

    let user = repositories::users::update_role(&mut tx, id, role).await?;
    repositories::users::revoke_refresh_tokens(&mut tx, id).await?;
    audit::record(
        &mut *tx,
        Some(admin.id),
        "user.role_changed",
        Some(("user", id.to_string())),
        json!({ "from": old_role, "to": role }),
    )
    .await?;
    tx.commit().await?;
    tracing::info!(actor = %admin.id, target = %id, from = ?old_role, to = ?role, "user role changed");
    Ok(user)
}

pub async fn set_active(
    state: &AppState,
    admin: &AuthUser,
    id: Uuid,
    active: bool,
) -> AppResult<User> {
    if id == admin.id {
        return Err(AppError::Validation(
            "you cannot deactivate your own account".into(),
        ));
    }

    let mut tx = state.db.begin().await?;
    if !active && repositories::deliveries::has_active_for_rider(&mut *tx, id).await? {
        return Err(AppError::Conflict(
            "this rider has active deliveries; reassign them first".into(),
        ));
    }
    let user = repositories::users::set_active(&mut tx, id, active)
        .await?
        .ok_or(AppError::NotFound("user"))?;
    if !active {
        repositories::users::revoke_refresh_tokens(&mut tx, id).await?;
    }
    audit::record(
        &mut *tx,
        Some(admin.id),
        "user.active_changed",
        Some(("user", id.to_string())),
        json!({ "is_active": active }),
    )
    .await?;
    tx.commit().await?;
    tracing::info!(actor = %admin.id, target = %id, is_active = active, "user active flag changed");
    Ok(user)
}
