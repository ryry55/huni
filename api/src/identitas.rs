use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::json;

use crate::AppState;

/// GET /api/identitas-kos — the name on the door (public). Latest
/// `nama_kos` policy effective today; "Huni" when none exists.
pub async fn tampilkan(State(state): State<AppState>) -> impl IntoResponse {
    let hari = crate::tagihan::hari_ini();
    let nama: Option<String> = sqlx::query_scalar(
        "SELECT nilai FROM kebijakan_kos \
         WHERE tipe = 'nama_kos' AND berlaku_dari <= $1::date \
         ORDER BY berlaku_dari DESC LIMIT 1",
    )
    .bind(hari)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    let nama = nama
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Huni".to_string());

    (StatusCode::OK, Json(json!({ "data": { "nama": nama } })))
}
