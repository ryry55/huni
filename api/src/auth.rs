use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use bcrypt::verify;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::error::ApiError;
use crate::{AppState, BarisUser, WEWENANG_SEMUA, json_user};

/// Login failure limiter (Laravel PembatasMasuk parity): failures only,
/// two layers — email+IP 5/min and per-email 20/h; success clears only the
/// pair layer. shortcut: in-process store, single instance only.
struct PembatasMasuk {
    gagal: Mutex<HashMap<String, VecDeque<i64>>>,
}

impl PembatasMasuk {
    fn tunggu_sebelum(&self, email: &str, ip: &str) -> i64 {
        let now = chrono::Utc::now().timestamp();
        let mut peta = self.gagal.lock().unwrap();
        for (kunci, batas, umur) in [
            (format!("masuk:{email}|{ip}"), 5, 60),
            (format!("masuk-email:{email}"), 20, 3600),
        ] {
            let antre = peta.entry(kunci).or_default();
            while let Some(&t) = antre.front() {
                if now.saturating_sub(t) >= umur {
                    antre.pop_front();
                } else {
                    break;
                }
            }
            if antre.len() >= batas {
                let tunggu = umur - now.saturating_sub(antre[0]);
                if tunggu > 0 {
                    return tunggu;
                }
            }
        }
        0
    }

    fn catat_gagal(&self, email: &str, ip: &str) {
        let now = chrono::Utc::now().timestamp();
        let mut peta = self.gagal.lock().unwrap();
        peta.entry(format!("masuk:{email}|{ip}"))
            .or_default()
            .push_back(now);
        peta.entry(format!("masuk-email:{email}"))
            .or_default()
            .push_back(now);
    }

    fn bersihkan_pasangan(&self, email: &str, ip: &str) {
        self.gagal
            .lock()
            .unwrap()
            .remove(&format!("masuk:{email}|{ip}"));
    }
}

static PEMBATAS: LazyLock<PembatasMasuk> = LazyLock::new(|| PembatasMasuk {
    gagal: Mutex::new(HashMap::new()),
});

/// Burns the same bcrypt time when the email is unknown, so response latency
/// does not reveal which emails are registered.
static SANDI_TIRUAN: LazyLock<String> =
    LazyLock::new(|| bcrypt::hash("sandi-tiruan-untuk-menyamakan-waktu", 12).unwrap());

/// `PembatasMasuk::userTidakDikenal` — bakar waktu bcrypt yang sama untuk
/// email tak terdaftar supaya lama respons tidak membocorkan keberadaannya.
pub(crate) fn bakar_waktu_sandi() {
    let _ = verify("sandi", &SANDI_TIRUAN);
}

/// Sanctum-compatible tokens: plaintext is `<token-row-id>|<random>`, and the
/// DB stores sha256(<random>) only — tokens issued by the Laravel original
/// stay valid here, and ours stay valid there.
fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    crate::hex(h.finalize().as_ref())
}

fn pecah_token(plain: &str) -> Option<(i64, &str)> {
    let (id, acak) = plain.split_once('|')?;
    Some((id.parse().ok()?, acak))
}

#[derive(Deserialize)]
pub struct MasukBody {
    email: String,
    password: String,
}

/// POST /api/login — Laravel AuthController shapes: 200 `data.token` +
/// `data.user`; 401 kredensial salah; 403 belum aktif; 429 pembatas.
pub async fn masuk(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<MasukBody>,
) -> Result<impl IntoResponse, ApiError> {
    let email = body.email.to_lowercase();
    let ip = ip_pemanggil(&headers);

    let tunggu = PEMBATAS.tunggu_sebelum(&email, &ip);
    if tunggu > 0 {
        return Err(ApiError::TooManyAttempts(tunggu));
    }

    let user: Option<BarisUser> = sqlx::query_as(
        "SELECT id, name, email, password, peran, penghuni_id, pemilik_id, wajib_ganti_sandi, email_verified_at \
         FROM users WHERE lower(email) = $1",
    )
    .bind(&email)
    .fetch_optional(&state.db)
    .await?;

    let user = match user {
        Some(u) => u,
        None => {
            let _ = verify(&body.password, &SANDI_TIRUAN);
            PEMBATAS.catat_gagal(&email, &ip);
            return Err(ApiError::KredensialSalah);
        }
    };

    if !verify(&body.password, &user.password).unwrap_or(false) {
        PEMBATAS.catat_gagal(&email, &ip);
        return Err(ApiError::KredensialSalah);
    }

    // Inactive accounts get told about the activation link, never "wrong password".
    if user.email_verified_at.is_none() {
        return Err(ApiError::BelumAktif);
    }

    PEMBATAS.bersihkan_pasangan(&email, &ip);

    let acak = uuid::Uuid::new_v4().simple().to_string();
    let (baris_id,): (i64,) = sqlx::query_as(
        "INSERT INTO personal_access_tokens \
         (tokenable_type, tokenable_id, name, token, abilities, created_at, updated_at) \
         VALUES ('App\\Models\\User', $1, 'spa', $2, '[\"*\"]', now(), now()) RETURNING id",
    )
    .bind(user.id)
    .bind(sha256_hex(&acak))
    .fetch_one(&state.db)
    .await?;

    let wewenang = wewenang_untuk(&state, user.id, &user.peran).await;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": { "token": format!("{baris_id}|{acak}"), "user": json_user(&user, wewenang) }
        })),
    ))
}

/// POST /api/logout — deletes the caller's token row; 200 `data.pesan`.
pub async fn keluar(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    if let Some(plain) = bearer(&headers)
        && let Some((id, acak)) = pecah_token(&plain)
    {
        sqlx::query(
                "DELETE FROM personal_access_tokens WHERE id = $1 AND token = $2 AND tokenable_type = 'App\\Models\\User'",
            )
            .bind(id)
            .bind(sha256_hex(acak))
            .execute(&state.db)
            .await?;
    }
    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "pesan": "Berhasil keluar." } })),
    ))
}

/// GET /api/me — caller info plus gate meta (wajib_ganti_sandi, PDP).
pub async fn saya(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let plain = bearer(&headers).ok_or(ApiError::Unauthorized)?;
    let (token_id, acak) = pecah_token(&plain).ok_or(ApiError::Unauthorized)?;

    let user: Option<BarisUser> = sqlx::query_as(
        "SELECT u.id, u.name, u.email, u.password, u.peran, u.penghuni_id, u.pemilik_id, u.wajib_ganti_sandi, u.email_verified_at \
         FROM personal_access_tokens t JOIN users u ON u.id = t.tokenable_id \
         WHERE t.id = $1 AND t.token = $2 AND t.tokenable_type = 'App\\Models\\User'",
    )
    .bind(token_id)
    .bind(sha256_hex(acak))
    .fetch_optional(&state.db)
    .await?;

    let user = user.ok_or(ApiError::Unauthorized)?;
    let wewenang = wewenang_untuk(&state, user.id, &user.peran).await;

    let sudah_pdp: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM persetujuan_pdp WHERE user_id = $1 AND versi = '1.0' LIMIT 1",
    )
    .bind(user.id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": json_user(&user, wewenang),
            "meta": {
                "wajib_ganti_sandi": user.wajib_ganti_sandi,
                "perlu_persetujuan_pdp": sudah_pdp.is_none(),
                "versi_pdp": "1.0"
            }
        })),
    ))
}

/// Owner gets all eight; manager gets its granted list; tenant gets none —
/// the SPA asks "is `ubah_tarif` in the list" instead of branching on role.
async fn wewenang_untuk(state: &AppState, id: i64, peran: &str) -> Vec<String> {
    match peran {
        "pemilik" => WEWENANG_SEMUA.iter().map(|s| s.to_string()).collect(),
        "pengelola" => {
            let rows: Vec<(String,)> = sqlx::query_as(
                "SELECT wewenang FROM pengelola_kewenangan WHERE user_id = $1 ORDER BY id",
            )
            .bind(id)
            .fetch_all(&state.db)
            .await
            .unwrap_or_default();
            rows.into_iter().map(|r| r.0).collect()
        }
        _ => Vec::new(),
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let v = v.strip_prefix("Bearer ")?;
    Some(v.to_string())
}

pub(crate) fn ip_pemanggil(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or("").trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "lokal".to_string())
}
