use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

/// Error mapping is part of the contract (`technical.md` §6):
/// 23505 → 409, 23514 → 422, no row → 404, no permission → 403.
pub enum ApiError {
    NotFound,
    Unauthorized,
    BadRequest(String),
    Conflict,
    Unprocessable(String),
    Forbidden,
    Internal(sqlx::Error),
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        match &e {
            sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => Self::Conflict,
            sqlx::Error::Database(db) if db.code().as_deref() == Some("23514") => {
                Self::Unprocessable("constraint check failed".into())
            }
            sqlx::Error::RowNotFound => Self::NotFound,
            _ => Self::Internal(e),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::NotFound => (StatusCode::NOT_FOUND, "tidak_ditemukan"),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "sandi_salah"),
            Self::BadRequest(m) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "kode": "permintaan_salah", "pesan": m })),
                )
                    .into_response();
            }
            Self::Conflict => (StatusCode::CONFLICT, "duplikat"),
            Self::Unprocessable(m) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "kode": "validasi_gagal", "pesan": m })),
                )
                    .into_response();
            }
            Self::Forbidden => (StatusCode::FORBIDDEN, "tanpa_wewenang"),
            Self::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "kesalahan_server"),
        };
        (status, Json(json!({ "kode": code }))).into_response()
    }
}
