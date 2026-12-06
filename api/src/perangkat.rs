//! Kredensial perangkat kos (K-16) — WiFi, CCTV, RFID.
//!
//! Sandi disimpan dengan cast `encrypted` Laravel (lihat `kripto.rs`) dan
//! tidak pernah ikut di daftar: daftar hanya mengirim `ada_sandi`. Sandi utuh
//! hanya keluar lewat `GET /perangkat/{id}/sandi` dan `GET /penghuni/perangkat`
//! (khusus WiFi aktif untuk penghuni yang punya kontrak aktif).
//!
//! Wewenangnya `kelola_kamar`, bukan wewenang kesembilan: K-16 menyerahkan
//! bentuk wewenangnya ke desain fase ini, dan daftar wewenang terkunci di SPEC §5.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::AppState;
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::kripto;
use crate::pengguna::{Pengguna, peran, wewenang};

const JENIS: [&str; 4] = ["wifi", "cctv", "rfid", "lainnya"];

fn label_jenis(jenis: &str) -> &str {
    match jenis {
        "wifi" => "WiFi",
        "cctv" => "CCTV",
        "rfid" => "Kartu RFID",
        _ => "Lainnya",
    }
}

fn tidak_ditemukan() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Perangkat tidak ditemukan." })),
    )
}

fn galat_sandi() -> (StatusCode, Json<Value>) {
    tracing::error!("APP_KEY tidak ada atau sandi perangkat tidak bisa didekripsi");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "message": "Kesalahan server." })),
    )
}

/// Satu perangkat sesudah perubahan — dipakai untuk resource dan audit.
struct Nilai {
    id: i64,
    jenis: String,
    nama: String,
    lokasi: Option<String>,
    nama_pengguna: Option<String>,
    catatan: Option<String>,
    ada_sandi: bool,
    aktif: bool,
    urutan: i64,
}

fn resource(n: &Nilai) -> Value {
    json!({
        "id": n.id,
        "jenis": n.jenis,
        "label_jenis": label_jenis(&n.jenis),
        "nama": n.nama,
        "lokasi": n.lokasi,
        "nama_pengguna": n.nama_pengguna,
        "catatan": n.catatan,
        "ada_sandi": n.ada_sandi,
        "aktif": n.aktif,
        "urutan": n.urutan
    })
}

/// Salinan audit: sama dengan resource, tanpa sandi (hanya `ada_sandi`).
fn peta(n: &Nilai) -> Value {
    json!({
        "id": n.id,
        "jenis": n.jenis,
        "nama": n.nama,
        "lokasi": n.lokasi,
        "nama_pengguna": n.nama_pengguna,
        "catatan": n.catatan,
        "ada_sandi": n.ada_sandi,
        "aktif": n.aktif,
        "urutan": n.urutan
    })
}

fn ada_sandi(sandi: &Option<String>) -> bool {
    sandi.as_deref().is_some_and(|s| !s.is_empty())
}

#[derive(sqlx::FromRow)]
struct BarisDaftar {
    id: i64,
    jenis: String,
    nama: String,
    lokasi: Option<String>,
    nama_pengguna: Option<String>,
    catatan: Option<String>,
    ada_sandi: bool,
    aktif: bool,
    urutan: i64,
}

#[derive(sqlx::FromRow)]
struct BarisPerangkat {
    id: i64,
    jenis: String,
    nama: String,
    lokasi: Option<String>,
    nama_pengguna: Option<String>,
    sandi: Option<String>,
    catatan: Option<String>,
    aktif: bool,
    urutan: i64,
}

#[derive(sqlx::FromRow)]
struct BarisPenghuni {
    id: i64,
    nama: String,
    lokasi: Option<String>,
    nama_pengguna: Option<String>,
    sandi: Option<String>,
    catatan: Option<String>,
}

impl BarisPerangkat {
    fn nilai(&self) -> Nilai {
        Nilai {
            id: self.id,
            jenis: self.jenis.clone(),
            nama: self.nama.clone(),
            lokasi: self.lokasi.clone(),
            nama_pengguna: self.nama_pengguna.clone(),
            catatan: self.catatan.clone(),
            ada_sandi: ada_sandi(&self.sandi),
            aktif: self.aktif,
            urutan: self.urutan,
        }
    }
}

/// GET /api/perangkat?aktif= — peran pemilik|pengelola.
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

    let rows: Vec<BarisDaftar> = sqlx::query_as(
        "SELECT id, jenis, nama, lokasi, nama_pengguna, catatan, \
                (sandi IS NOT NULL AND sandi <> '') AS ada_sandi, aktif, urutan::bigint AS urutan \
         FROM perangkat WHERE ($1::boolean IS NULL OR aktif = $1) ORDER BY urutan, id",
    )
    .bind(filter)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": rows.iter().map(|r| json!({
                "id": r.id,
                "jenis": r.jenis,
                "label_jenis": label_jenis(&r.jenis),
                "nama": r.nama,
                "lokasi": r.lokasi,
                "nama_pengguna": r.nama_pengguna,
                "catatan": r.catatan,
                "ada_sandi": r.ada_sandi,
                "aktif": r.aktif,
                "urutan": r.urutan
            })).collect::<Vec<_>>(),
            "meta": {
                "jenis": JENIS,
                "label_jenis": {
                    "wifi": "WiFi", "cctv": "CCTV", "rfid": "Kartu RFID", "lainnya": "Lainnya"
                }
            }
        })),
    ))
}

#[derive(Default)]
struct Masukan {
    jenis: Option<String>,
    nama: String,
    lokasi: Option<Option<String>>,
    nama_pengguna: Option<Option<String>>,
    sandi: Option<Option<String>>,
    catatan: Option<Option<String>>,
    aktif: Option<bool>,
    urutan: Option<i64>,
}

fn teks_opsional(
    bodi: &Value,
    bidang: &str,
) -> Result<Option<Option<String>>, (StatusCode, Json<Value>)> {
    match bodi.get(bidang) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => {
            let t = s.trim();
            Ok(Some((!t.is_empty()).then(|| t.to_string())))
        }
        Some(_) => Err(galat_bidang(
            &format!("{bidang} harus berupa teks."),
            bidang,
        )),
    }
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

fn batas_teks(
    nilai: &Option<Option<String>>,
    maks: usize,
    pesan: &str,
    bidang: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    if let Some(Some(s)) = nilai
        && s.chars().count() > maks
    {
        return Err(galat_bidang(pesan, bidang));
    }
    Ok(())
}

/// SimpanPerangkatRequest parity. Urutan galat mengikuti urutan aturan Laravel.
fn validasi(bodi: &Value) -> Result<Masukan, (StatusCode, Json<Value>)> {
    let jenis = match bodi.get("jenis") {
        None => None,
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                return Err(galat_bidang("jenis harus berupa teks.", "jenis"));
            }
            if !JENIS.contains(&t) {
                return Err(galat_bidang(
                    "Jenis perangkat harus WiFi, CCTV, kartu RFID, atau lainnya.",
                    "jenis",
                ));
            }
            Some(t.to_string())
        }
        Some(_) => return Err(galat_bidang("jenis harus berupa teks.", "jenis")),
    };

    let nama = match bodi.get("nama") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return Err(galat_bidang("nama harus berupa teks.", "nama")),
    };
    if nama.is_empty() {
        return Err(galat_bidang("Nama perangkat wajib diisi.", "nama"));
    }
    if nama.chars().count() < 2 {
        return Err(galat_bidang("Nama perangkat minimal 2 huruf.", "nama"));
    }
    if nama.chars().count() > 60 {
        return Err(galat_bidang("Nama perangkat maksimal 60 huruf.", "nama"));
    }

    let lokasi = teks_opsional(bodi, "lokasi")?;
    batas_teks(&lokasi, 80, "Letak perangkat maksimal 80 huruf.", "lokasi")?;
    let nama_pengguna = teks_opsional(bodi, "nama_pengguna")?;
    batas_teks(
        &nama_pengguna,
        80,
        "Nama pengguna atau SSID maksimal 80 huruf.",
        "nama_pengguna",
    )?;
    let sandi = teks_opsional(bodi, "sandi")?;
    batas_teks(&sandi, 120, "Sandi maksimal 120 huruf.", "sandi")?;
    let catatan = teks_opsional(bodi, "catatan")?;
    batas_teks(&catatan, 200, "Catatan maksimal 200 huruf.", "catatan")?;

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
            .ok_or_else(|| galat_bidang("Urutan harus angka bulat.", "urutan"))?;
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
        jenis,
        nama,
        lokasi,
        nama_pengguna,
        sandi,
        catatan,
        aktif,
        urutan,
    })
}

async fn baca(state: &AppState, id: i64) -> Result<BarisPerangkat, (StatusCode, Json<Value>)> {
    let row: Option<BarisPerangkat> = sqlx::query_as(
        "SELECT id, jenis, nama, lokasi, nama_pengguna, sandi, catatan, aktif, urutan::bigint AS urutan \
         FROM perangkat WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    row.ok_or_else(tidak_ditemukan)
}

/// POST /api/perangkat — 201; tx: INSERT + audit perangkat.tambah.
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let m = validasi(&bodi)?;
    let sandi_tertulis = match m.sandi.as_ref().and_then(|v| v.as_deref()) {
        Some(s) => Some(kripto::enkripsi(s).map_err(|_| galat_sandi())?),
        None => None,
    };

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO perangkat (jenis, nama, lokasi, nama_pengguna, sandi, catatan, aktif, urutan) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
    )
    .bind(m.jenis.clone().unwrap_or_else(|| "wifi".to_string()))
    .bind(&m.nama)
    .bind(m.lokasi.clone().flatten())
    .bind(m.nama_pengguna.clone().flatten())
    .bind(&sandi_tertulis)
    .bind(m.catatan.clone().flatten())
    .bind(m.aktif.unwrap_or(true))
    .bind(m.urutan.unwrap_or(0))
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    let nilai = Nilai {
        id,
        jenis: m.jenis.unwrap_or_else(|| "wifi".to_string()),
        nama: m.nama,
        lokasi: m.lokasi.flatten(),
        nama_pengguna: m.nama_pengguna.flatten(),
        catatan: m.catatan.flatten(),
        ada_sandi: sandi_tertulis.is_some(),
        aktif: m.aktif.unwrap_or(true),
        urutan: m.urutan.unwrap_or(0),
    };
    catat_entitas(
        &mut tx,
        &pengguna,
        "perangkat.tambah",
        "perangkat",
        id,
        None,
        &peta(&nilai),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": resource(&nilai) })),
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
/// Hanya kunci yang ada di `baru` yang bisa muncul (sandi_diganti ikut).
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

/// PUT /api/perangkat/{id} — hanya kolom hadir; sandi kosong = jangan ganti.
pub async fn ubah(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let lama = baca(&state, id).await?;
    let m = validasi(&bodi)?;

    let mut baru = lama.nilai();
    if let Some(j) = m.jenis {
        baru.jenis = j;
    }
    baru.nama = m.nama;
    if let Some(v) = m.lokasi {
        baru.lokasi = v;
    }
    if let Some(v) = m.nama_pengguna {
        baru.nama_pengguna = v;
    }
    if let Some(v) = m.catatan {
        baru.catatan = v;
    }
    if let Some(v) = m.aktif {
        baru.aktif = v;
    }
    if let Some(v) = m.urutan {
        baru.urutan = v;
    }

    let sandi_baru = m.sandi.flatten();
    let sandi_tertulis = match &sandi_baru {
        Some(s) => {
            baru.ada_sandi = true;
            Some(kripto::enkripsi(s).map_err(|_| galat_sandi())?)
        }
        None => lama.sandi.clone(),
    };

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query(
        "UPDATE perangkat SET jenis = $1, nama = $2, lokasi = $3, nama_pengguna = $4, \
                sandi = $5, catatan = $6, aktif = $7, urutan = $8, updated_at = now() WHERE id = $9",
    )
    .bind(&baru.jenis)
    .bind(&baru.nama)
    .bind(&baru.lokasi)
    .bind(&baru.nama_pengguna)
    .bind(&sandi_tertulis)
    .bind(&baru.catatan)
    .bind(baru.aktif)
    .bind(baru.urutan)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    let mut sesudah = peta(&baru);
    if sandi_baru.is_some() {
        sesudah["sandi_diganti"] = json!(true);
    }
    let (nilai_lama, nilai_baru) = selisih(&peta(&lama.nilai()), &sesudah);
    let berubah = nilai_baru.as_object().is_some_and(|o| !o.is_empty());
    if berubah {
        catat_entitas(
            &mut tx,
            &pengguna,
            "perangkat.ubah",
            "perangkat",
            id,
            Some(nilai_lama),
            &nilai_baru,
        )
        .await?;
    }
    tx.commit().await.map_err(galat_server)?;

    Ok((StatusCode::OK, Json(json!({ "data": resource(&baru) }))))
}

/// DELETE /api/perangkat/{id} — audit perangkat.hapus menyimpan salinan lengkap.
pub async fn hapus(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let lama = baca(&state, id).await?;
    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query("DELETE FROM perangkat WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    catat_entitas(
        &mut tx,
        &pengguna,
        "perangkat.hapus",
        "perangkat",
        id,
        Some(peta(&lama.nilai())),
        &Value::Null,
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;
    Ok((StatusCode::OK, Json(json!({ "data": { "id": id } }))))
}

/// GET /api/perangkat/{id}/sandi — satu-satunya tempat sandi keluar untuk pengurus.
pub async fn sandi(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    // Membaca sandi plaintext sama sensitifnya dengan menulisnya: pengelola
    // tanpa wewenang kelola_kamar tidak boleh membacanya.
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let row: Option<(i64, Option<String>)> =
        sqlx::query_as("SELECT id, sandi FROM perangkat WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    let (id, sandi) = row.ok_or_else(tidak_ditemukan)?;
    let sandi = match sandi {
        Some(s) => Some(kripto::dekripsi(&s).map_err(|_| galat_sandi())?),
        None => None,
    };
    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "id": id, "sandi": sandi } })),
    ))
}

/// GET /api/penghuni/perangkat — WiFi aktif, sandi ikut; tanpa kontrak aktif
/// (200) `{"data":[]}`.
pub async fn index_penghuni(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["penghuni"])?;
    let ada: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM kontrak k JOIN users u ON u.penghuni_id = k.penghuni_id \
         WHERE u.id = $1 AND k.status = 'aktif' LIMIT 1",
    )
    .bind(pengguna.user.id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    if ada.is_none() {
        return Ok((StatusCode::OK, Json(json!({ "data": [] }))));
    }

    let rows: Vec<BarisPenghuni> = sqlx::query_as(
        "SELECT id, nama, lokasi, nama_pengguna, sandi, catatan FROM perangkat \
             WHERE jenis = 'wifi' AND aktif ORDER BY urutan, id",
    )
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let mut data = Vec::with_capacity(rows.len());
    for baris in rows {
        let sandi = match baris.sandi {
            Some(s) => Some(kripto::dekripsi(&s).map_err(|_| galat_sandi())?),
            None => None,
        };
        data.push(json!({
            "id": baris.id,
            "nama": baris.nama,
            "lokasi": baris.lokasi,
            "nama_pengguna": baris.nama_pengguna,
            "sandi": sandi,
            "catatan": baris.catatan
        }));
    }
    Ok((StatusCode::OK, Json(json!({ "data": data }))))
}
