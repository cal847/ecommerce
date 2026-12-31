use crate::{
    error::AppResult,
    models::users::{User, UserRole},
};
use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

pub enum Rotation {
    Rotated {
        user_id: Uuid,
        session_id: Uuid,
        role: UserRole,
    },
    Reused,
    Invalid,
}

#[derive(sqlx::FromRow, serde::Serialize)]
pub struct SessionInfo {
    pub id: Uuid,
    pub user_agent: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: DateTime<Utc>,
}

pub async fn create_session(
    db: &PgPool,
    user_id: Uuid,
    session_id: Uuid,
    user_agent: Option<&str>,
    token_hash: &str,
) -> AppResult<()> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO auth_sessions (id, user_id, user_agent)
         VALUES ($1, $2, $3)",
    )
    .bind(session_id)
    .bind(user_id)
    .bind(user_agent)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO refresh_tokens (user_id, session_id, token_hash, expires_at)
         VALUES ($1, $2, $3, now() + interval '30 days')",
    )
    .bind(user_id)
    .bind(session_id)
    .bind(token_hash)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct RefreshRow {
    user_id: Uuid,
    session_id: Uuid,
    token_revoked_at: Option<DateTime<Utc>>,
    expires_at: DateTime<Utc>,
    session_revoked_at: Option<DateTime<Utc>>,
    is_active: bool,
    role: UserRole,
}

pub async fn rotate_refresh_token(
    db: &PgPool,
    hash: &str,
    replacement_hash: &str,
) -> AppResult<Rotation> {
    let mut tx = db.begin().await?;
    let row: Option<RefreshRow> = sqlx::query_as(
        "SELECT rt.user_id, rt.session_id,
                rt.revoked_at AS token_revoked_at,
                rt.expires_at,
                s.revoked_at AS session_revoked_at,
                u.is_active, u.role
         FROM refresh_tokens rt
         JOIN auth_sessions s ON s.id = rt.session_id
         JOIN users u ON u.id = rt.user_id
         WHERE rt.token_hash = $1
         FOR UPDATE OF rt, s",
    )
    .bind(hash)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(RefreshRow{user_id, session_id, token_revoked_at, expires_at, session_revoked_at, is_active, role}) = row
    else {
        tx.commit().await?;
        return Ok(Rotation::Invalid);
    };

    if session_revoked_at.is_some() || !is_active {
        tx.commit().await?;
        return Ok(Rotation::Invalid);
    }

    if token_revoked_at.is_some() {
        sqlx::query(
            "UPDATE auth_sessions SET revoked_at = COALESCE(revoked_at, now()) WHERE id = $1",
        )
        .bind(session_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE refresh_tokens SET revoked_at = COALESCE(revoked_at, now()) WHERE session_id = $1")
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(Rotation::Reused);
    }

    if expires_at <= Utc::now() {
        tx.commit().await?;
        return Ok(Rotation::Invalid);
    }

    sqlx::query("UPDATE refresh_tokens SET revoked_at = now() WHERE token_hash = $1")
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE auth_sessions SET last_used_at = now() WHERE id = $1")
        .bind(session_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO refresh_tokens (user_id, session_id, token_hash, expires_at)
         VALUES ($1, $2, $3, now() + interval '30 days')",
    )
    .bind(user_id)
    .bind(session_id)
    .bind(replacement_hash)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Rotation::Rotated {
        user_id,
        session_id,
        role,
    })
}

pub async fn require_role(db: &PgPool, user_id: Uuid) -> AppResult<Option<(UserRole, bool)>> {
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
        "UPDATE auth_sessions s SET revoked_at = COALESCE(s.revoked_at, now())
         FROM refresh_tokens rt
         WHERE rt.token_hash = $1 AND s.id = rt.session_id",
    )
    .bind(hash)
    .execute(db)
    .await?;
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = COALESCE(revoked_at, now())
         WHERE session_id = (SELECT session_id FROM refresh_tokens WHERE token_hash = $1)",
    )
    .bind(hash)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn is_session_active(db: &PgPool, user_id: Uuid, session_id: Uuid) -> AppResult<bool> {
    let active = sqlx::query_scalar::<_, Uuid>(
        "UPDATE auth_sessions SET last_used_at = now()
         WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL
           AND EXISTS (SELECT 1 FROM users WHERE id = $2 AND is_active)
         RETURNING id",
    )
    .bind(session_id)
    .bind(user_id)
    .fetch_optional(db)
    .await?
    .is_some();
    Ok(active)
}

pub async fn list_sessions(db: &PgPool, user_id: Uuid) -> AppResult<Vec<SessionInfo>> {
    Ok(sqlx::query_as(
        "SELECT id, user_agent, created_at, last_used_at FROM auth_sessions
         WHERE user_id = $1 AND revoked_at IS NULL
           AND EXISTS (
               SELECT 1 FROM refresh_tokens rt
               WHERE rt.session_id = auth_sessions.id
                 AND rt.revoked_at IS NULL AND rt.expires_at > now()
           )
         ORDER BY last_used_at DESC",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?)
}

pub async fn revoke_session(db: &PgPool, user_id: Uuid, session_id: Uuid) -> AppResult<bool> {
    let result = sqlx::query(
        "UPDATE auth_sessions SET revoked_at = COALESCE(revoked_at, now())
         WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
    )
    .bind(session_id)
    .bind(user_id)
    .execute(db)
    .await?;
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = COALESCE(revoked_at, now())
         WHERE session_id = $1 AND revoked_at IS NULL",
    )
    .bind(session_id)
    .execute(db)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn revoke_all_sessions(conn: &mut PgConnection, user_id: Uuid) -> AppResult<()> {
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

pub async fn create_email_verification_token(
    db: &PgPool,
    user_id: Uuid,
    hash: &str,
) -> AppResult<()> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE email_verification_tokens SET used_at = now()
         WHERE user_id = $1 AND used_at IS NULL",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO email_verification_tokens (user_id, token_hash, expires_at)
         VALUES ($1, $2, now() + interval '24 hours')",
    )
    .bind(user_id)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn verify_email(db: &PgPool, hash: &str) -> AppResult<bool> {
    let mut tx = db.begin().await?;
    let user_id: Option<Uuid> = sqlx::query_scalar(
        "UPDATE email_verification_tokens SET used_at = now()
         WHERE token_hash = $1 AND used_at IS NULL AND expires_at > now()
         RETURNING user_id",
    )
    .bind(hash)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(user_id) = user_id {
        sqlx::query(
            "UPDATE users SET email_verified_at = COALESCE(email_verified_at, now())
             WHERE id = $1",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    } else {
        tx.commit().await?;
        Ok(false)
    }
}

pub async fn create_password_reset_token(db: &PgPool, user_id: Uuid, hash: &str) -> AppResult<()> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE password_reset_tokens SET used_at = now()
         WHERE user_id = $1 AND used_at IS NULL",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO password_reset_tokens (user_id, token_hash, expires_at)
         VALUES ($1, $2, now() + interval '30 minutes')",
    )
    .bind(user_id)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn reset_password(db: &PgPool, hash: &str, password_hash: &str) -> AppResult<bool> {
    let mut tx = db.begin().await?;
    let user_id: Option<Uuid> =
        sqlx::query_scalar("SELECT user_id FROM password_reset_tokens WHERE token_hash = $1")
            .bind(hash)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(user_id) = user_id else {
        tx.commit().await?;
        return Ok(false);
    };
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await?;
    let consumed: Option<Uuid> = sqlx::query_scalar(
        "UPDATE password_reset_tokens SET used_at = now()
         WHERE token_hash = $1 AND user_id = $2 AND used_at IS NULL AND expires_at > now()
         RETURNING user_id",
    )
    .bind(hash)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;
    if consumed.is_some() {
        sqlx::query("UPDATE users SET password_hash = $2, updated_at = now() WHERE id = $1")
            .bind(user_id)
            .bind(password_hash)
            .execute(&mut *tx)
            .await?;
        revoke_all_sessions(&mut tx, user_id).await?;
        sqlx::query(
            "UPDATE password_reset_tokens SET used_at = COALESCE(used_at, now())
             WHERE user_id = $1",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    } else {
        tx.commit().await?;
        Ok(false)
    }
}

pub async fn cleanup_auth_tokens(db: &PgPool) -> AppResult<u64> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "UPDATE auth_sessions s SET revoked_at = now()
         WHERE s.revoked_at IS NULL AND NOT EXISTS (
             SELECT 1 FROM refresh_tokens rt
             WHERE rt.session_id = s.id AND rt.revoked_at IS NULL AND rt.expires_at > now()
         )",
    )
    .execute(&mut *tx)
    .await?;
    let deleted =
        sqlx::query("DELETE FROM refresh_tokens WHERE expires_at < now() - interval '90 days'")
            .execute(&mut *tx)
            .await?
            .rows_affected();
    sqlx::query(
        "DELETE FROM email_verification_tokens
         WHERE expires_at < now() - interval '7 days' OR used_at < now() - interval '7 days'",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM password_reset_tokens
         WHERE expires_at < now() - interval '7 days' OR used_at < now() - interval '7 days'",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM auth_sessions s
         WHERE s.revoked_at < now() - interval '90 days'
           AND NOT EXISTS (SELECT 1 FROM refresh_tokens rt WHERE rt.session_id = s.id)",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(deleted)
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
                "INSERT INTO users (email, email_verified_at, full_name)
                 VALUES ($1, now(), $2) RETURNING *",
            )
            .bind(email)
            .bind(name)
            .fetch_one(&mut *conn)
            .await?
        }
    };
    sqlx::query(
        "UPDATE users SET email_verified_at = COALESCE(email_verified_at, now()) WHERE id = $1",
    )
    .bind(user.id)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO oauth_identities (user_id, provider, provider_user_id, email)
         VALUES ($1, 'google', $2, $3)",
    )
    .bind(user.id)
    .bind(subject)
    .bind(email)
    .execute(&mut *conn)
    .await?;
    find_user_connection(conn, user.id)
        .await?
        .ok_or(crate::error::AppError::NotFound("User"))
}

async fn find_by_email_connection(conn: &mut PgConnection, email: &str) -> AppResult<Option<User>> {
    Ok(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE email = $1")
            .bind(email)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

async fn find_user_connection(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<User>> {
    Ok(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?,
    )
}
