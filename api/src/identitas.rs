use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::json;

use crate::AppState;

/// GET /api/identitas-kos — the name on the door (public, requirement point 37).
/// Fallback kos name if the table has no row yet.
pub async fn tampilkan(State(state): State<AppState>) -> impl IntoResponse {
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT nama_kos FROM kebijakan_kos WHERE dimensi = 'nama_kos' ORDER BY berlaku_dari DESC LIMIT 1",
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    let nama = row.map(|r| r.0).unwrap_or_else(|| "Kos Huni".to_string());
    (StatusCode::OK, Json(json!({ "nama_kos": nama })))
}
