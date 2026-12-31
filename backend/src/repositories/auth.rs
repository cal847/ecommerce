use crate::{error::AppResult, models::users::User};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

pub async fn insert_refresh_token(db: &PgPool, user_id: Uuid, token_hash: &str) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO refresh_tokens (user_id, token_hash, expires_at)
         VALUES ($1, $2, now() + interval '30 days')",
    )
    .bind(user_id)
    .bind(token_hash)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn require_role(
    db: &PgPool,
    user_id: Uuid,
) -> AppResult<Option<(crate::models::users::UserRole, bool)>> {
    Ok(
        sqlx::query_as("SELECT role, is_active FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn find_user(db: &PgPool, id: Uuid) -> AppResult<Option<User>> {
    Ok(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn find_active_user(db: &PgPool, id: Uuid) -> AppResult<Option<User>> {
    Ok(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1 AND is_active")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn find_by_email(db: &PgPool, email: &str) -> AppResult<Option<User>> {
    Ok(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE email = $1")
            .bind(email)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn find_by_phone(db: &PgPool, phone: &str) -> AppResult<Option<User>> {
    Ok(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE phone = $1")
            .bind(phone)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn find_google_user(db: &PgPool, subject: &str) -> AppResult<Option<User>> {
    Ok(sqlx::query_as::<_, User>(
        "SELECT u.* FROM users u
         JOIN oauth_identities o ON o.user_id = u.id
         WHERE o.provider = 'google' AND o.provider_user_id = $1",
    )
    .bind(subject)
    .fetch_optional(db)
    .await?)
}

pub async fn register_user(
    db: &PgPool,
    phone: &str,
    email: &Option<String>,
    hash: &str,
    full_name: &str,
) -> Result<User, sqlx::Error> {
    sqlx::query_as::<_, User>(
        "INSERT INTO users (phone, email, password_hash, full_name)
         VALUES ($1, $2, $3, $4) RETURNING *",
    )
    .bind(phone)
    .bind(email)
    .bind(hash)
    .bind(full_name)
    .fetch_one(db)
    .await
}

pub async fn revoke_refresh_token(db: &PgPool, hash: &str) -> AppResult<()> {
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = now() WHERE token_hash = $1 AND revoked_at IS NULL",
    )
    .bind(hash)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn rotate_refresh_token(db: &PgPool, hash: &str) -> AppResult<Option<Uuid>> {
    let row: Option<(Uuid,)> = sqlx::query_as(
        "UPDATE refresh_tokens SET revoked_at = now()
         WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > now()
         RETURNING user_id",
    )
    .bind(hash)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(id,)| id))
}

pub async fn link_google_user(
    conn: &mut PgConnection,
    email: &str,
    name: &Option<String>,
    subject: &str,
) -> AppResult<User> {
    let existing = find_by_email_connection(conn, email).await?;
    let user = match existing {
        Some(user) => user,
        None => {
            sqlx::query_as::<_, User>(
                "INSERT INTO users (email, full_name) VALUES ($1, $2) RETURNING *",
            )
            .bind(email)
            .bind(name)
            .fetch_one(&mut *conn)
            .await?
        }
    };
    sqlx::query(
        "INSERT INTO oauth_identities (user_id, provider, provider_user_id, email)
         VALUES ($1, 'google', $2, $3)",
    )
    .bind(user.id)
    .bind(subject)
    .bind(email)
    .execute(&mut *conn)
    .await?;
    Ok(user)
}

async fn find_by_email_connection(conn: &mut PgConnection, email: &str) -> AppResult<Option<User>> {
    Ok(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE email = $1")
            .bind(email)
            .fetch_optional(&mut *conn)
            .await?,
    )
}
