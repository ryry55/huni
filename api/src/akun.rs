//! Pemulihan akses, ganti sandi, dan hak subjek data PDP (T27/T28).
//!
//! Semua endpoint di sini bekerja pada akun pemanggil sendiri. Penghapusan
//! berarti anonimisasi, bukan DELETE: catatan keuangan dan audit tetap utuh.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use bcrypt::verify;
use serde_json::{Value, json};

use crate::AppState;
use crate::auth::{bakar_waktu_sandi, ip_pemanggil};
use crate::email;
use crate::fasilitas::{galat_bidang, galat_server};
use crate::pengguna::PenggunaAuth;
use crate::penghuni::{email_sah, hash_sha256, sandi_acak, token_acak};

const VERSI_PDP: &str = "1.0";
const NAMA_ANON: &str = "pengguna dihapus";

type BarisAkun = (String, String, String, Option<String>, bool);
type BarisKontrak = (
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    i64,
);

/// Rate limiter in-process — padanan RateLimiter cache Laravel.
/// shortcut: satu proses saja; multi-instance butuh Redis/tabel cache.
struct PembatasAkun {
    kejadian: Mutex<HashMap<String, VecDeque<i64>>>,
}

impl PembatasAkun {
    fn boleh(&self, kunci: &str, batas: usize, umur: i64) -> bool {
        let now = chrono::Utc::now().timestamp();
        let mut peta = self.kejadian.lock().unwrap();
        let antre = peta.entry(kunci.to_string()).or_default();
        while let Some(&t) = antre.front() {
            if now.saturating_sub(t) >= umur {
                antre.pop_front();
            } else {
                break;
            }
        }
        if antre.len() >= batas {
            return false;
        }
        antre.push_back(now);
        true
    }

    fn tunggu(&self, kunci: &str, batas: usize, umur: i64) -> i64 {
        let now = chrono::Utc::now().timestamp();
        let mut peta = self.kejadian.lock().unwrap();
        let antre = peta.entry(kunci.to_string()).or_default();
        while let Some(&t) = antre.front() {
            if now.saturating_sub(t) >= umur {
                antre.pop_front();
            } else {
                break;
            }
        }
        if antre.len() >= batas {
            (antre[0] + umur - now).max(1)
        } else {
            0
        }
    }
}

static PEMBATAS: LazyLock<PembatasAkun> = LazyLock::new(|| PembatasAkun {
    kejadian: Mutex::new(HashMap::new()),
});

fn galat_status(status: StatusCode, bidang: &str, pesan: &str) -> (StatusCode, Json<Value>) {
    (
        status,
        Json(json!({ "message": pesan, "errors": { bidang: [pesan] } })),
    )
}

fn wajib(
    teks: Option<&str>,
    pesan: &str,
    bidang: &str,
) -> Result<String, (StatusCode, Json<Value>)> {
    match teks.map(str::trim) {
        Some(t) if !t.is_empty() => Ok(t.to_string()),
        _ => Err(galat_bidang(pesan, bidang)),
    }
}

/// POST /api/lupa-sandi — selalu 200; akun belum aktif mendapat tautan
/// aktivasi, bukan reset.
pub async fn lupa_sandi(
    State(state): State<AppState>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let email = match bodi.get("email") {
        None | Some(Value::Null) => {
            return Err(galat_bidang("Email wajib diisi.", "email"));
        }
        Some(Value::String(s)) if s.trim().is_empty() => {
            return Err(galat_bidang("Email wajib diisi.", "email"));
        }
        Some(Value::String(s)) => s.trim().to_lowercase(),
        Some(_) => return Err(galat_bidang("Format email tidak valid.", "email")),
    };
    if !email_sah(&email) {
        return Err(galat_bidang("Format email tidak valid.", "email"));
    }

    let kunci = format!("tautan:{email}");
    if !PEMBATAS.boleh(&kunci, 3, 3600) {
        let menit = (PEMBATAS.tunggu(&kunci, 3, 3600) + 59) / 60;
        let pesan = format!(
            "Terlalu banyak permintaan tautan untuk email ini. Coba lagi dalam {menit} menit."
        );
        return Err(galat_status(StatusCode::TOO_MANY_REQUESTS, "email", &pesan));
    }

    let user: Option<(i64, bool)> =
        sqlx::query_as("SELECT id, email_verified_at IS NULL FROM users WHERE lower(email) = $1")
            .bind(&email)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;

    match user {
        Some((user_id, belum_aktif)) => {
            let jenis = if belum_aktif { "aktivasi" } else { "reset" };
            terbitkan_tautan(&state, user_id, jenis).await;
        }
        None => bakar_waktu_sandi(),
    }

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": {
                "pesan": "Bila email itu terdaftar, tautan untuk mengatur kata sandi sudah dikirim."
            }
        })),
    ))
}

/// `TautanAkun::kirimAman` — token tetap ditulis; pengiriman email yang gagal
/// tidak menggagalkan permintaan. Token mentah dikirim setelah commit bila SMTP
/// dikonfigurasi; database hanya menyimpan hash-nya.
async fn terbitkan_tautan(state: &AppState, user_id: i64, jenis: &str) {
    let mentah = token_acak();
    let penerima: Option<(String, String)> =
        sqlx::query_as("SELECT name, email FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);
    let hasil: sqlx::Result<()> = async {
        let mut tx = state.db.begin().await?;
        sqlx::query(
            "DELETE FROM token_akun WHERE user_id = $1 AND jenis = $2 AND dipakai_pada IS NULL",
        )
        .bind(user_id)
        .bind(jenis)
        .execute(&mut *tx)
        .await?;
        let menit = if jenis == "aktivasi" { 60 * 24 * 7 } else { 60 };
        sqlx::query(
            "INSERT INTO token_akun (user_id, jenis, token_hash, kedaluwarsa_pada, dibuat_pada) \
             VALUES ($1, $2, $3, now() + ($4::int * interval '1 minute'), now())",
        )
        .bind(user_id)
        .bind(jenis)
        .bind(hash_sha256(&mentah))
        .bind(menit)
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }
    .await;

    match hasil {
        Ok(()) => {
            if let Some((nama, email_penerima)) = penerima {
                let _ = email::kirim_tautan(&email_penerima, &nama, jenis, &mentah).await;
            }
        }
        Err(e) => tracing::warn!(
            "Tautan akun gagal ditulis/dikirim: {e} (jenis={jenis}, penerima={user_id})"
        ),
    }
}

fn galat_tautan() -> (StatusCode, Json<Value>) {
    let pesan = "Tautan ini sudah tidak berlaku. Minta tautan baru lewat \"Lupa kata sandi\".";
    galat_status(StatusCode::GONE, "token", pesan)
}

async fn pakai_token(
    state: &AppState,
    mentah: &str,
    jenis: &str,
) -> sqlx::Result<Option<(i64, i64)>> {
    let mentah = mentah.trim();
    if mentah.is_empty() {
        return Ok(None);
    }
    sqlx::query_as(
        "SELECT id, user_id FROM token_akun \
         WHERE token_hash = $1 AND jenis = $2 AND dipakai_pada IS NULL \
           AND kedaluwarsa_pada > now()",
    )
    .bind(hash_sha256(mentah))
    .bind(jenis)
    .fetch_optional(&state.db)
    .await
}

fn samarkan_email(email: &str) -> String {
    let Some((lokal, domain)) = email.split_once('@') else {
        return "*".repeat(email.chars().count().max(3));
    };
    let lokal: Vec<char> = lokal.chars().collect();
    let awal: String = lokal.iter().take(2).collect();
    let bintang = (lokal.len().saturating_sub(awal.chars().count())).max(3);
    format!("{awal}{}@{domain}", "*".repeat(bintang))
}

/// POST /api/periksa-token — sah/tidak, nama, email tersamarkan.
pub async fn periksa_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let token = wajib(
        bodi.get("token").and_then(Value::as_str),
        "token wajib diisi.",
        "token",
    )?;

    let ip = ip_pemanggil(&headers);
    let kunci = format!("periksa-token:{ip}");
    if !PEMBATAS.boleh(&kunci, 20, 60) {
        let detik = PEMBATAS.tunggu(&kunci, 20, 60);
        let pesan = format!("Terlalu banyak pemeriksaan tautan. Coba lagi dalam {detik} detik.");
        return Err(galat_status(StatusCode::TOO_MANY_REQUESTS, "token", &pesan));
    }

    let jenis = bodi
        .get("jenis")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("reset");

    let baris: Option<(String, String)> = match pakai_token(&state, &token, jenis).await {
        Ok(Some((_, user_id))) => sqlx::query_as("SELECT name, email FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?,
        Ok(None) => None,
        Err(e) => return Err(galat_server(e)),
    };

    let (berlaku, nama, email) = match baris {
        Some((nama, email)) => (
            true,
            Value::String(nama),
            Value::String(samarkan_email(&email)),
        ),
        None => (false, Value::Null, Value::Null),
    };

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": { "berlaku": berlaku, "nama": nama, "email": email }
        })),
    ))
}

/// POST /api/atur-sandi — setel sandi dari tautan sekali pakai.
pub async fn atur_sandi(
    State(state): State<AppState>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let token = match bodi.get("token") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        _ => return Err(galat_bidang("Tautan tidak lengkap.", "token")),
    };

    let password = match bodi.get("password") {
        Some(Value::String(s)) if !s.is_empty() => s,
        _ => return Err(galat_bidang("Kata sandi baru wajib diisi.", "password")),
    };
    if password.chars().count() < 8 {
        return Err(galat_bidang("Kata sandi minimal 8 karakter.", "password"));
    }
    if bodi.get("password_confirmation").and_then(Value::as_str) != Some(password.as_str()) {
        return Err(galat_bidang("Ulangan kata sandi tidak sama.", "password"));
    }

    let jenis = bodi
        .get("jenis")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("reset");

    let Some((token_id, user_id)) = pakai_token(&state, &token, jenis)
        .await
        .map_err(galat_server)?
    else {
        return Err(galat_tautan());
    };

    let hash = bcrypt::hash(password, 12).map_err(|e| {
        tracing::error!("atur-sandi hash: {e}");
        galat_server(sqlx::Error::Protocol("bcrypt".into()))
    })?;

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let dipakai = sqlx::query(
        "UPDATE token_akun SET dipakai_pada = now() WHERE id = $1 AND dipakai_pada IS NULL",
    )
    .bind(token_id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;
    if dipakai.rows_affected() == 0 {
        let _ = tx.rollback().await;
        return Err(galat_tautan());
    }

    sqlx::query(
        "UPDATE users SET password = $2, email_verified_at = COALESCE(email_verified_at, now()), \
                wajib_ganti_sandi = false, updated_at = now() \
         WHERE id = $1",
    )
    .bind(user_id)
    .bind(&hash)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    sqlx::query(
        "DELETE FROM personal_access_tokens WHERE tokenable_type = 'App\\Models\\User' \
         AND tokenable_id = $1",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(galat_server)?;
    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": {
                "pesan": "Kata sandi tersimpan. Silakan masuk dengan kata sandi baru Anda.",
                "email": email
            }
        })),
    ))
}

/// POST /api/ganti-sandi — token saat ini dipertahankan.
pub async fn ganti_sandi(
    State(state): State<AppState>,
    pengguna: PenggunaAuth,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let password = match bodi.get("password") {
        Some(Value::String(s)) if !s.is_empty() => s,
        _ => return Err(galat_bidang("Kata sandi baru wajib diisi.", "password")),
    };
    if password.chars().count() < 8 {
        return Err(galat_bidang("Kata sandi minimal 8 karakter.", "password"));
    }
    if bodi.get("password_confirmation").and_then(Value::as_str) != Some(password.as_str()) {
        return Err(galat_bidang("Ulangan kata sandi tidak sama.", "password"));
    }

    if !pengguna.user.wajib_ganti_sandi {
        let lama = wajib(
            bodi.get("password_lama").and_then(Value::as_str),
            "Kata sandi lama wajib diisi.",
            "password_lama",
        )?;
        if !verify(&lama, &pengguna.user.password).unwrap_or(false) {
            return Err(galat_status(
                StatusCode::UNAUTHORIZED,
                "password_lama",
                "Kata sandi lama tidak cocok.",
            ));
        }
    }

    let hash = bcrypt::hash(password, 12).map_err(|e| {
        tracing::error!("ganti-sandi hash: {e}");
        galat_server(sqlx::Error::Protocol("bcrypt".into()))
    })?;

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query(
        "UPDATE users SET password = $2, wajib_ganti_sandi = false, updated_at = now() \
         WHERE id = $1",
    )
    .bind(pengguna.user.id)
    .bind(&hash)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    sqlx::query(
        "DELETE FROM personal_access_tokens \
         WHERE tokenable_type = 'App\\Models\\User' AND tokenable_id = $1 AND id <> $2",
    )
    .bind(pengguna.user.id)
    .bind(pengguna.token_id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;
    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "pesan": "Kata sandi diperbarui." } })),
    ))
}

/// POST /api/persetujuan-pdp — idempoten lewat unique (user_id, versi).
pub async fn setujui_pdp(
    State(state): State<AppState>,
    headers: HeaderMap,
    pengguna: PenggunaAuth,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let ip = ip_pemanggil(&headers);
    sqlx::query(
        "INSERT INTO persetujuan_pdp (user_id, versi, disetujui_pada, ip) \
         VALUES ($1, $2, now(), $3) ON CONFLICT (user_id, versi) DO NOTHING",
    )
    .bind(pengguna.user.id)
    .bind(VERSI_PDP)
    .bind(ip)
    .execute(&state.db)
    .await
    .map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": { "pesan": "Persetujuan tersimpan.", "versi": VERSI_PDP }
        })),
    ))
}

/// GET /api/pdp/data-saya — seluruh data pribadi pemanggil.
pub async fn data_saya(
    State(state): State<AppState>,
    pengguna: PenggunaAuth,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let akun: BarisAkun = sqlx::query_as(
        "SELECT name, email, peran, created_at::text, email_verified_at IS NOT NULL \
         FROM users WHERE id = $1",
    )
    .bind(pengguna.user.id)
    .fetch_one(&state.db)
    .await
    .map_err(galat_server)?;

    let penghuni: Option<(String, Option<String>, Option<String>)> = match pengguna.user.penghuni_id
    {
        Some(id) => sqlx::query_as("SELECT nama, email, no_hp FROM penghuni WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?,
        None => None,
    };

    let kontrak: Vec<BarisKontrak> = match pengguna.user.penghuni_id {
        Some(id) => sqlx::query_as(
            "SELECT k.id, km.nomor, k.tgl_masuk::text, k.tgl_keluar::text, k.status, \
                        k.tarif_awal::bigint \
                 FROM kontrak k LEFT JOIN kamar km ON km.id = k.kamar_id \
                 WHERE k.penghuni_id = $1 ORDER BY k.tgl_masuk ASC",
        )
        .bind(id)
        .fetch_all(&state.db)
        .await
        .map_err(galat_server)?,
        None => Vec::new(),
    };

    let persetujuan: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT versi, to_char(disetujui_pada AT TIME ZONE 'Asia/Jakarta', \
                'YYYY-MM-DD\"T\"HH24:MI:SS') || '+07:00' \
         FROM persetujuan_pdp WHERE user_id = $1 ORDER BY disetujui_pada ASC",
    )
    .bind(pengguna.user.id)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let jejak: Vec<(String, String, Option<i64>, Option<String>)> = sqlx::query_as(
        "SELECT aksi, entitas, entitas_id, \
                to_char(dibuat_pada AT TIME ZONE 'Asia/Jakarta', \
                        'YYYY-MM-DD\"T\"HH24:MI:SS') || '+07:00' \
         FROM log_audit WHERE aktor_id = $1 ORDER BY dibuat_pada DESC LIMIT 200",
    )
    .bind(pengguna.user.id)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let sudah: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM persetujuan_pdp WHERE user_id = $1 AND versi = $2)",
    )
    .bind(pengguna.user.id)
    .bind(VERSI_PDP)
    .fetch_one(&state.db)
    .await
    .map_err(galat_server)?;

    let kontrak: Vec<Value> = kontrak
        .into_iter()
        .map(|(id, kamar, masuk, keluar, status, tarif)| {
            json!({
                "id": id, "kamar": kamar, "tgl_masuk": masuk, "tgl_keluar": keluar,
                "status": status, "tarif_awal": tarif
            })
        })
        .collect();
    let persetujuan: Vec<Value> = persetujuan
        .into_iter()
        .map(|(versi, pada)| json!({ "versi": versi, "disetujui_pada": pada }))
        .collect();
    let jejak: Vec<Value> = jejak
        .into_iter()
        .map(|(aksi, entitas, entitas_id, pada)| {
            json!({
                "aksi": aksi, "entitas": entitas, "entitas_id": entitas_id,
                "dibuat_pada": pada
            })
        })
        .collect();

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": {
                "akun": {
                    "nama": akun.0, "email": akun.1, "peran": akun.2,
                    "dibuat_pada": crate::tagihan::iso(akun.3.as_deref()),
                    "email_terverifikasi": akun.4
                },
                "penghuni": penghuni.map(|(nama, email, no_hp)| json!({
                    "nama": nama, "email": email, "no_hp": no_hp
                })),
                "kontrak": kontrak,
                "persetujuan": persetujuan,
                "jejak_terkait": jejak
            },
            "meta": { "versi_pdp": VERSI_PDP, "sudah_menyetujui": sudah }
        })),
    ))
}

/// DELETE /api/pdp/data-saya — anonimisasi total dalam satu transaksi.
pub async fn hapus_saya(
    State(state): State<AppState>,
    pengguna: PenggunaAuth,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    match bodi.get("konfirmasi") {
        None | Some(Value::Null) => {
            return Err(galat_bidang(
                "Ketik HAPUS untuk mengonfirmasi.",
                "konfirmasi",
            ));
        }
        Some(Value::String(s)) if s == "HAPUS" => {}
        Some(Value::String(s)) if s.is_empty() => {
            return Err(galat_bidang(
                "Ketik HAPUS untuk mengonfirmasi.",
                "konfirmasi",
            ));
        }
        Some(_) => {
            return Err(galat_bidang(
                "Ketik HAPUS (huruf besar) untuk mengonfirmasi.",
                "konfirmasi",
            ));
        }
    }

    if let Some(alasan) = alasan_tidak_boleh_hapus(&state, &pengguna).await? {
        return Ok((
            StatusCode::CONFLICT,
            Json(json!({
                "message": alasan,
                "kode": "penghapusan_belum_dapat_dilakukan"
            })),
        ));
    }

    let user_id = pengguna.user.id;
    let hash = sandi_acak();
    let mut tx = state.db.begin().await.map_err(galat_server)?;

    sqlx::query("SET LOCAL kos.anonimisasi = 'on'")
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    sqlx::query("UPDATE log_audit SET aktor_id = NULL, aktor_nama = $2 WHERE aktor_id = $1")
        .bind(user_id)
        .bind(NAMA_ANON)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;

    if let Some(penghuni_id) = pengguna.user.penghuni_id {
        sqlx::query(
            "UPDATE penghuni SET nama = $2, email = NULL, no_hp = NULL, updated_at = now() \
             WHERE id = $1",
        )
        .bind(penghuni_id)
        .bind(NAMA_ANON)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    }

    for sql in [
        "DELETE FROM personal_access_tokens WHERE tokenable_type = 'App\\Models\\User' AND tokenable_id = $1",
        "DELETE FROM notifications WHERE notifiable_type = 'App\\Models\\User' AND notifiable_id = $1",
        "DELETE FROM token_akun WHERE user_id = $1",
        "DELETE FROM pengelola_kewenangan WHERE user_id = $1",
    ] {
        sqlx::query(sql)
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
    }

    sqlx::query(
        "UPDATE users SET name = $2, email = $3, password = $4, peran = 'penghuni', \
                penghuni_id = NULL, pemilik_id = NULL, email_verified_at = NULL, \
                wajib_ganti_sandi = false, updated_at = now() \
         WHERE id = $1",
    )
    .bind(user_id)
    .bind(NAMA_ANON)
    .bind(format!("dihapus+{user_id}@invalid.local"))
    .bind(&hash)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": {
                "pesan": "Identitas Anda sudah dilepas dari catatan kos ini. Riwayat pembayaran tetap tersimpan tanpa nama, karena catatan keuangan tidak boleh dihapus."
            }
        })),
    ))
}

async fn alasan_tidak_boleh_hapus(
    state: &AppState,
    pengguna: &PenggunaAuth,
) -> Result<Option<String>, (StatusCode, Json<Value>)> {
    if pengguna.user.peran == "pemilik" {
        return Ok(Some(
            "Akun pemilik tidak bisa dihapus dari aplikasi. Hubungi pengelola sistem.".into(),
        ));
    }
    if pengguna.user.peran == "pengelola" {
        return Ok(Some(
            "Akun pengelola dicabut oleh pemilik lebih dulu, bukan dihapus sendiri.".into(),
        ));
    }
    let Some(penghuni_id) = pengguna.user.penghuni_id else {
        return Ok(None);
    };

    let kontrak_aktif: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM kontrak WHERE penghuni_id = $1 AND status = 'aktif')",
    )
    .bind(penghuni_id)
    .fetch_one(&state.db)
    .await
    .map_err(galat_server)?;
    if kontrak_aktif {
        return Ok(Some(
            "Anda masih punya kontrak aktif. Ajukan penghapusan setelah kontrak berakhir.".into(),
        ));
    }

    let menunggak: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tagihan t JOIN kontrak k ON k.id = t.kontrak_id \
         WHERE k.penghuni_id = $1 AND t.status IN ('belum_bayar', 'sebagian'))",
    )
    .bind(penghuni_id)
    .fetch_one(&state.db)
    .await
    .map_err(galat_server)?;
    if menunggak {
        return Ok(Some(
            "Anda masih punya tagihan yang belum lunas. Selesaikan pembayarannya sebelum mengajukan penghapusan akun.".into(),
        ));
    }
    Ok(None)
}
