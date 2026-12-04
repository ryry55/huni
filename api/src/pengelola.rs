//! Akun pengelola & wewenang — PengelolaController parity (T24, T27, T28).
//!
//! Akun lahir dengan sandi acak 64 karakter yang tidak diketahui siapa pun;
//! email aktivasi dikirim setelah commit bila SMTP dikonfigurasi — baris
//! `token_akun` tetap hanya menyimpan hash token.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::AppState;
use crate::email;
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::pengguna::{Pengguna, peran};
use crate::penghuni::{email_sah, hash_sha256, sandi_acak, token_acak};

/// TautanAkun::UMUR_AKTIVASI_MENIT = 7 hari.
const HARI_TAUTAN: i64 = 7;

const WEWENANG_SENSITIF: [&str; 2] = ["ubah_tarif", "ubah_kebijakan"];

/// Satu baris pengelola + wewenangnya, urut id (urutan simpan, seperti relasi
/// Laravel tanpa orderBy).
const SQL_PENGELOLA: &str = "\
SELECT u.id, u.name, u.email, u.peran, u.pemilik_id, (u.email_verified_at IS NOT NULL), \
       COALESCE((SELECT array_agg(k.wewenang ORDER BY k.id) \
                 FROM pengelola_kewenangan k WHERE k.user_id = u.id), '{}'::varchar[]) \
FROM users u ";

type BarisPengelola = (i64, String, String, String, Option<i64>, bool, Vec<String>);

fn baris_json(r: &BarisPengelola) -> Value {
    json!({
        "id": r.0, "nama": r.1, "email": r.2, "peran": r.3,
        "pemilik_id": r.4, "wewenang": r.6, "sudah_aktif": r.5,
    })
}

fn meta_wewenang() -> Value {
    json!({
        "semua_wewenang": crate::WEWENANG_SEMUA,
        "label_wewenang": {
            "catat_pembayaran": "Mencatat pembayaran",
            "kelola_kamar": "Mengelola kamar",
            "kelola_penghuni": "Mengelola penghuni",
            "terbitkan_tagihan": "Menerbitkan tagihan",
            "ubah_tarif": "Mengusulkan perubahan tarif sewa",
            "ubah_kebijakan": "Mengusulkan perubahan kebijakan kos",
            "verifikasi_pembayaran": "Memverifikasi pembayaran",
            "baca_audit": "Membaca jejak audit"
        },
        "wewenang_sensitif": WEWENANG_SENSITIF
    })
}

fn bukan_pengelola() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({
            "message": "Akun ini bukan pengelola.",
            "errors": { "pengelola": ["Akun ini bukan pengelola."] }
        })),
    )
}

fn tidak_ditemukan() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Pengelola tidak ditemukan." })),
    )
}

/// GET /api/pengelola — daftar + meta wewenang (peran:pemilik).
pub async fn index(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let sql = format!("{SQL_PENGELOLA} WHERE u.peran = 'pengelola' ORDER BY u.name, u.id");
    let rows: Vec<BarisPengelola> = sqlx::query_as(crate::sql_aman(sql))
        .fetch_all(&state.db)
        .await
        .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": rows.iter().map(baris_json).collect::<Vec<_>>(),
            "meta": meta_wewenang()
        })),
    ))
}

/// GET /api/pengelola/{id} — 404 bila tak ada atau bukan pengelola.
pub async fn tampilkan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let row: Option<BarisPengelola> =
        sqlx::query_as(crate::sql_aman(format!("{SQL_PENGELOLA} WHERE u.id = $1")))
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    let Some(row) = row else {
        return Err(tidak_ditemukan());
    };
    if row.3 != "pengelola" {
        return Err(bukan_pengelola());
    }
    Ok((StatusCode::OK, Json(json!({ "data": baris_json(&row) }))))
}

struct Masukan {
    nama: String,
    email: String,
    /// Daftar apa adanya dari klien (duplikat ikut, untuk audit to.tambah).
    wewenang: Vec<String>,
}

/// SimpanPengelolaRequest parity. Urutan galat mengikuti urutan aturan Laravel:
/// nama, email (termasuk unique), lalu wewenang.
async fn validasi(
    state: &AppState,
    bodi: &Value,
    abaikan_id: Option<i64>,
) -> Result<Masukan, (StatusCode, Json<Value>)> {
    let nama = match bodi.get("nama") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return Err(galat_bidang("nama harus berupa teks.", "nama")),
    };
    if nama.is_empty() {
        return Err(galat_bidang("Nama pengelola wajib diisi.", "nama"));
    }
    if nama.chars().count() > 120 {
        return Err(galat_bidang(
            "nama tidak boleh lebih dari 120 karakter.",
            "nama",
        ));
    }

    let email = match bodi.get("email") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_lowercase(),
        Some(_) => return Err(galat_bidang("email harus berupa teks.", "email")),
    };
    if email.is_empty() {
        return Err(galat_bidang(
            "Email wajib diisi karena dipakai untuk masuk.",
            "email",
        ));
    }
    if !email_sah(&email) {
        return Err(galat_bidang(
            "email harus berupa alamat email yang valid.",
            "email",
        ));
    }
    if email.chars().count() > 120 {
        return Err(galat_bidang(
            "email tidak boleh lebih dari 120 karakter.",
            "email",
        ));
    }
    let dipakai: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM users WHERE lower(email) = $1 AND id IS DISTINCT FROM $2",
    )
    .bind(&email)
    .bind(abaikan_id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    if dipakai.is_some() {
        return Err(galat_bidang("Email sudah dipakai akun lain.", "email"));
    }

    let Some(wewenang) = bodi.get("wewenang") else {
        return Err(galat_bidang("wewenang harus ada.", "wewenang"));
    };
    let Some(daftar) = wewenang.as_array() else {
        return Err(galat_bidang("wewenang harus berupa larik.", "wewenang"));
    };
    let mut wewenang = Vec::with_capacity(daftar.len());
    for (i, butir) in daftar.iter().enumerate() {
        let Some(teks) = butir.as_str() else {
            return Err(galat_bidang(
                "wewenang harus berupa teks.",
                &format!("wewenang.{i}"),
            ));
        };
        let teks = teks.trim();
        if !crate::WEWENANG_SEMUA.contains(&teks) {
            return Err(galat_bidang(
                "Ada wewenang yang tidak dikenal. Muat ulang halaman lalu coba lagi.",
                &format!("wewenang.{i}"),
            ));
        }
        wewenang.push(teks.to_string());
    }

    Ok(Masukan {
        nama,
        email,
        wewenang,
    })
}

/// `array_unique` Laravel: duplikat dibuang, urutan kemunculan pertama tetap.
fn unik(daftar: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(daftar.len());
    for w in daftar {
        if !out.contains(w) {
            out.push(w.clone());
        }
    }
    out
}

async fn simpan_wewenang(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: i64,
    daftar: &[String],
) -> Result<(), (StatusCode, Json<Value>)> {
    sqlx::query("DELETE FROM pengelola_kewenangan WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut **tx)
        .await
        .map_err(galat_server)?;
    for w in daftar {
        sqlx::query("INSERT INTO pengelola_kewenangan (user_id, wewenang) VALUES ($1, $2)")
            .bind(user_id)
            .bind(w)
            .execute(&mut **tx)
            .await
            .map_err(galat_server)?;
    }
    Ok(())
}

async fn wewenang_urut(
    pengguna: &sqlx::PgPool,
    user_id: i64,
) -> Result<Vec<String>, (StatusCode, Json<Value>)> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT wewenang FROM pengelola_kewenangan WHERE user_id = $1 ORDER BY wewenang",
    )
    .bind(user_id)
    .fetch_all(pengguna)
    .await
    .map_err(galat_server)?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// TautanAkun::kirimAman — token lama yang belum dipakai dihapus, token baru
/// ditulis lalu dikirim setelah transaksi selesai.
async fn kirim_tautan_aman(state: &AppState, user_id: i64) -> bool {
    let penerima: Option<(String, String)> =
        sqlx::query_as("SELECT name, email FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);
    let Some((nama, penerima)) = penerima else {
        return false;
    };
    let token_mentah = token_acak();
    let hasil: sqlx::Result<()> = async {
        let mut tx = state.db.begin().await?;
        sqlx::query(
            "DELETE FROM token_akun WHERE user_id = $1 AND jenis = 'aktivasi' AND dipakai_pada IS NULL",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO token_akun (user_id, jenis, token_hash, kedaluwarsa_pada, dibuat_pada) \
             VALUES ($1, 'aktivasi', $2, now() + ($3::int * interval '1 day'), now())",
        )
        .bind(user_id)
        .bind(hash_sha256(&token_mentah))
        .bind(HARI_TAUTAN)
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }
    .await;
    if let Err(e) = hasil {
        tracing::warn!("tautan aktivasi pengelola gagal ditulis: {e}");
        return false;
    }
    email::kirim_tautan(&penerima, &nama, "aktivasi", &token_mentah).await
}

/// POST /api/pengelola — 201, akun pengelola + wewenang dalam satu tx.
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let masukan = validasi(&state, &bodi, None).await?;
    let tersimpan = unik(&masukan.wewenang);

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO users (name, email, password, peran, pemilik_id, email_verified_at, \
                            wajib_ganti_sandi, created_at, updated_at) \
         VALUES ($1, $2, $3, 'pengelola', $4, NULL, false, now(), now()) RETURNING id",
    )
    .bind(&masukan.nama)
    .bind(&masukan.email)
    .bind(sandi_acak())
    .bind(pengguna.user.id)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    simpan_wewenang(&mut tx, id, &tersimpan).await?;

    // Sengaja tanpa nama/email (T28); nilai_baru = daftar apa adanya.
    catat_entitas(
        &mut tx,
        &pengguna,
        "pengelola.tambah",
        "users",
        id,
        None,
        &json!({ "wewenang": masukan.wewenang }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    let terkirim = kirim_tautan_aman(&state, id).await;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": {
                "id": id, "nama": masukan.nama, "email": masukan.email,
                "peran": "pengelola", "pemilik_id": pengguna.user.id,
                "wewenang": tersimpan, "sudah_aktif": false
            },
            "meta": { "tautan_aktivasi_terkirim": terkirim, "email": masukan.email }
        })),
    ))
}

/// PUT /api/pengelola/{id} — ganti nama/email/wewenang; email berubah =
/// aktivasi lama dibatalkan + semua sesi diputus + tautan baru.
pub async fn ubah(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;

    // Route model binding dulu (404), baru validasi (422), baru peran (404).
    let baris: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT email, peran, (email_verified_at IS NOT NULL) FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    let Some((email_lama, peran_akun, _)) = baris else {
        return Err(tidak_ditemukan());
    };

    let masukan = validasi(&state, &bodi, Some(id)).await?;
    if peran_akun != "pengelola" {
        return Err(bukan_pengelola());
    }

    let email_berubah = !email_lama.eq_ignore_ascii_case(&masukan.email);
    let wewenang_lama = wewenang_urut(&state.db, id).await?;
    let tersimpan = unik(&masukan.wewenang);

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query("UPDATE users SET name = $1, email = $2, updated_at = now() WHERE id = $3")
        .bind(&masukan.nama)
        .bind(&masukan.email)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    if email_berubah {
        sqlx::query("DELETE FROM token_akun WHERE user_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
        sqlx::query(
            "UPDATE users SET email_verified_at = NULL, wajib_ganti_sandi = false WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
        sqlx::query("DELETE FROM personal_access_tokens WHERE tokenable_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
    }
    simpan_wewenang(&mut tx, id, &tersimpan).await?;
    let wewenang_baru: Vec<(String,)> = sqlx::query_as(
        "SELECT wewenang FROM pengelola_kewenangan WHERE user_id = $1 ORDER BY wewenang",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(galat_server)?;
    let wewenang_baru: Vec<String> = wewenang_baru.into_iter().map(|r| r.0).collect();

    catat_entitas(
        &mut tx,
        &pengguna,
        "pengelola.ubah",
        "users",
        id,
        Some(json!({ "wewenang": wewenang_lama })),
        &json!({ "wewenang": wewenang_baru }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    let terkirim = if email_berubah {
        Some(kirim_tautan_aman(&state, id).await)
    } else {
        None
    };

    let row: Option<BarisPengelola> =
        sqlx::query_as(crate::sql_aman(format!("{SQL_PENGELOLA} WHERE u.id = $1")))
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": row.map(|r| baris_json(&r)).unwrap_or(Value::Null),
            "meta": { "tautan_aktivasi_terkirim": terkirim, "email": masukan.email }
        })),
    ))
}

/// POST /api/pengelola/{id}/kirim-ulang-aktivasi — hanya akun belum aktif.
pub async fn kirim_ulang_aktivasi(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let baris: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT email, peran, (email_verified_at IS NOT NULL) FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    let Some((email, peran_akun, aktif)) = baris else {
        return Err(tidak_ditemukan());
    };
    if peran_akun != "pengelola" {
        return Err(bukan_pengelola());
    }
    if aktif {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({
                "message": "Akun ini sudah aktif. Minta pemiliknya memakai \"lupa kata sandi\" di halaman masuk.",
                "errors": { "pengelola": ["Akun ini sudah aktif. Minta pemiliknya memakai \"lupa kata sandi\" di halaman masuk."] }
            })),
        ));
    }

    let terkirim = kirim_tautan_aman(&state, id).await;
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": { "pesan": "Tautan aktivasi dikirim ulang." },
            "meta": { "tautan_aktivasi_terkirim": terkirim, "email": email }
        })),
    ))
}

/// DELETE /api/pengelola/{id} — cabut akses: peran jadi penghuni, bukan hapus
/// baris; wewenang + token dibersihkan, jejak audit tetap.
pub async fn hapus(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let baris: Option<(String,)> = sqlx::query_as("SELECT peran FROM users WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    let Some((peran_akun,)) = baris else {
        return Err(tidak_ditemukan());
    };
    if peran_akun != "pengelola" {
        return Err(bukan_pengelola());
    }

    let wewenang_lama = wewenang_urut(&state.db, id).await?;
    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query("DELETE FROM pengelola_kewenangan WHERE user_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    sqlx::query(
        "UPDATE users SET peran = 'penghuni', pemilik_id = NULL, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;
    sqlx::query("DELETE FROM personal_access_tokens WHERE tokenable_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    catat_entitas(
        &mut tx,
        &pengguna,
        "pengelola.cabut",
        "users",
        id,
        Some(json!({ "wewenang": wewenang_lama })),
        &json!({ "peran": "penghuni", "wewenang": [] }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": { "pesan": "Akses pengelola dicabut. Akunnya tidak bisa mengurus kos lagi." }
        })),
    ))
}
