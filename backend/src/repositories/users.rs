use crate::{
    error::AppResult,
    models::users::{User, UserRole},
};
use sqlx::PgConnection;
use uuid::Uuid;

const USER_FILTER: &str =
    "($1::text IS NULL OR full_name ILIKE $1 OR email ILIKE $1 OR phone LIKE $2)";

pub async fn list(
    conn: &mut PgConnection,
    text: &Option<String>,
    phone: &Option<String>,
    per_page: i64,
    offset: i64,
) -> AppResult<(i64, Vec<User>)> {
    let (total,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM users WHERE {USER_FILTER}"
    )))
    .bind(text)
    .bind(phone)
    .fetch_one(&mut *conn)
    .await?;

    let items = sqlx::query_as::<_, User>(sqlx::AssertSqlSafe(format!(
        "SELECT * FROM users WHERE {USER_FILTER} ORDER BY created_at DESC LIMIT $3 OFFSET $4"
    )))
    .bind(text)
    .bind(phone)
    .bind(per_page)
    .bind(offset)
    .fetch_all(&mut *conn)
    .await?;
    Ok((total, items))
}

pub async fn role_for_update(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<UserRole>> {
    let current: Option<(UserRole,)> =
        sqlx::query_as("SELECT role FROM users WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(current.map(|(role,)| role))
}

pub async fn update_role(conn: &mut PgConnection, id: Uuid, role: UserRole) -> AppResult<User> {
    Ok(sqlx::query_as::<_, User>(
        "UPDATE users SET role = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(role)
    .fetch_one(&mut *conn)
    .await?)
}

pub async fn set_active(
    conn: &mut PgConnection,
    id: Uuid,
    active: bool,
) -> AppResult<Option<User>> {
    Ok(sqlx::query_as::<_, User>(
        "UPDATE users SET is_active = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(active)
    .fetch_optional(&mut *conn)
    .await?)
}

pub async fn revoke_refresh_tokens(conn: &mut PgConnection, user_id: Uuid) -> AppResult<()> {
    sqlx::query(
        "UPDATE auth_sessions SET revoked_at = COALESCE(revoked_at, now())
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = COALESCE(revoked_at, now())
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}
