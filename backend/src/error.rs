use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0} not found")]
    NotFound(&'static str),

    #[error("{0}")]
    Validation(String),

    #[error("authentication required or credentials invalid")]
    Unauthorized,

    #[error("you do not have permission to do that")]
    Forbidden,

    #[error("{0}")]
    Conflict(String),

    #[error("too many requests, retry in {retry_after_secs}s")]
    TooManyRequests { retry_after_secs: u64 },

    #[error(transparent)]
    Db(#[from] sqlx::Error),

    #[error(transparent)]
    Internal(#[from] anyhow::Error),

    #[error("{0}")]
    BadGateway(String),
}

impl AppError {
    fn status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            AppError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            AppError::Validation(_) => (StatusCode::UNPROCESSABLE_ENTITY, "validation_failed"),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            AppError::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            AppError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            AppError::TooManyRequests { .. } => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
            AppError::Db(_) | AppError::Internal(_) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
            },
            AppError::BadGateway(_) => (StatusCode::BAD_GATEWAY, "payment_provider_unavailable"),
        }
    }

    /// Turn a unique-constraint failure into a friendly Conflict; pass everything else through.
    pub fn on_unique(e: sqlx::Error, msg: &str) -> AppError {
        match &e {
            sqlx::Error::Database(db) if db.is_unique_violation() => AppError::Conflict(msg.into()),
            _ => AppError::Db(e),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code) = self.status_and_code();

        let message = match &self {
            // Log the detail, return a generic message.
            AppError::Db(e) => {
                tracing::error!(error = ?e, "database error");
                "something went wrong on our side".to_string()
            }
            AppError::Internal(e) => {
                tracing::error!(error = ?e, "internal error");
                "something went wrong on our side".to_string()
            }
            // Security-relevant rejections are worth a warning.
            AppError::Unauthorized | AppError::Forbidden | AppError::TooManyRequests { .. } => {
                tracing::warn!(code, "request rejected");
                self.to_string()
            }
            _ => {
                tracing::debug!(code, error = %self, "client error");
                self.to_string()
            }
        };

        let mut res = (
            status,
            Json(json!({ "error": { "code": code, "message": message } })),
        )
            .into_response();
        if let AppError::TooManyRequests { retry_after_secs } = &self {
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(*retry_after_secs));
        }
        res
    }
}

pub type AppResult<T> = Result<T, AppError>;
