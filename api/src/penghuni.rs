//! Penghuni + akun login-nya — PenghuniController parity (T27, REV-SEC-01).
//!
//! Tidak ada medan `password` sejak T27: akun lahir dengan sandi acak 64
//! karakter yang tidak diketahui siapa pun, penghuni menetapkan sandinya
//! sendiri lewat tautan aktivasi 7-hari. Baris `token_akun` tertulis dan email
//! dikirim setelah commit bila SMTP dikonfigurasi.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::AppState;
use crate::email;
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::pengguna::{Pengguna, peran, wewenang};

/// Umur tautan aktivasi: 7 hari (TautanAkun::UMUR_AKTIVASI_MENIT).
const HARI_TAUTAN: i64 = 7;

/// Satu query: penghuni + kontrak aktif + kamar + akun.
const SQL_PENGHUNI: &str = "\
SELECT p.id, p.nama, p.email, p.no_hp, \
       (u.email_verified_at IS NOT NULL), \
       ko.id, ko.tgl_masuk::text, ka.id, ka.nomor \
FROM penghuni p \
LEFT JOIN users u ON u.penghuni_id = p.id \
LEFT JOIN kontrak ko ON ko.penghuni_id = p.id AND ko.status = 'aktif' \
LEFT JOIN kamar ka ON ka.id = ko.kamar_id \
";

type BarisPenghuni = (
    i64,
    String,
    Option<String>,
    Option<String>,
    bool,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<String>,
);

fn baris_json(r: &BarisPenghuni) -> Value {
    json!({
        "id": r.0, "nama": r.1, "email": r.2, "no_hp": r.3, "sudah_aktif": r.4,
        "kontrak_aktif": match r.5 {
            Some(id) => json!({
                "id": id, "tgl_masuk": r.6,
                "kamar": match r.7 {
                    Some(kid) => json!({ "id": kid, "nomor": r.8 }),
                    None => Value::Null,
                },
            }),
            None => Value::Null,
        },
    })
}

/// GET /api/penghuni — peran pemilik|pengelola, urut nama.
pub async fn index(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let rows: Vec<BarisPenghuni> = sqlx::query_as(crate::sql_aman(format!(
        "{SQL_PENGHUNI} ORDER BY p.nama, p.id"
    )))
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": rows.iter().map(baris_json).collect::<Vec<_>>() })),
    ))
}

/// GET /api/penghuni/{id} — satu baris, 404 bila tak ada.
pub async fn tampilkan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let row: Option<BarisPenghuni> =
        sqlx::query_as(crate::sql_aman(format!("{SQL_PENGHUNI} WHERE p.id = $1")))
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    match row {
        Some(r) => Ok((StatusCode::OK, Json(json!({ "data": baris_json(&r) })))),
        None => Err(galat_404()),
    }
}

fn galat_404() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Penghuni tidak ditemukan." })),
    )
}

/// Bentuk balikan validasi penghuni: nama, email, no_hp.
type HasilValidasi = (String, String, Option<String>);

/// Validasi bentuk SimpanPenghuniRequest (pesan persis Laravel).
fn validasi(bodi: &Value) -> Result<HasilValidasi, (StatusCode, Json<Value>)> {
    let nama = bodi["nama"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if nama.is_empty() {
        return Err(galat_bidang("Nama penghuni wajib diisi.", "nama"));
    }
    if nama.len() > 120 {
        return Err(galat_bidang("Nama penghuni maksimal 120 karakter.", "nama"));
    }
    let email = bodi["email"]
        .as_str()
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_default();
    if email.is_empty() {
        return Err(galat_bidang(
            "Email wajib diisi karena dipakai untuk masuk.",
            "email",
        ));
    }
    if !email_sah(&email) || email.len() > 120 {
        return Err(galat_bidang("Format email tidak valid.", "email"));
    }
    let no_hp = bodi["no_hp"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if no_hp.as_deref().map(|s| s.len() > 30).unwrap_or(false) {
        return Err(galat_bidang("Nomor HP terlalu panjang.", "no_hp"));
    }
    Ok((nama, email, no_hp))
}

pub(crate) fn email_sah(s: &str) -> bool {
    let Some((lokal, domain)) = s.split_once('@') else {
        return false;
    };
    let domain_ok = domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.');
    !lokal.is_empty() && !local_part_quoted(lokal) && domain_ok
}

fn local_part_quoted(lokal: &str) -> bool {
    // Bagian dalam tanda kutip dipakai alamat langka; tolak sejak awal.
    lokal.starts_with('"') || lokal.contains(' ') || lokal.contains("..")
}

/// POST /api/penghuni — penghuni + akun + tautan dalam SATU tx (REV-DAT-05).
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_penghuni").await?;
    let (nama, email, no_hp) = validasi(&bodi)?;

    // Pre-check (pola PR #5): email dipakai akun lain — users punya unique
    // sendiri, dan menunggu 23505 di sini hanya menghasilkan 500.
    let dipakai: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE lower(email) = $1")
        .bind(&email)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    if dipakai.is_some() {
        return Err(galat_bidang("Email sudah dipakai akun lain.", "email"));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO penghuni (nama, email, no_hp, created_at, updated_at) \
         VALUES ($1, $2, $3, now(), now()) RETURNING id",
    )
    .bind(&nama)
    .bind(&email)
    .bind(&no_hp)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    // PembuatAkun::untukPenghuni — sandi acak 64 karakter, tidak pernah
    // dikembalikan ke siapa pun.
    let sandi = sandi_acak();
    sqlx::query(
        "INSERT INTO users (name, email, password, peran, penghuni_id, email_verified_at, wajib_ganti_sandi, created_at, updated_at) \
         VALUES ($1, $2, $3, 'penghuni', $4, NULL, false, now(), now())",
    )
    .bind(&nama)
    .bind(&email)
    .bind(&sandi)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    // Baris tautan: token_hash dari token mentah acak — mentahnya tidak
    // disimpan di mana pun; token mentah dikirim setelah commit.
    let token_mentah = token_acak();
    let (user_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE penghuni_id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(galat_server)?;
    sqlx::query(
        "INSERT INTO token_akun (user_id, jenis, token_hash, kedaluwarsa_pada, dibuat_pada) \
         VALUES ($1, 'aktivasi', $2, now() + ($3::int * interval '1 day'), now())",
    )
    .bind(user_id)
    .bind(hash_sha256(&token_mentah))
    .bind(HARI_TAUTAN)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    // Email tidak diubah klien; notifikasi penghuni menyusul.
    catat_entitas(
        &mut tx,
        &pengguna,
        "penghuni.tambah",
        "penghuni",
        id,
        None,
        &json!({ "nama": nama, "no_hp": no_hp }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    let terkirim = email::kirim_tautan(&email, &nama, "aktivasi", &token_mentah).await;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": { "id": id, "nama": nama, "email": email, "no_hp": no_hp,
                       "sudah_aktif": false, "kontrak_aktif": null },
             "meta": { "tautan_aktivasi_terkirim": terkirim, "email": email }
        })),
    ))
}

/// PUT /api/penghuni/{id} — REV-SEC-01: email akun AKTIF tak bisa diubah.
pub async fn ubah(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_penghuni").await?;
    let (nama, email, no_hp) = validasi(&bodi)?;

    let (nama_lama, no_hp_lama): (String, Option<String>) =
        sqlx::query_as("SELECT nama, no_hp FROM penghuni WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?
            .ok_or(galat_404())?;

    // Akun login penghuni ini.
    let (user_id, user_email, aktif): (Option<i64>, Option<String>, bool) = sqlx::query_as(
        "SELECT id, email, (email_verified_at IS NOT NULL) FROM users WHERE penghuni_id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?
    .map(|r: (i64, String, bool)| (Some(r.0), Some(r.1), r.2))
    .unwrap_or((None, None, false));

    if let (Some(ue), true) = (&user_email, aktif)
        && !email.eq_ignore_ascii_case(ue)
    {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({
                "message": "Email akun yang sudah aktif tidak bisa diubah dari sini, karena itu memindahkan akun ke alamat lain tanpa sepengetahuan pemiliknya. Minta penghuni mengganti sendiri lewat menu akun, atau gunakan \"Lupa sandi\" bila ia kehilangan akses ke email lamanya.",
                "errors": { "email": ["Email akun yang sudah aktif tidak bisa diubah dari sini."] }
            })),
        ));
    }

    // Pre-check email baru tidak dipakai akun LAIN.
    let dipakai: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM users WHERE lower(email) = $1 AND penghuni_id IS DISTINCT FROM $2",
    )
    .bind(&email)
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    if dipakai.is_some() {
        return Err(galat_bidang("Email sudah dipakai akun lain.", "email"));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query(
        "UPDATE penghuni SET nama = $1, email = $2, no_hp = $3, updated_at = now() WHERE id = $4",
    )
    .bind(&nama)
    .bind(&email)
    .bind(&no_hp)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    // Audit diff: hanya kolom yang berubah (penghuni.ubah).
    let nilai_lama = json!({ "nama": nama_lama, "no_hp": no_hp_lama });
    let nilai_baru = json!({ "nama": nama, "no_hp": no_hp });
    if nilai_lama != nilai_baru {
        catat_entitas(
            &mut tx,
            &pengguna,
            "penghuni.ubah",
            "penghuni",
            id,
            Some(nilai_lama.clone()),
            &nilai_baru,
        )
        .await?;
    }

    // Akun ikut disinkronkan; email berubah (akun belum aktif) = aktivasi
    // dibatalkan + semua sesi diputus + tautan baru.
    let mut email_berubah = false;
    let mut token_mentah = None;
    if let Some(uid) = user_id {
        email_berubah = !user_email
            .as_deref()
            .is_some_and(|lama| lama.eq_ignore_ascii_case(&email));
        sqlx::query("UPDATE users SET name = $1, email = $2, updated_at = now() WHERE id = $3")
            .bind(&nama)
            .bind(&email)
            .bind(uid)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
        if email_berubah {
            let token = token_acak();
            token_mentah = Some(token.clone());
            sqlx::query("DELETE FROM token_akun WHERE user_id = $1")
                .bind(uid)
                .execute(&mut *tx)
                .await
                .map_err(galat_server)?;
            sqlx::query(
                "UPDATE users SET email_verified_at = NULL, wajib_ganti_sandi = false WHERE id = $1",
            )
            .bind(uid)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
            sqlx::query("DELETE FROM personal_access_tokens WHERE tokenable_id = $1")
                .bind(uid)
                .execute(&mut *tx)
                .await
                .map_err(galat_server)?;
            sqlx::query(
                "INSERT INTO token_akun (user_id, jenis, token_hash, kedaluwarsa_pada, dibuat_pada) \
                 VALUES ($1, 'aktivasi', $2, now() + ($3::int * interval '1 day'), now())",
            )
            .bind(uid)
             .bind(hash_sha256(&token))
            .bind(HARI_TAUTAN)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
        }
    }
    tx.commit().await.map_err(galat_server)?;
    let terkirim = match token_mentah {
        Some(token) => email::kirim_tautan(&email, &nama, "aktivasi", &token).await,
        None => false,
    };

    let row: Option<BarisPenghuni> =
        sqlx::query_as(crate::sql_aman(format!("{SQL_PENGHUNI} WHERE p.id = $1")))
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": row.map(|r| baris_json(&r)).unwrap_or(Value::Null),
            "meta": { "tautan_aktivasi_terkirim": if email_berubah { json!(terkirim) } else { Value::Null }, "email": email }
        })),
    ))
}

/// POST /api/penghuni/{id}/kirim-ulang-aktivasi — hanya akun belum aktif.
pub async fn kirim_ulang_aktivasi(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_penghuni").await?;
    let (user_id, user_nama, user_email, aktif): (i64, String, String, bool) = sqlx::query_as(
        "SELECT u.id, u.name, u.email, (u.email_verified_at IS NOT NULL) \
         FROM users u WHERE u.penghuni_id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?
    .ok_or_else(|| {
        (
            StatusCode::CONFLICT,
            Json(json!({
                "message": "Penghuni ini tidak punya akun masuk.",
                "errors": { "penghuni": ["Penghuni ini tidak punya akun masuk."] }
            })),
        )
    })?;

    if aktif {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({
                "message": "Akun ini sudah aktif. Penghuni memakai \"Lupa kata sandi\" di halaman masuk.",
                "errors": { "penghuni": ["Akun ini sudah aktif. Penghuni memakai \"Lupa kata sandi\" di halaman masuk."] }
            })),
        ));
    }

    // Token lama yang belum dipakai dihapus lebih dulu (dua tautan aktif =
    // dua kesempatan masuk), lalu token baru. Email dikirim setelah commit.
    let token_mentah = token_acak();
    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query(
        "DELETE FROM token_akun WHERE user_id = $1 AND jenis = 'aktivasi' AND dipakai_pada IS NULL",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;
    sqlx::query(
        "INSERT INTO token_akun (user_id, jenis, token_hash, kedaluwarsa_pada, dibuat_pada) \
         VALUES ($1, 'aktivasi', $2, now() + ($3::int * interval '1 day'), now())",
    )
    .bind(user_id)
    .bind(hash_sha256(&token_mentah))
    .bind(HARI_TAUTAN)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;
    tx.commit().await.map_err(galat_server)?;
    let terkirim = email::kirim_tautan(&user_email, &user_nama, "aktivasi", &token_mentah).await;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": { "pesan": "Tautan aktivasi dikirim ulang." },
            "meta": { "tautan_aktivasi_terkirim": terkirim, "email": user_email }
        })),
    ))
}

/// Sandi acak 64 karakter yang tidak diketahui siapa pun (PembuatAkun).
pub(crate) fn sandi_acak() -> String {
    bcrypt::hash(token_acak(), 12).unwrap()
}

pub(crate) fn token_acak() -> String {
    // 64 karakter hex dari 32 byte acak — padanan Str::random(64).
    use std::fmt::Write;
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("os rand");
    let mut out = String::with_capacity(64);
    for byte in b {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub(crate) fn hash_sha256(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    crate::hex(h.finalize().as_ref())
}
