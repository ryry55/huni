//! Rekening & gambar QRIS tujuan pembayaran — RekeningController parity
//! (REV-UI-05).
//!
//! Bukan append-only: mengganti nomor hari ini tidak mengubah tagihan bulan
//! lalu, karena tagihan tidak pernah membaca rekening. Yang dijaga adalah
//! jejaknya — tiga aksi audit membawa salinan lengkap tanpa bytes gambar.

use std::collections::HashMap;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use serde_json::{Value, json};

use crate::AppState;
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::pengguna::{Pengguna, peran};

/// 2 MiB — `Rekening::BATAS_GAMBAR`.
const BATAS_GAMBAR: usize = 2 * 1024 * 1024;

const MIME_GAMBAR: [(&str, &str); 3] = [
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/webp", "webp"),
];

const PESAN_MAKS_GAMBAR: &str =
    "Gambar maksimal 2 MB. Foto QRIS dari ponsel biasanya di bawah 400 kB.";
const PESAN_GAGAL_UNGGAH: &str = "Gambar gagal diunggah. Coba pilih ulang berkasnya.";
const PESAN_KOSONG: &str = "Berkas kosong. Pilih gambar QRIS yang benar.";
const PESAN_BUKAN_GAMBAR: &str = "Berkas ini bukan gambar yang bisa dibaca. Pilih berkas PNG, JPG, atau WEBP - nama berkas yang berakhiran .png tidak menjamin isinya gambar.";
const PESAN_HANYA_QRIS: &str = "Gambar hanya berlaku untuk jenis QRIS. Rekening transfer ditampilkan sebagai nomor rekening, bukan gambar.";

const SQL_BARIS: &str = "SELECT id, jenis, nama, nomor, atas_nama, catatan, gambar_mime, \
                         gambar_ukuran, aktif, urutan FROM rekening WHERE id = $1";

pub(crate) type BarisRekening = (
    i64,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i32>,
    bool,
    i16,
);

fn label_jenis(jenis: &str) -> &str {
    match jenis {
        "transfer" => "Transfer bank",
        "qris" => "QRIS",
        lain => lain,
    }
}

fn punya_gambar(r: &BarisRekening) -> bool {
    r.6.is_some() && r.7.is_some()
}

pub(crate) fn resource(r: &BarisRekening) -> Value {
    let ada = punya_gambar(r);
    json!({
        "id": r.0,
        "jenis": r.1,
        "jenis_label": label_jenis(&r.1),
        "nama": r.2,
        "nomor": r.3,
        "atas_nama": r.4,
        "catatan": r.5,
        "punya_gambar": ada,
        "gambar_mime": r.6,
        "gambar_ukuran": r.7,
        "gambar_path": if ada { json!(format!("/rekening/{}/gambar", r.0)) } else { Value::Null },
        "aktif": r.8,
        "urutan": r.9,
    })
}

/// Salinan audit — tanpa bytes gambar, dan tanpa `jenis_label`/`gambar_path`
/// (Laravel `salinan()`).
fn salinan(r: &BarisRekening) -> Value {
    json!({
        "id": r.0,
        "jenis": r.1,
        "nama": r.2,
        "nomor": r.3,
        "atas_nama": r.4,
        "catatan": r.5,
        "punya_gambar": punya_gambar(r),
        "gambar_mime": r.6,
        "gambar_ukuran": r.7,
        "aktif": r.8,
        "urutan": r.9,
    })
}

fn tidak_ditemukan() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Rekening tidak ditemukan." })),
    )
}

fn tanpa_gambar() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Rekening ini tidak punya gambar." })),
    )
}

fn galat_berkas() -> (StatusCode, Json<Value>) {
    galat_bidang("Berkas tidak terbaca.", "gambar")
}

/// GET /api/rekening?aktif=1 — peran pemilik|pengelola.
///
/// Kolom `gambar` sengaja tidak di-SELECT: daftar hanya perlu tahu apakah
/// gambarnya ada, dan bytes satu rekening bisa ratusan kilobyte.
pub async fn index(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;

    // Laravel `filled` + `boolean`: nilai kosong = tanpa filter; selain
    // "1/true/on/yes" dianggap false.
    let filter = q
        .get("aktif")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));

    let rows: Vec<BarisRekening> = sqlx::query_as(
        "SELECT id, jenis, nama, nomor, atas_nama, catatan, gambar_mime, \
                gambar_ukuran, aktif, urutan FROM rekening \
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
            "meta": {
                "jenis": ["transfer", "qris"],
                "label_jenis": { "transfer": "Transfer bank", "qris": "QRIS" },
                "batas_gambar": BATAS_GAMBAR,
                "mime_gambar": MIME_GAMBAR.iter().map(|(m, _)| *m).collect::<Vec<_>>(),
            }
        })),
    ))
}

/// Masukan mentah dari JSON atau multipart.
///
/// `Option<Option<String>>`: `None` = kolom tidak hadir (jangan diubah saat
/// update), `Some(None)` = hadir sebagai null/kosong (simpan NULL).
#[derive(Default)]
struct Masukan {
    jenis: Option<String>,
    nama: Option<String>,
    nomor: Option<Option<String>>,
    atas_nama: Option<Option<String>>,
    catatan: Option<Option<String>>,
    gambar: Option<Vec<u8>>,
    hapus_gambar: bool,
    aktif: Option<bool>,
    urutan: Option<i64>,
}

fn teks(v: &Value, bidang: &str) -> Result<Option<String>, (StatusCode, Json<Value>)> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) => {
            let t = s.trim();
            Ok((!t.is_empty()).then(|| t.to_string()))
        }
        _ => Err(galat_bidang(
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

fn batas_urutan(n: i64) -> Result<i64, (StatusCode, Json<Value>)> {
    if n < 0 {
        return Err(galat_bidang("urutan harus setidaknya 0.", "urutan"));
    }
    if n > 65535 {
        return Err(galat_bidang(
            "urutan tidak boleh lebih besar dari 65535.",
            "urutan",
        ));
    }
    Ok(n)
}

fn bulat(v: &Value) -> Result<i64, (StatusCode, Json<Value>)> {
    let n = match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .ok_or_else(|| galat_bidang("urutan harus berupa bilangan bulat.", "urutan"))?;
    batas_urutan(n)
}

fn dari_json(bodi: &[u8]) -> Result<Masukan, (StatusCode, Json<Value>)> {
    let v: Value = serde_json::from_slice(bodi).unwrap_or(Value::Null);
    let Some(map) = v.as_object() else {
        return Ok(Masukan::default());
    };

    let mut m = Masukan::default();
    if let Some(x) = map.get("jenis") {
        m.jenis = teks(x, "jenis")?;
    }
    if let Some(x) = map.get("nama") {
        m.nama = teks(x, "nama")?;
    }
    if let Some(x) = map.get("nomor") {
        m.nomor = Some(teks(x, "nomor")?);
    }
    if let Some(x) = map.get("atas_nama") {
        m.atas_nama = Some(teks(x, "atas_nama")?);
    }
    if let Some(x) = map.get("catatan") {
        m.catatan = Some(teks(x, "catatan")?);
    }
    if map.contains_key("gambar") {
        // Berkas hanya bisa datang lewat multipart; JSON tidak punya file.
        return Err(galat_bidang(PESAN_GAGAL_UNGGAH, "gambar"));
    }
    if let Some(x) = map.get("hapus_gambar") {
        m.hapus_gambar = boolean(x, "hapus_gambar")?;
    }
    if let Some(x) = map.get("aktif") {
        m.aktif = Some(boolean(x, "aktif")?);
    }
    if let Some(x) = map.get("urutan") {
        m.urutan = Some(bulat(x)?);
    }
    Ok(m)
}

fn boolean_teks(mentah: &str, bidang: &str) -> Result<bool, (StatusCode, Json<Value>)> {
    match mentah.trim() {
        "1" => Ok(true),
        "0" => Ok(false),
        _ => Err(galat_bidang(
            &format!("{bidang} harus bernilai benar atau salah."),
            bidang,
        )),
    }
}

async fn dari_multipart(body: Bytes, batas: String) -> Result<Masukan, (StatusCode, Json<Value>)> {
    let mut m = Masukan::default();
    let mut stream = multer::Multipart::new(
        futures_util::stream::once(async { Ok::<_, std::io::Error>(body) }),
        batas,
    );
    while let Some(bidang) = stream.next_field().await.map_err(|_| galat_berkas())? {
        let nama = bidang.name().unwrap_or("").to_string();
        if nama == "gambar" {
            let nama_berkas = bidang.file_name().unwrap_or("").to_string();
            let isi = bidang
                .bytes()
                .await
                .map_err(|_| galat_bidang(PESAN_GAGAL_UNGGAH, "gambar"))?;
            // Kolom berkas kosong dari peramban (`filename=""`, 0 byte) berarti
            // tidak ada berkas — Laravel `hasFile` false. Berkas nol byte yang
            // benar-benar dipilih tetap dikirim supaya `kosong()` menjawab.
            if !nama_berkas.is_empty() || !isi.is_empty() {
                m.gambar = Some(isi.to_vec());
            }
            continue;
        }

        let mentah = bidang.text().await.map_err(|_| galat_berkas())?;
        let nilai = {
            let t = mentah.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        };
        match nama.as_str() {
            "jenis" => m.jenis = nilai,
            "nama" => m.nama = nilai,
            "nomor" => m.nomor = Some(nilai),
            "atas_nama" => m.atas_nama = Some(nilai),
            "catatan" => m.catatan = Some(nilai),
            "hapus_gambar" => m.hapus_gambar = boolean_teks(&mentah, "hapus_gambar")?,
            "aktif" => m.aktif = Some(boolean_teks(&mentah, "aktif")?),
            "urutan" => {
                let n = mentah
                    .trim()
                    .parse()
                    .map_err(|_| galat_bidang("urutan harus berupa bilangan bulat.", "urutan"))?;
                m.urutan = Some(batas_urutan(n)?);
            }
            "_method" | "_token" => {}
            _ => {}
        }
    }
    Ok(m)
}

async fn masukan(headers: &HeaderMap, body: Bytes) -> Result<Masukan, (StatusCode, Json<Value>)> {
    let tipe = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if tipe.starts_with("multipart/form-data") {
        let batas = tipe
            .split(';')
            .find_map(|s| s.trim().strip_prefix("boundary="))
            .ok_or_else(galat_berkas)?
            .trim_matches('"')
            .to_string();
        return dari_multipart(body, batas).await;
    }
    dari_json(&body)
}

/// SimpanRekeningRequest parity; urutan mengikuti urutan aturan Laravel.
fn validasi(m: &Masukan) -> Result<(), (StatusCode, Json<Value>)> {
    if let Some(j) = &m.jenis
        && j != "transfer"
        && j != "qris"
    {
        return Err(galat_bidang(
            "Jenis rekening harus transfer atau qris.",
            "jenis",
        ));
    }

    let Some(nama) = &m.nama else {
        return Err(galat_bidang(
            "Sebutkan nama bank atau penyedia QRIS-nya.",
            "nama",
        ));
    };
    if nama.chars().count() > 60 {
        return Err(galat_bidang(
            "Nama bank atau penyedia maksimal 60 karakter.",
            "nama",
        ));
    }
    if let Some(Some(n)) = &m.nomor
        && n.chars().count() > 60
    {
        return Err(galat_bidang(
            "Nomor rekening maksimal 60 karakter.",
            "nomor",
        ));
    }
    if let Some(Some(n)) = &m.atas_nama
        && n.chars().count() > 80
    {
        return Err(galat_bidang(
            "Nama pemilik rekening maksimal 80 karakter.",
            "atas_nama",
        ));
    }
    if let Some(Some(n)) = &m.catatan
        && n.chars().count() > 200
    {
        return Err(galat_bidang("Catatan maksimal 200 karakter.", "catatan"));
    }
    if let Some(isi) = &m.gambar
        && isi.len() > BATAS_GAMBAR
    {
        return Err(galat_bidang(PESAN_MAKS_GAMBAR, "gambar"));
    }
    Ok(())
}

/// getimagesize parity: tipe dari isi, bukan nama berkas.
fn deteksi_mime(isi: &[u8]) -> Option<&'static str> {
    if isi.len() >= 3 && isi[..3] == [0xFF, 0xD8, 0xFF] {
        return Some("image/jpeg");
    }
    if isi.len() >= 8 && &isi[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("image/png");
    }
    if isi.len() >= 12 && &isi[..4] == b"RIFF" && &isi[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if isi.len() >= 6 && (&isi[..6] == b"GIF87a" || &isi[..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if isi.len() >= 2 && &isi[..2] == b"BM" {
        return Some("image/bmp");
    }
    None
}

/// `number_format($n, 0, ',', '.')`.
fn angka_id(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn terlalu_besar(ukuran: usize) -> String {
    let kb = (ukuran as f64 / 1024.0).round() as i64;
    let mb = BATAS_GAMBAR / 1024 / 1024;
    format!(
        "Gambar terlalu besar ({} kB). Maksimal {} MB - cukup untuk foto QRIS dari ponsel, \
         dan lebih besar dari itu tidak akan terbaca lebih baik.",
        angka_id(kb),
        angka_id(mb as i64)
    )
}

/// `PenyimpanGambarQris::periksa` — urutan pemeriksaan sama persis.
fn periksa_gambar(isi: &[u8]) -> Result<&'static str, (StatusCode, Json<Value>)> {
    if isi.is_empty() {
        return Err(galat_bidang(PESAN_KOSONG, "gambar"));
    }
    if isi.len() > BATAS_GAMBAR {
        return Err(galat_bidang(&terlalu_besar(isi.len()), "gambar"));
    }
    let Some(mime) = deteksi_mime(isi) else {
        return Err(galat_bidang(PESAN_BUKAN_GAMBAR, "gambar"));
    };
    if !MIME_GAMBAR.iter().any(|(m, _)| *m == mime) {
        return Err(galat_bidang(
            &format!(
                "Format gambar \"{mime}\" tidak didukung. Pakai PNG, JPG, atau WEBP. \
                 SVG sengaja ditolak karena bisa memuat skrip."
            ),
            "gambar",
        ));
    }
    Ok(mime)
}

/// `simpanGambarBilaAda` — dipanggil di dalam tx; galat = rollback.
async fn simpan_gambar_bila_ada(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: i64,
    jenis: &str,
    m: &Masukan,
) -> Result<(), (StatusCode, Json<Value>)> {
    if m.hapus_gambar {
        sqlx::query(
            "UPDATE rekening SET gambar = NULL, gambar_mime = NULL, \
             gambar_ukuran = NULL, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(galat_server)?;
        return Ok(());
    }

    let Some(isi) = &m.gambar else {
        return Ok(());
    };
    if jenis != "qris" {
        return Err(galat_bidang(PESAN_HANYA_QRIS, "gambar"));
    }

    let mime = periksa_gambar(isi)?;
    sqlx::query(
        "UPDATE rekening SET gambar = decode($1, 'base64'), gambar_mime = $2, \
         gambar_ukuran = $3, updated_at = now() WHERE id = $4",
    )
    .bind(BASE64_STD.encode(isi))
    .bind(mime)
    .bind(isi.len() as i32)
    .bind(id)
    .execute(&mut **tx)
    .await
    .map_err(galat_server)?;
    Ok(())
}

async fn baca_baris(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: i64,
) -> Result<BarisRekening, (StatusCode, Json<Value>)> {
    sqlx::query_as(SQL_BARIS)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(galat_server)?
        .ok_or_else(tidak_ditemukan)
}

/// POST /api/rekening — 201, baris + gambar + audit dalam satu tx.
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let m = masukan(&headers, body).await?;
    validasi(&m)?;

    let nama = m.nama.clone().unwrap_or_default();
    let jenis = m.jenis.clone().unwrap_or_else(|| "transfer".into());
    let aktif = m.aktif.unwrap_or(true);
    let urutan = m.urutan.unwrap_or(0) as i16;

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO rekening (jenis, nama, nomor, atas_nama, catatan, aktif, urutan, \
                               created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, now(), now()) RETURNING id",
    )
    .bind(&jenis)
    .bind(&nama)
    .bind(m.nomor.clone().flatten())
    .bind(m.atas_nama.clone().flatten())
    .bind(m.catatan.clone().flatten())
    .bind(aktif)
    .bind(urutan)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    simpan_gambar_bila_ada(&mut tx, id, &jenis, &m).await?;
    let baris = baca_baris(&mut tx, id).await?;
    catat_entitas(
        &mut tx,
        &pengguna,
        "rekening.tambah",
        "rekening",
        id,
        None,
        &salinan(&baris),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": resource(&baris) })),
    ))
}

/// PUT/POST(_method=PUT) /api/rekening/{id} — hanya kolom yang hadir diubah.
pub async fn ubah(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;

    // Route model binding dulu (404), baru validasi (422).
    let lama: Option<BarisRekening> = sqlx::query_as(SQL_BARIS)
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    let lama = lama.ok_or_else(tidak_ditemukan)?;

    let m = masukan(&headers, body).await?;
    validasi(&m)?;

    let nama = m.nama.clone().unwrap_or_else(|| lama.2.clone());
    let jenis = m.jenis.clone().unwrap_or_else(|| lama.1.clone());
    let nomor = match &m.nomor {
        None => lama.3.clone(),
        Some(v) => v.clone(),
    };
    let atas_nama = match &m.atas_nama {
        None => lama.4.clone(),
        Some(v) => v.clone(),
    };
    let catatan = match &m.catatan {
        None => lama.5.clone(),
        Some(v) => v.clone(),
    };
    let aktif = m.aktif.unwrap_or(lama.8);
    let urutan = m.urutan.unwrap_or(lama.9 as i64) as i16;

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query(
        "UPDATE rekening SET jenis = $1, nama = $2, nomor = $3, atas_nama = $4, \
         catatan = $5, aktif = $6, urutan = $7, updated_at = now() WHERE id = $8",
    )
    .bind(&jenis)
    .bind(&nama)
    .bind(&nomor)
    .bind(&atas_nama)
    .bind(&catatan)
    .bind(aktif)
    .bind(urutan)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    simpan_gambar_bila_ada(&mut tx, id, &jenis, &m).await?;
    let baru = baca_baris(&mut tx, id).await?;
    catat_entitas(
        &mut tx,
        &pengguna,
        "rekening.ubah",
        "rekening",
        id,
        Some(salinan(&lama)),
        &salinan(&baru),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    Ok((StatusCode::OK, Json(json!({ "data": resource(&baru) }))))
}

/// DELETE /api/rekening/{id} — 200 `{"data":{"id":id}}`.
pub async fn hapus(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let lama: Option<BarisRekening> = sqlx::query_as(SQL_BARIS)
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    let lama = lama.ok_or_else(tidak_ditemukan)?;

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query("DELETE FROM rekening WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    catat_entitas(
        &mut tx,
        &pengguna,
        "rekening.hapus",
        "rekening",
        id,
        Some(salinan(&lama)),
        &Value::Null,
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    Ok((StatusCode::OK, Json(json!({ "data": { "id": id } }))))
}

/// GET /api/rekening/{id}/gambar — auth saja; penghuni hanya yang aktif.
pub async fn gambar(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let row: Option<(Option<Vec<u8>>, Option<String>, bool)> =
        sqlx::query_as("SELECT gambar, gambar_mime, aktif FROM rekening WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    let Some((isi, mime, aktif)) = row else {
        return Err(tidak_ditemukan());
    };

    // 404, bukan 403: penghuni tidak berhak tahu rekening lama itu masih ada.
    if pengguna.user.peran == "penghuni" && !aktif {
        return Err(tidak_ditemukan());
    }

    // `isi()` Laravel: NULL dan string kosong sama-sama "tidak punya gambar".
    let isi = isi.filter(|b| !b.is_empty()).ok_or_else(tanpa_gambar)?;
    let mime = mime.unwrap_or_else(|| "application/octet-stream".into());
    let akhiran = MIME_GAMBAR
        .iter()
        .find(|(m, _)| *m == mime)
        .map(|(_, e)| *e)
        .unwrap_or("bin");

    let mut hm = HeaderMap::new();
    let pasang = |nama: header::HeaderName, nilai: String, hm: &mut HeaderMap| {
        if let Ok(v) = HeaderValue::from_str(&nilai) {
            hm.insert(nama, v);
        }
    };
    pasang(header::CONTENT_TYPE, mime, &mut hm);
    pasang(header::CONTENT_LENGTH, isi.len().to_string(), &mut hm);
    pasang(
        header::CACHE_CONTROL,
        "private, max-age=300, no-transform".into(),
        &mut hm,
    );
    pasang(header::X_CONTENT_TYPE_OPTIONS, "nosniff".into(), &mut hm);
    pasang(
        axum::http::HeaderName::from_static("content-security-policy"),
        "default-src 'none'; img-src 'self' data:; sandbox".into(),
        &mut hm,
    );
    pasang(
        header::CONTENT_DISPOSITION,
        format!("inline; filename=\"qris-{id}.{akhiran}\""),
        &mut hm,
    );

    Ok((StatusCode::OK, hm, isi))
}

#[cfg(test)]
mod tes {
    use super::*;

    #[test]
    fn angka_ribuan_gaya_indonesia() {
        assert_eq!(angka_id(0), "0");
        assert_eq!(angka_id(999), "999");
        assert_eq!(angka_id(1_000), "1.000");
        assert_eq!(angka_id(2_952), "2.952");
        assert_eq!(angka_id(1_234_567), "1.234.567");
    }

    #[test]
    fn pesan_terlalu_besar_menyebut_kb_dan_batas_mb() {
        let pesan = terlalu_besar(3_000_000);
        assert!(pesan.starts_with("Gambar terlalu besar (2.930 kB). Maksimal 2 MB"));
    }
}
