//! Kotak masuk & pengaturan kanal notifikasi (T25).
//!
//! Notifikasi dibuat oleh peristiwanya, tidak pernah oleh endpoint kirim:
//! jalur kirim akan menjadi cara membuat pemberitahuan palsu yang terlihat
//! persis seperti pesan sistem.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::fasilitas::{galat_bidang, galat_server};
use crate::pengguna::PenggunaAuth;

pub const SEMUA: [&str; 9] = [
    "usulan.diajukan",
    "usulan.diputuskan",
    "tarif.diubah",
    "kebijakan.diubah",
    "komponen.diubah",
    "tagihan.massal",
    "tagihan.terbit",
    "pembayaran.dicatat",
    "pembayaran.diverifikasi",
];
const KANAL: [&str; 2] = ["in_app", "email"];

pub fn label(peristiwa: &str) -> &str {
    match peristiwa {
        "usulan.diajukan" => "Usulan perubahan diajukan",
        "usulan.diputuskan" => "Usulan diputuskan",
        "tarif.diubah" => "Tarif sewa diubah",
        "kebijakan.diubah" => "Kebijakan kos diubah",
        "komponen.diubah" => "Komponen biaya diubah",
        "tagihan.massal" => "Tagihan sebulan diterbitkan",
        "tagihan.terbit" => "Tagihan baru terbit",
        "pembayaran.dicatat" => "Pembayaran dicatat",
        "pembayaran.diverifikasi" => "Pembayaran diperiksa",
        _ => peristiwa,
    }
}

fn bawaan_aktif(peristiwa: &str, kanal: &str) -> bool {
    kanal == "in_app" || !matches!(peristiwa, "pembayaran.dicatat" | "pembayaran.diverifikasi")
}

fn dikenal(peristiwa: &str) -> bool {
    SEMUA.contains(&peristiwa)
}

fn dikenal_kanal(kanal: &str) -> bool {
    KANAL.contains(&kanal)
}

fn galat_json(bidang: &str, pesan: &str) -> (StatusCode, Json<Value>) {
    galat_bidang(pesan, bidang)
}

fn galat_legacy(pesan: &str) -> (StatusCode, Json<Value>) {
    (StatusCode::NOT_FOUND, Json(json!({ "message": pesan })))
}

/// GET /api/notifikasi — 30 terbaru, `saja_belum_dibaca`, `batas` 1..100.
pub async fn index(
    State(state): State<AppState>,
    pengguna: PenggunaAuth,
    Query(query): Query<HashMap<String, String>>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let saja_belum = match query.get("saja_belum_dibaca").map(String::as_str) {
        None | Some("") => false,
        Some(v) if ["1", "true", "on", "yes"].contains(&v.to_ascii_lowercase().as_str()) => true,
        Some(v) if ["0", "false", "off", "no"].contains(&v.to_ascii_lowercase().as_str()) => false,
        Some(_) => {
            return Err(galat_json(
                "saja_belum_dibaca",
                "saja_belum_dibaca harus bernilai benar atau salah.",
            ));
        }
    };

    let batas = match query.get("batas") {
        None => 30_i64,
        Some(teks) if teks.is_empty() => 30_i64,
        Some(teks) => match teks.parse::<i64>() {
            Ok(n) => n,
            Err(_) => return Err(galat_json("batas", "batas harus berupa bilangan bulat.")),
        },
    };
    if batas < 1 {
        return Err(galat_json("batas", "batas harus setidaknya 1."));
    }
    if batas > 100 {
        return Err(galat_json("batas", "batas tidak boleh lebih dari 100."));
    }

    let rows: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT id::text, data, read_at::text, created_at::text \
         FROM notifications \
         WHERE notifiable_type = 'App\\Models\\User' AND notifiable_id = $1 \
           AND ($2 = false OR read_at IS NULL) \
         ORDER BY created_at DESC, id DESC LIMIT $3",
    )
    .bind(pengguna.user.id)
    .bind(saja_belum)
    .bind(batas)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let data: Vec<Value> = rows
        .into_iter()
        .map(|(id, isi, dibaca, dibuat)| {
            let isi: Value = serde_json::from_str(&isi).unwrap_or(Value::Null);
            json!({
                "id": id,
                "peristiwa": isi.get("peristiwa").cloned().unwrap_or(Value::Null),
                "label_peristiwa": isi.get("label_peristiwa").cloned().unwrap_or(Value::Null),
                "judul": isi.get("judul").cloned().unwrap_or(Value::Null),
                "pesan": isi.get("pesan").cloned().unwrap_or(Value::Null),
                "tautan": isi.get("tautan").cloned().unwrap_or(Value::Null),
                "dibaca_pada": crate::tagihan::iso(dibaca.as_deref()),
                "dibuat_pada": crate::tagihan::iso(dibuat.as_deref()),
            })
        })
        .collect();

    let belum: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notifications \
         WHERE notifiable_type = 'App\\Models\\User' AND notifiable_id = $1 AND read_at IS NULL",
    )
    .bind(pengguna.user.id)
    .fetch_one(&state.db)
    .await
    .map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({ "data": data, "meta": { "belum_dibaca": belum } })),
    ))
}

/// POST /api/notifikasi/baca-semua — satu UPDATE massal.
pub async fn baca_semua(
    State(state): State<AppState>,
    pengguna: PenggunaAuth,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let hasil = sqlx::query(
        "UPDATE notifications SET read_at = now(), updated_at = now() \
         WHERE notifiable_type = 'App\\Models\\User' AND notifiable_id = $1 AND read_at IS NULL",
    )
    .bind(pengguna.user.id)
    .execute(&state.db)
    .await
    .map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "ditandai": hasil.rows_affected() } })),
    ))
}

/// POST /api/notifikasi/{id}/baca — idempoten; milik akun lain = 404.
pub async fn baca(
    State(state): State<AppState>,
    pengguna: PenggunaAuth,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let uuid = match uuid::Uuid::parse_str(&id) {
        Ok(u) => u,
        Err(_) => {
            return Err(galat_legacy(&format!(
                "No query results for model [App\\Notifications\\DatabaseNotification] {id}"
            )));
        }
    };

    let hasil = sqlx::query(
        "UPDATE notifications SET read_at = COALESCE(read_at, now()), updated_at = now() \
         WHERE id = $1::uuid AND notifiable_type = 'App\\Models\\User' AND notifiable_id = $2",
    )
    .bind(uuid.to_string())
    .bind(pengguna.user.id)
    .execute(&state.db)
    .await
    .map_err(galat_server)?;

    if hasil.rows_affected() == 0 {
        return Err(galat_legacy(&format!(
            "No query results for model [App\\Notifications\\DatabaseNotification] {id}"
        )));
    }

    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "pesan": "Ditandai terbaca." } })),
    ))
}

async fn matriks_efektif(db: &sqlx::PgPool, user_id: i64) -> sqlx::Result<Value> {
    let rows: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT peristiwa, kanal, aktif FROM pengaturan_notifikasi WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?;
    let tersimpan: HashMap<(String, String), bool> =
        rows.into_iter().map(|(p, k, a)| ((p, k), a)).collect();

    let mut hasil = Map::new();
    for peristiwa in SEMUA {
        let mut kanal = Map::new();
        for nama in KANAL {
            let aktif = tersimpan
                .get(&(peristiwa.to_string(), nama.to_string()))
                .copied()
                .unwrap_or_else(|| bawaan_aktif(peristiwa, nama));
            kanal.insert(nama.to_string(), Value::Bool(aktif));
        }
        hasil.insert(peristiwa.to_string(), Value::Object(kanal));
    }
    Ok(Value::Object(hasil))
}

fn meta() -> Value {
    let label_peristiwa: Map<String, Value> = SEMUA
        .iter()
        .map(|p| (p.to_string(), Value::String(label(p).to_string())))
        .collect();
    json!({
        "peristiwa": SEMUA,
        "label_peristiwa": label_peristiwa,
        "kanal": KANAL,
        "label_kanal": { "in_app": "Dalam aplikasi", "email": "Email" },
        "kanal_wajib": ["in_app"]
    })
}

/// GET /api/pengaturan-notifikasi — matriks efektif penuh 9×2.
pub async fn pengaturan_show(
    State(state): State<AppState>,
    pengguna: PenggunaAuth,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let matriks = matriks_efektif(&state.db, pengguna.user.id)
        .await
        .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "matriks": matriks }, "meta": meta() })),
    ))
}

/// Nilai boolean Laravel: true/false, 0/1, "0"/"1".
fn sebagai_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => match n.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        Value::String(s) if s == "0" => Some(false),
        Value::String(s) if s == "1" => Some(true),
        _ => None,
    }
}

/// PUT /api/pengaturan-notifikasi — hanya penyimpangan dari bawaan disimpan.
pub async fn pengaturan_update(
    State(state): State<AppState>,
    pengguna: PenggunaAuth,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let matriks = match bodi.get("matriks") {
        None | Some(Value::Null) => {
            return Err(galat_json("matriks", "Matriks pengaturan wajib dikirim."));
        }
        Some(Value::Object(m)) if m.is_empty() => {
            return Err(galat_json("matriks", "Matriks pengaturan wajib dikirim."));
        }
        Some(Value::Object(m)) => m,
        Some(_) => {
            return Err(galat_json(
                "matriks",
                "Matriks pengaturan harus berupa objek.",
            ));
        }
    };

    // Kaidah dasar dulu; after() baru berjalan bila tidak ada galat.
    for (peristiwa, kanal) in matriks {
        if !kanal.is_object() {
            return Err(galat_json(
                &format!("matriks.{peristiwa}"),
                "Setiap peristiwa harus berisi pasangan kanal dan nilai.",
            ));
        }
        for (nama, nilai) in kanal.as_object().expect("sudah dicek objek") {
            if sebagai_bool(nilai).is_none() {
                return Err(galat_json(
                    &format!("matriks.{peristiwa}.{nama}"),
                    "Nilai kanal harus benar atau salah.",
                ));
            }
        }
    }
    for peristiwa in matriks.keys() {
        if !dikenal(peristiwa) {
            return Err(galat_json(
                "matriks",
                &format!("Peristiwa \"{peristiwa}\" tidak dikenal."),
            ));
        }
    }
    for (peristiwa, kanal) in matriks {
        for nama in kanal.as_object().expect("sudah dicek objek").keys() {
            if !dikenal_kanal(nama) {
                return Err(galat_json(
                    "matriks",
                    &format!("Kanal \"{nama}\" pada peristiwa \"{peristiwa}\" tidak dikenal."),
                ));
            }
        }
    }

    let user_id = pengguna.user.id;
    let mut tx = state.db.begin().await.map_err(galat_server)?;

    let peristiwa: Vec<String> = matriks.keys().cloned().collect();
    sqlx::query("DELETE FROM pengaturan_notifikasi WHERE user_id = $1 AND peristiwa = ANY($2)")
        .bind(user_id)
        .bind(&peristiwa)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;

    for (nama_peristiwa, kanal) in matriks {
        for (nama_kanal, nilai) in kanal.as_object().expect("sudah dicek objek") {
            let aktif = if nama_kanal == "in_app" {
                true
            } else {
                sebagai_bool(nilai).expect("sudah divalidasi")
            };
            if aktif == bawaan_aktif(nama_peristiwa, nama_kanal) {
                continue;
            }
            sqlx::query(
                "INSERT INTO pengaturan_notifikasi (user_id, peristiwa, kanal, aktif) \
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(user_id)
            .bind(nama_peristiwa)
            .bind(nama_kanal)
            .bind(aktif)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
        }
    }
    tx.commit().await.map_err(galat_server)?;

    let matriks = matriks_efektif(&state.db, user_id)
        .await
        .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": { "matriks": matriks },
            "meta": { "pesan": "Pengaturan notifikasi disimpan." }
        })),
    ))
}

/// `PengaturanKanal::aktif` — baris tersimpan menang; selain itu bawaan.
pub(crate) async fn kanal_aktif(
    koneksi: &mut sqlx::PgConnection,
    user_id: i64,
    peristiwa: &str,
    kanal: &str,
) -> sqlx::Result<bool> {
    let baris: Option<bool> = sqlx::query_scalar(
        "SELECT aktif FROM pengaturan_notifikasi \
         WHERE user_id = $1 AND peristiwa = $2 AND kanal = $3",
    )
    .bind(user_id)
    .bind(peristiwa)
    .bind(kanal)
    .fetch_optional(koneksi)
    .await?;
    Ok(baris.unwrap_or_else(|| bawaan_aktif(peristiwa, kanal)))
}

/// Tulis satu notifikasi in-app DI DALAM transaksi perubahan.
pub(crate) async fn kirim_in_app(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: i64,
    peristiwa: &str,
    judul: &str,
    pesan: &str,
    tautan: Option<&str>,
) -> sqlx::Result<()> {
    if !kanal_aktif(&mut *tx, user_id, peristiwa, "in_app").await? {
        return Ok(());
    }
    let isi = json!({
        "peristiwa": peristiwa,
        "label_peristiwa": label(peristiwa),
        "judul": judul,
        "pesan": pesan,
        "tautan": tautan,
    });
    sqlx::query(
        "INSERT INTO notifications (id, type, notifiable_type, notifiable_id, data, created_at, updated_at) \
         VALUES ($1::uuid, 'App\\Notifications\\NotifikasiKos', 'App\\Models\\User', $2, $3, now(), now())",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(user_id)
    .bind(isi.to_string())
    .execute(&mut **tx)
    .await?;
    Ok(())
}
