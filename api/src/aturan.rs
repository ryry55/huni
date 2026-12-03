//! Aturan kos (T19) — bacaan portal, bukan angka uang.
//!
//! Aturan tetap berjejak walau tidak menyentuh uang: aturan adalah dasar
//! menegur penghuni, dan "aturan apa yang berlaku saat saya menandatangani"
//! hanya bisa dijawab kalau perubahan dan penghapusannya tercatat.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::AppState;
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::pengguna::{Pengguna, peran, wewenang};

/// Saran layar, bukan enum basis data — kategori teks bebas.
const KATEGORI_UMUM: [&str; 6] = [
    "umum",
    "kebersihan",
    "keamanan",
    "tamu",
    "pembayaran",
    "lainnya",
];

fn tidak_ditemukan() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Aturan tidak ditemukan." })),
    )
}

#[derive(sqlx::FromRow)]
pub(crate) struct BarisAturan {
    id: i64,
    judul: String,
    isi: String,
    kategori: String,
    sanksi: Option<String>,
    aktif: bool,
    urutan: i64,
}

pub(crate) fn resource(a: &BarisAturan) -> Value {
    json!({
        "id": a.id,
        "judul": a.judul,
        "isi": a.isi,
        "kategori": a.kategori,
        "sanksi": a.sanksi,
        "aktif": a.aktif,
        "urutan": a.urutan
    })
}

/// Salinan audit aturan: kolom domain saja, tanpa id.
fn peta(a: &BarisAturan) -> Value {
    json!({
        "judul": a.judul,
        "kategori": a.kategori,
        "isi": a.isi,
        "sanksi": a.sanksi,
        "urutan": a.urutan,
        "aktif": a.aktif
    })
}

/// GET /api/aturan?aktif= — peran pemilik|pengelola.
pub async fn index(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let filter = q
        .get("aktif")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));

    let rows: Vec<BarisAturan> = sqlx::query_as(
        "SELECT id, judul, isi, kategori, sanksi, aktif, urutan::bigint AS urutan FROM aturan_kos \
         WHERE ($1::boolean IS NULL OR aktif = $1) ORDER BY urutan, id",
    )
    .bind(filter)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": rows.iter().map(resource).collect::<Vec<_>>(),
            "meta": { "kategori": KATEGORI_UMUM }
        })),
    ))
}

#[derive(Default)]
struct Masukan {
    judul: String,
    isi: String,
    kategori: Option<String>,
    sanksi: Option<Option<String>>,
    aktif: Option<bool>,
    urutan: Option<i64>,
}

fn boolean(v: &Value, bidang: &str) -> Result<bool, (StatusCode, Json<Value>)> {
    let nilai = match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) if n.as_i64() == Some(1) => Some(true),
        Value::Number(n) if n.as_i64() == Some(0) => Some(false),
        Value::String(s) if s == "1" => Some(true),
        Value::String(s) if s == "0" => Some(false),
        _ => None,
    };
    nilai.ok_or_else(|| {
        galat_bidang(
            &format!("{bidang} harus bernilai benar atau salah."),
            bidang,
        )
    })
}

/// SimpanAturanRequest parity. Urutan galat mengikuti urutan aturan Laravel.
fn validasi(bodi: &Value) -> Result<Masukan, (StatusCode, Json<Value>)> {
    let judul = match bodi.get("judul") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return Err(galat_bidang("judul harus berupa teks.", "judul")),
    };
    if judul.is_empty() {
        return Err(galat_bidang("Judul aturan wajib diisi.", "judul"));
    }
    if judul.chars().count() > 120 {
        return Err(galat_bidang("Judul aturan maksimal 120 karakter.", "judul"));
    }

    let isi = match bodi.get("isi") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return Err(galat_bidang("isi harus berupa teks.", "isi")),
    };
    if isi.is_empty() {
        return Err(galat_bidang("Isi aturan wajib diisi.", "isi"));
    }
    if isi.chars().count() > 5000 {
        return Err(galat_bidang("Isi aturan maksimal 5000 karakter.", "isi"));
    }

    let kategori = match bodi.get("kategori") {
        None => None,
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                // ConvertEmptyStringsToNull + `sometimes|string`: "" ditolak,
                // bukan jatuh ke default kolom ('umum') seperti kunci absen.
                return Err(galat_bidang("kategori harus berupa teks.", "kategori"));
            }
            if t.chars().count() > 40 {
                return Err(galat_bidang(
                    "kategori tidak boleh lebih dari 40 karakter.",
                    "kategori",
                ));
            }
            Some(t.to_string())
        }
        Some(_) => return Err(galat_bidang("kategori harus berupa teks.", "kategori")),
    };

    let sanksi = match bodi.get("sanksi") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.chars().count() > 200 {
                return Err(galat_bidang(
                    "sanksi tidak boleh lebih dari 200 karakter.",
                    "sanksi",
                ));
            }
            Some((!t.is_empty()).then(|| t.to_string()))
        }
        Some(_) => return Err(galat_bidang("sanksi harus berupa teks.", "sanksi")),
    };

    let aktif = match bodi.get("aktif") {
        None => None,
        Some(v) => Some(boolean(v, "aktif")?),
    };

    let urutan = match bodi.get("urutan") {
        None => None,
        Some(v) => {
            let n = match v {
                Value::Number(n) => n.as_i64(),
                Value::String(s) => s.trim().parse().ok(),
                _ => None,
            }
            .ok_or_else(|| galat_bidang("urutan harus berupa bilangan bulat.", "urutan"))?;
            if n < 0 {
                return Err(galat_bidang("urutan harus setidaknya 0.", "urutan"));
            }
            if n > 65535 {
                return Err(galat_bidang(
                    "urutan tidak boleh lebih besar dari 65535.",
                    "urutan",
                ));
            }
            Some(n)
        }
    };

    Ok(Masukan {
        judul,
        isi,
        kategori,
        sanksi,
        aktif,
        urutan,
    })
}

async fn baca(state: &AppState, id: i64) -> Result<BarisAturan, (StatusCode, Json<Value>)> {
    let row: Option<BarisAturan> = sqlx::query_as(
        "SELECT id, judul, isi, kategori, sanksi, aktif, urutan::bigint AS urutan FROM aturan_kos WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    row.ok_or_else(tidak_ditemukan)
}

/// POST /api/aturan — 201; tx: INSERT + audit aturan.tambah (tanpa id).
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let m = validasi(&bodi)?;

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO aturan_kos (judul, isi, kategori, sanksi, aktif, urutan) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(&m.judul)
    .bind(&m.isi)
    .bind(m.kategori.clone().unwrap_or_else(|| "umum".to_string()))
    .bind(m.sanksi.clone().flatten())
    .bind(m.aktif.unwrap_or(true))
    .bind(m.urutan.unwrap_or(0))
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    let baris = BarisAturan {
        id,
        judul: m.judul,
        isi: m.isi,
        kategori: m.kategori.unwrap_or_else(|| "umum".to_string()),
        sanksi: m.sanksi.flatten(),
        aktif: m.aktif.unwrap_or(true),
        urutan: m.urutan.unwrap_or(0),
    };
    catat_entitas(
        &mut tx,
        &pengguna,
        "aturan.tambah",
        "aturan_kos",
        id,
        None,
        &peta(&baris),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": resource(&baris) })),
    ))
}

/// `strval` PHP — perbandingan audit memakai nilai sebagai teks.
fn strval(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::Bool(true)) => "1".to_string(),
        Some(Value::Bool(false)) => String::new(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// `array_diff_assoc(array_map('strval', …))` — hanya kolom berubah.
fn selisih(lama: &Value, baru: &Value) -> (Value, Value) {
    let (Some(l), Some(b)) = (lama.as_object(), baru.as_object()) else {
        return (json!({}), json!({}));
    };
    let mut lama_ubah = serde_json::Map::new();
    let mut baru_ubah = serde_json::Map::new();
    for (k, v) in b {
        if strval(l.get(k)) != strval(Some(v)) {
            if let Some(nilai) = l.get(k) {
                lama_ubah.insert(k.clone(), nilai.clone());
            }
            baru_ubah.insert(k.clone(), v.clone());
        }
    }
    let ke = |m: serde_json::Map<String, Value>| {
        if m.is_empty() {
            json!([])
        } else {
            Value::Object(m)
        }
    };
    (ke(lama_ubah), ke(baru_ubah))
}

/// PUT /api/aturan/{id} — hanya kolom hadir; judul dan isi tetap wajib.
pub async fn ubah(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let lama = baca(&state, id).await?;
    let m = validasi(&bodi)?;

    let baru = BarisAturan {
        id,
        judul: m.judul,
        isi: m.isi,
        kategori: m.kategori.unwrap_or(lama.kategori.clone()),
        sanksi: m.sanksi.unwrap_or(lama.sanksi.clone()),
        aktif: m.aktif.unwrap_or(lama.aktif),
        urutan: m.urutan.unwrap_or(lama.urutan),
    };

    let (nilai_lama, nilai_baru) = selisih(&peta(&lama), &peta(&baru));
    let berubah = nilai_baru.as_object().is_some_and(|o| !o.is_empty());

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query(
        "UPDATE aturan_kos SET judul = $1, isi = $2, kategori = $3, sanksi = $4, \
                aktif = $5, urutan = $6, updated_at = now() WHERE id = $7",
    )
    .bind(&baru.judul)
    .bind(&baru.isi)
    .bind(&baru.kategori)
    .bind(&baru.sanksi)
    .bind(baru.aktif)
    .bind(baru.urutan)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    if berubah {
        catat_entitas(
            &mut tx,
            &pengguna,
            "aturan.ubah",
            "aturan_kos",
            id,
            Some(nilai_lama),
            &nilai_baru,
        )
        .await?;
    }
    tx.commit().await.map_err(galat_server)?;

    Ok((StatusCode::OK, Json(json!({ "data": resource(&baru) }))))
}

/// DELETE /api/aturan/{id} — audit aturan.hapus menyimpan salinan lengkap.
pub async fn hapus(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let lama = baca(&state, id).await?;
    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query("DELETE FROM aturan_kos WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    catat_entitas(
        &mut tx,
        &pengguna,
        "aturan.hapus",
        "aturan_kos",
        id,
        Some(peta(&lama)),
        &Value::Null,
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;
    Ok((StatusCode::OK, Json(json!({ "data": { "id": id } }))))
}
