use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

/// Auth endpoints speak Laravel's ValidationException shape
/// (`message` + `errors.email[]`) because the SPA reads `message`.
pub enum ApiError {
    KredensialSalah,
    BelumAktif,
    TooManyAttempts(i64),
    Unauthorized,
    Internal(sqlx::Error),
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, pesan) = match self {
            Self::KredensialSalah => (
                StatusCode::UNAUTHORIZED,
                "Email atau kata sandi salah.".into(),
            ),
            Self::BelumAktif => (
                StatusCode::FORBIDDEN,
                "Akun ini belum diaktifkan. Buka tautan aktivasi yang dikirim ke email Anda."
                    .into(),
            ),
            Self::TooManyAttempts(detik) => (StatusCode::TOO_MANY_REQUESTS, pesan_tunggu(detik)),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "Tidak terautentikasi.".into()),
            Self::Internal(e) => {
                tracing::error!("api internal: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Kesalahan server.".into(),
                )
            }
        };
        (
            status,
            Json(json!({ "message": pesan, "errors": { "email": [pesan] } })),
        )
            .into_response()
    }
}

/// Laravel PembatasMasuk::pesanTunggu wording, kept for screen parity.
fn pesan_tunggu(detik: i64) -> String {
    if detik < 60 {
        format!("Terlalu banyak percobaan masuk. Coba lagi dalam {detik} detik.")
    } else {
        format!(
            "Terlalu banyak percobaan masuk. Coba lagi dalam {} menit.",
            (detik + 59) / 60
        )
    }
}
