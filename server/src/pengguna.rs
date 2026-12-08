//! Pengguna extractor + peran/wewenang gates — Laravel middleware parity.
//!
//! Laravel chains three middleware on every route (`auth:sanctum`,
//! `WajibGantiSandi`, `peran:…` / `wewenang:…`). In axum one extractor is the
//! idiomatic equivalent; every future endpoint reuses it.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{AppState, BarisUser};

/// Laravel `WajibGantiSandi`: 403 + kode, not a plain error — the SPA uses the
/// code to redirect to the change-password screen.
fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    crate::hex(h.finalize().as_ref())
}

pub struct Pengguna {
    pub user: BarisUser,
    pub token_id: i64,
}

/// Auth tanpa gerbang `wajib_ganti_sandi` — rute yang harus tetap terbuka
/// saat akun ditahan (notifikasi, ganti sandi, PDP). Laravel mendaftarkan
/// rute-rute itu DI LUAR middleware WajibGantiSandi.
pub struct PenggunaAuth {
    pub user: BarisUser,
    pub token_id: i64,
}

impl FromRequestParts<AppState> for PenggunaAuth {
    type Rejection = (axum::http::StatusCode, axum::Json<serde_json::Value>);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let v = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .map(|s| s.to_string())
            .ok_or_else(belum_masuk)?;

        let (id, acak) = v
            .split_once('|')
            .and_then(|(i, r)| Some((i.parse().ok()?, r))) // id parsed, rest kept
            .ok_or_else(belum_masuk)?;

        let user: Option<BarisUser> = sqlx::query_as(
            "SELECT u.id, u.name, u.email, u.password, u.peran, u.penghuni_id, u.pemilik_id, u.wajib_ganti_sandi, u.email_verified_at \
             FROM personal_access_tokens t JOIN users u ON u.id = t.tokenable_id \
             WHERE t.id = $1 AND t.token = $2 AND t.tokenable_type = 'App\\Models\\User' \
               AND (t.expires_at IS NULL OR t.expires_at > now())",
        )
        .bind(id)
        .bind(sha256_hex(acak))
        .fetch_optional(&state.db)
        .await
        .map_err(|_| dalam())?;

        Ok(PenggunaAuth {
            user: user.ok_or_else(belum_masuk)?,
            token_id: id,
        })
    }
}

impl FromRequestParts<AppState> for Pengguna {
    type Rejection = (axum::http::StatusCode, axum::Json<serde_json::Value>);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = PenggunaAuth::from_request_parts(parts, state).await?;

        if auth.user.wajib_ganti_sandi {
            return Err((
                axum::http::StatusCode::FORBIDDEN,
                axum::Json(json!({
                    "message": "Kata sandi akun ini harus diganti sebelum aplikasi bisa dipakai.",
                    "kode": "wajib_ganti_sandi"
                })),
            ));
        }

        Ok(Pengguna {
            user: auth.user,
            token_id: auth.token_id,
        })
    }
}

fn belum_masuk() -> (axum::http::StatusCode, axum::Json<serde_json::Value>) {
    (
        axum::http::StatusCode::UNAUTHORIZED,
        axum::Json(json!({ "message": "Unauthenticated." })),
    )
}

fn dalam() -> (axum::http::StatusCode, axum::Json<serde_json::Value>) {
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        axum::Json(json!({ "message": "Kesalahan server." })),
    )
}

/// `peran:pemilik,pengelola` — 403 wording per Laravel PastikanPeran.
/// Pemilik selalu lolos wewenang apa pun (PastikanWewenang: the capability list
/// is what may be delegated, not what the owner may do).
pub async fn wewenang(
    state: &crate::AppState,
    pengguna: &Pengguna,
    wewenang: &str,
) -> Result<(), (axum::http::StatusCode, axum::Json<serde_json::Value>)> {
    match pengguna.user.peran.as_str() {
        "pemilik" => Ok(()),
        "pengelola" => {
            let ada: Option<i32> = sqlx::query_scalar(
                "SELECT 1 FROM pengelola_kewenangan WHERE user_id = $1 AND wewenang = $2 LIMIT 1",
            )
            .bind(pengguna.user.id)
            .bind(wewenang)
            .fetch_optional(&state.db)
            .await
            .map_err(|_| dalam())?;
            if ada.is_some() {
                Ok(())
            } else {
                Err(tidak_berwewenang())
            }
        }
        _ => Err(tidak_berwewenang()),
    }
}

/// `peran:...` — 403 wording per Laravel PastikanPeran.
pub fn peran(
    pengguna: &Pengguna,
    peran: &[&str],
) -> Result<(), (axum::http::StatusCode, axum::Json<serde_json::Value>)> {
    if peran.contains(&pengguna.user.peran.as_str()) {
        Ok(())
    } else {
        Err((
            axum::http::StatusCode::FORBIDDEN,
            axum::Json(json!({ "message": "Peran Anda tidak berhak mengakses sumber daya ini." })),
        ))
    }
}

fn tidak_berwewenang() -> (axum::http::StatusCode, axum::Json<serde_json::Value>) {
    (
        axum::http::StatusCode::FORBIDDEN,
        axum::Json(json!({ "message": "Akun Anda tidak memiliki wewenang untuk tindakan ini." })),
    )
}

impl Pengguna {
    /// Logout helper — delete the caller's token row.
    pub async fn hapus_token(&self, db: &sqlx::PgPool) -> sqlx::Result<()> {
        sqlx::query("DELETE FROM personal_access_tokens WHERE id = $1")
            .bind(self.token_id)
            .execute(db)
            .await?;
        Ok(())
    }
}
