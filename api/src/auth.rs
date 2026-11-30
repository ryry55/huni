use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use bcrypt::verify;
use serde::Deserialize;
use serde_json::json;

use crate::AppState;
use crate::error::ApiError;

/// Bearer token = SHA-256 of the plaintext, stored in personal_access_tokens.token
/// (same convention as the Laravel original's TokenAkun, SHA-256 stored, never logged).
pub fn hash_token(plain: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(plain.as_bytes());
    format!("{:x}", h.finalize())
}

#[derive(Deserialize)]
pub struct MasukBody {
    email: String,
    password: String,
}

/// POST /api/login — email+password, bcrypt check, token row written, token returned.
pub async fn masuk(
    State(state): State<AppState>,
    Json(body): Json<MasukBody>,
) -> Result<impl IntoResponse, ApiError> {
    let user: Option<(i64, String, String)> =
        sqlx::query_as("SELECT id, password, peran FROM users WHERE email = $1")
            .bind(&body.email)
            .fetch_optional(&state.db)
            .await?;

    let (id, hash, peran) = match user {
        Some(u) => u,
        None => {
            // Same wordless 401 for wrong email and wrong password (no account oracle).
            return Err(ApiError::Unauthorized);
        }
    };

    if !verify(&body.password, &hash).unwrap_or(false) {
        return Err(ApiError::Unauthorized);
    }

    let plain = format!("huni_{}", uuid::Uuid::new_v4());
    let token = hash_token(&plain);

    sqlx::query(
        "INSERT INTO personal_access_tokens (tokenable_type, tokenable_id, name, token, abilities, created_at, updated_at) \
         VALUES ('user', $1, 'huni-api', $2, '[\"*\"]', now(), now())",
    )
    .bind(id)
    .bind(&token)
    .execute(&state.db)
    .await?;

    Ok((
        StatusCode::OK,
        Json(json!({ "token": plain, "peran": peran, "email": body.email })),
    ))
}

/// POST /api/logout — delete the caller's token row.
pub async fn keluar(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    if let Some(plain) = bearer(&headers) {
        sqlx::query("DELETE FROM personal_access_tokens WHERE token = $1")
            .bind(hash_token(&plain))
            .execute(&state.db)
            .await?;
    }
    Ok((StatusCode::OK, Json(json!({ "pesan": "keluar" }))))
}

/// GET /api/me — the caller's id, name, email, peran.
pub async fn saya(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let plain = bearer(&headers).ok_or(ApiError::Unauthorized)?;
    let token = hash_token(&plain);

    let row: Option<(i64, String, String, String)> = sqlx::query_as(
        "SELECT u.id, u.name, u.email, u.peran \
         FROM personal_access_tokens t JOIN users u ON u.id = t.tokenable_id \
         WHERE t.token = $1 AND t.tokenable_type = 'user'",
    )
    .bind(&token)
    .fetch_optional(&state.db)
    .await?;

    match row {
        Some((id, name, email, peran)) => Ok((
            StatusCode::OK,
            Json(json!({ "id": id, "nama": name, "email": email, "peran": peran })),
        )),
        None => Err(ApiError::Unauthorized),
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let v = v.strip_prefix("Bearer ")?;
    Some(v.to_string())
}
