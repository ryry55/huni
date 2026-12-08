use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::json;

use crate::AppState;

/// GET /api/health — same shape as the Laravel original:
/// 200/503, `data.status` "ok"/"down", `data.database` naming the reason,
/// timezone announced because every penalty calculation depends on it.
pub async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let database = match sqlx::query("SELECT 1").fetch_one(&state.db).await {
        Ok(_) => "ok",
        Err(_) => "tidak_terjangkau",
    };
    let sehat = database == "ok";

    let now = chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(7 * 3600).unwrap());
    (
        if sehat {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(json!({
            "data": {
                "status": if sehat { "ok" } else { "down" },
                "database": database,
                "zona_waktu": "Asia/Jakarta",
                "waktu": now.to_rfc3339()
            }
        })),
    )
}
