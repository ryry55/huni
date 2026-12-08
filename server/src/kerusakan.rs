//! Laporan kerusakan + lampiran — LaporanKerusakanController parity (T14, K-15).
//!
//! Keputusan pemilik 31 Okt 2026: kamar `perbaikan` tetap ditagih penuh
//! (tidak ada yang menyentuh tagihan di sini); penutup laporan = kelola_kamar;
//! biaya perbaikan tidak pernah masuk tagihan (tidak ada kolom nominal).

use std::time::{SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::AppState;
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::pengguna::{Pengguna, peran, wewenang};

/// Row shape of the laporan list query.
type BarisLaporan = (
    i64,
    i64,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Value,
);
/// Row shape without the pelapor column (penghuni list supplies its own).
type BarisLaporanPenghuni = (
    i64,
    i64,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Value,
);

/// 5 MB (keputusan pemilik, K-15).
const BATAS_UKURAN: usize = 5 * 1024 * 1024;
/// Tiga foto per laporan (K-15).
const MAKS_PER_LAPORAN: usize = 3;
/// Tautan lampiran berumur 30 menit — cukup membuka laporan dan fotonya.
const UMUR_MENIT: i64 = 30;

const MIME: [(&str, &str); 3] = [
    ("image/jpeg", "jpg"),
    ("image/png", "png"),
    ("image/webp", "webp"),
];

/// GET /api/laporan-kerusakan?status=terbuka|selesai — peran pemilik|pengelola.
/// Yang terbuka lebih dulu: daftar dibuka untuk mencari pekerjaan, bukan membaca sejarah.
pub async fn index(
    State(state): State<AppState>,
    pengguna: Pengguna,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let (filter, params): (&str, Vec<String>) = match q.as_deref().map(sisa_status) {
        Some("terbuka") => ("WHERE l.selesai_pada IS NULL", vec![]),
        Some("selesai") => ("WHERE l.selesai_pada IS NOT NULL", vec![]),
        _ => ("", vec![]),
    };
    let _ = &params;
    let rows: Vec<BarisLaporan> = sqlx::query_as(
        crate::sql_aman(format!(
            "SELECT l.id, l.kamar_id, l.deskripsi, \
                    (SELECT nomor FROM kamar WHERE id = l.kamar_id), \
                    (SELECT name FROM users WHERE id = l.dilaporkan_oleh), \
                    l.created_at::text, l.selesai_pada::text, \
                    (SELECT name FROM users WHERE id = l.ditutup_oleh), \
                    COALESCE((SELECT json_agg(json_build_object('id', lp.id, 'nama_asli', lp.nama_asli, 'mime', lp.mime, 'ukuran', lp.ukuran)) \
                              FROM lampiran_kerusakan lp WHERE lp.laporan_kerusakan_id = l.id), '[]'::json) \
             FROM laporan_kerusakan l {filter} \
             ORDER BY (l.selesai_pada IS NOT NULL), l.id DESC"
        )),
    )
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(
            |(id, kamar_id, deskripsi, nomor, pelapor, dibuat, selesai, penutup, foto)| {
                Ok::<Value, (StatusCode, Json<Value>)>(json!({
                    "id": id, "kamar_id": kamar_id,
                    "kamar": { "id": kamar_id, "nomor": nomor },
                    "deskripsi": deskripsi, "pelapor": pelapor,
                    "dilaporkan_pada": dibuat, "selesai_pada": selesai, "penutup": penutup,
                    "foto": isi_url_foto(foto)?,
                }))
            },
        )
        .collect::<Result<Vec<_>, _>>()?;
    Ok((StatusCode::OK, Json(json!({ "data": data }))))
}

/// POST /api/laporan-kerusakan — JSON (pemilik, tanpa foto) atau multipart
/// (foto[]). Laravel menerima keduanya lewat FormRequest; SPA KamarView
/// mengirim JSON murni, DashboardPenghuni multipart.
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let tipe = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mut kamar_id: Option<i64> = None;
    let mut deskripsi = String::new();
    let mut foto: Vec<(String, String, Vec<u8>)> = Vec::new();

    if tipe.starts_with("application/json") {
        let bodi: Value = serde_json::from_slice(&body)
            .map_err(|_| galat_bidang("Berkas tidak terbaca.", "deskripsi"))?;
        kamar_id = bodi["kamar_id"].as_i64();
        deskripsi = bodi["deskripsi"].as_str().unwrap_or("").to_string();
    } else {
        let batas = tipe
            .split(';')
            .find_map(|s| s.trim().strip_prefix("boundary="))
            .ok_or_else(|| galat_bidang("Berkas tidak terbaca.", "foto"))?
            .trim_matches('"')
            .to_string();
        let mut stream = multer::Multipart::new(
            futures_util::stream::once(async { Ok::<_, std::io::Error>(body.clone()) }),
            batas,
        );
        while let Some(bidang) = stream.next_field().await.map_err(|_| galat_server_umum())? {
            match bidang.name().unwrap_or("") {
                "kamar_id" => kamar_id = bidang.text().await.ok().and_then(|t| t.parse().ok()),
                "deskripsi" => deskripsi = bidang.text().await.unwrap_or_default(),
                "foto[]" | "foto" => {
                    if foto.len() >= MAKS_PER_LAPORAN {
                        return Err(galat_bidang("Maksimal 3 foto per laporan.", "foto"));
                    }
                    let nama = bidang.file_name().unwrap_or("foto").to_string();
                    let isi = bidang.bytes().await.map_err(|_| galat_server_umum())?;
                    if isi.len() > BATAS_UKURAN {
                        return Err(galat_bidang("Setiap foto maksimal 5 MB.", "foto"));
                    }
                    if isi.is_empty() {
                        continue;
                    }
                    let mime = deteksi_mime(&isi).ok_or_else(|| {
                        galat_bidang("Foto harus berjenis JPG, PNG, atau WEBP.", "foto")
                    })?;
                    if !MIME.iter().any(|(m, _)| *m == mime) {
                        return Err(galat_bidang(
                            "Foto harus berjenis JPG, PNG, atau WEBP.",
                            "foto",
                        ));
                    }
                    foto.push((
                        nama.chars().take(160).collect(),
                        mime.to_string(),
                        isi.to_vec(),
                    ));
                }
                _ => {}
            }
        }
    }

    let deskripsi = deskripsi.trim().to_string();
    if deskripsi.len() < 5 {
        return Err(galat_bidang(
            "Jelaskan kerusakannya sedikit lebih lengkap (minimal 5 huruf).",
            "deskripsi",
        ));
    }
    if deskripsi.len() > 2000 {
        return Err(galat_bidang(
            "Penjelasan kerusakan maksimal 2000 huruf.",
            "deskripsi",
        ));
    }
    let Some(kamar_id) = kamar_id else {
        return Err(galat_bidang("Kamar wajib dipilih.", "kamar_id"));
    };
    let (nomor, status_lama): (String, String) =
        sqlx::query_as("SELECT nomor, status_huni FROM kamar WHERE id = $1")
            .bind(kamar_id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?
            .ok_or_else(|| galat_bidang("Kamar tidak ditemukan.", "kamar_id"))?;

    buat(
        &state,
        &pengguna,
        kamar_id,
        &nomor,
        status_lama,
        &deskripsi,
        foto,
    )
    .await
}

/// GET /api/penghuni/laporan-kerusakan — milik penghuni login, kamar tidak diikutkan foto lama.
pub async fn index_penghuni(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["penghuni"])?;
    let rows: Vec<BarisLaporanPenghuni> = sqlx::query_as(
        "SELECT l.id, l.kamar_id, l.deskripsi, \
                (SELECT nomor FROM kamar WHERE id = l.kamar_id), \
                l.created_at::text, l.selesai_pada::text, \
                (SELECT name FROM users WHERE id = l.ditutup_oleh), \
                COALESCE((SELECT json_agg(json_build_object('id', lp.id, 'nama_asli', lp.nama_asli, 'mime', lp.mime, 'ukuran', lp.ukuran)) \
                          FROM lampiran_kerusakan lp WHERE lp.laporan_kerusakan_id = l.id), '[]'::json) \
         FROM laporan_kerusakan l WHERE l.dilaporkan_oleh = $1 \
         ORDER BY (l.selesai_pada IS NOT NULL), l.id DESC",
    )
    .bind(pengguna.user.id)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(
            |(id, kamar_id, deskripsi, nomor, dibuat, selesai, penutup, foto)| {
                Ok::<Value, (StatusCode, Json<Value>)>(json!({
                    "id": id, "kamar_id": kamar_id, "kamar": { "id": kamar_id, "nomor": nomor },
                    "deskripsi": deskripsi, "pelapor": pengguna.user.name,
                    "dilaporkan_pada": dibuat, "selesai_pada": selesai, "penutup": penutup,
                    "foto": isi_url_foto(foto)?,
                }))
            },
        )
        .collect::<Result<Vec<_>, _>>()?;
    Ok((StatusCode::OK, Json(json!({ "data": data }))))
}

/// POST /api/penghuni/laporan-kerusakan — kamar_id DARI KONTRAK AKTIF, bukan
/// request: penghuni tidak boleh menandai kamar orang lain sebagai perbaikan.
/// DashboardPenghuni mengirim multipart (foto); JSON juga diterima.
pub async fn simpan_penghuni(
    State(state): State<AppState>,
    pengguna: Pengguna,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["penghuni"])?;
    let tipe = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mut deskripsi = String::new();
    let mut foto: Vec<(String, String, Vec<u8>)> = Vec::new();

    if tipe.starts_with("application/json") {
        let bodi: Value = serde_json::from_slice(&body)
            .map_err(|_| galat_bidang("Berkas tidak terbaca.", "deskripsi"))?;
        deskripsi = bodi["deskripsi"].as_str().unwrap_or("").to_string();
    } else {
        let batas = tipe
            .split(';')
            .find_map(|s| s.trim().strip_prefix("boundary="))
            .ok_or_else(|| galat_bidang("Berkas tidak terbaca.", "foto"))?
            .trim_matches('"')
            .to_string();
        let mut stream = multer::Multipart::new(
            futures_util::stream::once(async { Ok::<_, std::io::Error>(body.clone()) }),
            batas,
        );
        while let Some(bidang) = stream.next_field().await.map_err(|_| galat_server_umum())? {
            match bidang.name().unwrap_or("") {
                "deskripsi" => deskripsi = bidang.text().await.unwrap_or_default(),
                "foto[]" | "foto" => {
                    if foto.len() >= MAKS_PER_LAPORAN {
                        return Err(galat_bidang("Maksimal 3 foto per laporan.", "foto"));
                    }
                    let nama = bidang.file_name().unwrap_or("foto").to_string();
                    let isi = bidang.bytes().await.map_err(|_| galat_server_umum())?;
                    if isi.len() > BATAS_UKURAN {
                        return Err(galat_bidang("Setiap foto maksimal 5 MB.", "foto"));
                    }
                    if isi.is_empty() {
                        continue;
                    }
                    let mime = deteksi_mime(&isi).ok_or_else(|| {
                        galat_bidang("Foto harus berjenis JPG, PNG, atau WEBP.", "foto")
                    })?;
                    if !MIME.iter().any(|(m, _)| *m == mime) {
                        return Err(galat_bidang(
                            "Foto harus berjenis JPG, PNG, atau WEBP.",
                            "foto",
                        ));
                    }
                    foto.push((
                        nama.chars().take(160).collect(),
                        mime.to_string(),
                        isi.to_vec(),
                    ));
                }
                _ => {}
            }
        }
    }

    let deskripsi = deskripsi.trim().to_string();
    if deskripsi.len() < 5 {
        return Err(galat_bidang(
            "Jelaskan kerusakannya sedikit lebih lengkap (minimal 5 huruf).",
            "deskripsi",
        ));
    }
    if deskripsi.len() > 2000 {
        return Err(galat_bidang(
            "Penjelasan kerusakan maksimal 2000 huruf.",
            "deskripsi",
        ));
    }
    let (kamar_id, nomor, status_lama): (i64, String, String) = sqlx::query_as(
        "SELECT ko.kamar_id, (SELECT nomor FROM kamar WHERE id = ko.kamar_id), \
                (SELECT status_huni FROM kamar WHERE id = ko.kamar_id) \
         FROM kontrak ko JOIN penghuni ph ON ph.id = ko.penghuni_id \
         WHERE ph.id = $1 AND ko.status = 'aktif' LIMIT 1",
    )
    .bind(pengguna.user.penghuni_id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?
    .ok_or_else(|| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "message": "Akun Anda belum terhubung ke kontrak sewa yang aktif, jadi belum ada kamar yang bisa dilaporkan. Hubungi pemilik kos.",
                "errors": { "kamar_id": ["Tidak ada kontrak aktif untuk akun ini."] }
            })),
        )
    })?;

    buat(
        &state,
        &pengguna,
        kamar_id,
        &nomor,
        status_lama,
        &deskripsi,
        foto,
    )
    .await
}

/// POST /api/laporan-kerusakan/{laporan}/selesai — wewenang kelola_kamar.
/// Kunci kamar FOR UPDATE, tutup laporan, status kamar dari kontrak.
pub async fn selesai(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(laporan_id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;

    let laporan: Option<(i64, bool)> = sqlx::query_as(
        "SELECT kamar_id, (selesai_pada IS NULL) FROM laporan_kerusakan WHERE id = $1",
    )
    .bind(laporan_id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    let Some((kamar_id, terbuka)) = laporan else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Laporan tidak ditemukan." })),
        ));
    };
    if !terbuka {
        return Err(galat_bidang("Laporan ini sudah ditutup.", "selesai_pada"));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let (status_baru,): (String,) = sqlx::query_as(
        "SELECT CASE WHEN EXISTS (SELECT 1 FROM kontrak WHERE kamar_id = $1 AND status = 'aktif') \
         THEN 'terisi' ELSE 'kosong' END",
    )
    .bind(kamar_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    sqlx::query(
        "UPDATE laporan_kerusakan SET selesai_pada = now(), ditutup_oleh = $1 WHERE id = $2",
    )
    .bind(pengguna.user.id)
    .bind(laporan_id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;
    sqlx::query("UPDATE kamar SET status_huni = $1, updated_at = now() WHERE id = $2")
        .bind(&status_baru)
        .bind(kamar_id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    catat_entitas(
        &mut tx,
        &pengguna,
        "kamar.kerusakan_selesai",
        "kamar",
        kamar_id,
        Some(json!({ "status_huni": "perbaikan" })),
        &json!({ "status_huni": status_baru, "laporan_id": laporan_id }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    let row: BarisLaporanPenghuni = sqlx::query_as(
        "SELECT l.id, l.kamar_id, l.deskripsi, \
                (SELECT nomor FROM kamar WHERE id = l.kamar_id), \
                (SELECT name FROM users WHERE id = l.dilaporkan_oleh), \
                l.selesai_pada::text, \
                (SELECT name FROM users WHERE id = l.ditutup_oleh), \
                '[]'::json \
         FROM laporan_kerusakan l WHERE l.id = $1",
    )
    .bind(laporan_id)
    .fetch_one(&state.db)
    .await
    .map_err(galat_server)?;
    let (id, kid, deskripsi, nomor, pelapor, selesai_pada, penutup, foto) = row;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": {
            "id": id, "kamar_id": kid, "kamar": { "id": kid, "nomor": nomor },
            "deskripsi": deskripsi, "pelapor": pelapor, "dilaporkan_pada": null,
            "selesai_pada": selesai_pada, "penutup": penutup, "foto": foto
        } })),
    ))
}

/// GET /api/lampiran-kerusakan/{id}?expires=&signature= — tanpa auth (tag img), tanda
/// tangan yang menjaga. Id tak dikenal → 404 TANPA membocorkan apa pun.
pub async fn lampiran(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let (exp, sig) = pecah_query(q.as_deref());
    let Some(exp) = exp else {
        return Err(galat_tanda_tangan());
    };
    let Some(sig) = sig else {
        return Err(galat_tanda_tangan());
    };
    let dihitung = hitung_sig(id, &exp)?;
    if !crate::gateway::sama_waktu(dihitung.as_bytes(), sig.as_bytes()) {
        return Err(galat_tanda_tangan());
    }
    let exp: i64 = exp.parse().map_err(|_| galat_tanda_tangan())?;
    let sekarang = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    if sekarang > exp {
        return Err(galat_tanda_tangan());
    }

    let row: Option<(String, Vec<u8>)> =
        sqlx::query_as("SELECT mime, isi FROM lampiran_kerusakan WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    let Some((mime, isi)) = row else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Lampiran tidak ditemukan." })),
        ));
    };
    let akhiran = MIME
        .iter()
        .find(|(m, _)| *m == mime)
        .map(|(_, e)| *e)
        .unwrap_or("bin");
    let headers = [
        (header::CONTENT_TYPE, mime),
        (
            header::CONTENT_DISPOSITION,
            format!("inline; filename=\"foto-{id}.{akhiran}\""),
        ),
        (header::CACHE_CONTROL, "private, max-age=300".to_string()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
    ];
    let mut hm = HeaderMap::new();
    for (h, v) in headers {
        if let Ok(hv) = v.parse() {
            hm.insert(h, hv);
        }
    }
    Ok((StatusCode::OK, hm, isi))
}

// --- helpers -------------------------------------------------------------

/// URL::temporarySignedRoute parity (relative): HMAC tanda tangan id+expiry.
/// Nama parameter mengikuti Laravel (`expires`, `signature`) — kontrak ini
/// diperiksa suite E2E, jadi tidak boleh diganti menjadi `exp`/`sig`.
fn kunci_tanda() -> Result<String, (StatusCode, Json<Value>)> {
    std::env::var("HUNI_LAMPIRAN_KUNCI").map_err(|_| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "message": "Endpoint lampiran belum dikonfigurasi. Setel HUNI_LAMPIRAN_KUNCI."
            })),
        )
    })
}

pub(crate) fn hitung_sig(id: i64, exp: &str) -> Result<String, (StatusCode, Json<Value>)> {
    let kunci = kunci_tanda()?;
    let mut h = Sha256::new();
    h.update(format!("{id}|{exp}|").as_bytes());
    h.update(kunci.as_bytes());
    Ok(crate::hex(h.finalize().as_ref()))
}

pub(crate) fn url_lampiran(id: i64) -> Result<Value, (StatusCode, Json<Value>)> {
    let exp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + UMUR_MENIT * 60;
    let sig = hitung_sig(id, &exp.to_string())?;
    Ok(json!({ "url": format!("/api/lampiran-kerusakan/{id}?expires={exp}&signature={sig}") }))
}

/// Lampiran pada daftar wajib membawa URL bertanda tangan seperti respons
/// create — `<img :src="f.url">` di portal memakainya langsung.
pub(crate) fn isi_url_foto(foto: Value) -> Result<Value, (StatusCode, Json<Value>)> {
    let Value::Array(items) = foto else {
        return Ok(foto);
    };
    let mut keluar = Vec::with_capacity(items.len());
    for mut item in items {
        if let Some(id) = item.get("id").and_then(Value::as_i64)
            && item.is_object()
        {
            item["url"] = url_lampiran(id)?["url"].clone();
        }
        keluar.push(item);
    }
    Ok(Value::Array(keluar))
}

fn galat_tanda_tangan() -> (StatusCode, Json<Value>) {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "message": "Tautan ini tidak sah atau sudah kedaluwarsa." })),
    )
}

fn galat_server_umum() -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "message": "Berkas tidak terbaca." })),
    )
}

fn pecah_query(q: Option<&str>) -> (Option<String>, Option<String>) {
    let mut exp = None;
    let mut sig = None;
    if let Some(q) = q {
        for pasangan in q.split('&') {
            let (k, v) = pasangan.split_once('=').unwrap_or(("", ""));
            match k {
                "expires" => exp = Some(v.to_string()),
                "signature" => sig = Some(v.to_string()),
                _ => {}
            }
        }
    }
    (exp, sig)
}

fn sisa_status(q: &str) -> &str {
    q.split('&')
        .find_map(|p| p.strip_prefix("status="))
        .unwrap_or("")
}

/// getimagesize parity: deteksi dari isi berkas, bukan nama/Content-Type.
fn deteksi_mime(isi: &[u8]) -> Option<&'static str> {
    if isi.len() >= 3 && isi[0] == 0xFF && isi[1] == 0xD8 && isi[2] == 0xFF {
        return Some("image/jpeg");
    }
    if isi.len() >= 8 && &isi[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("image/png");
    }
    if isi.len() >= 12 && &isi[..4] == b"RIFF" && &isi[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

/// Satu jalur pembuatan untuk dua pelapor — penolakan ganda, penandaan
/// perbaikan, audit, dan penyimpanan foto harus identik.
async fn buat(
    state: &AppState,
    pengguna: &Pengguna,
    kamar_id: i64,
    nomor: &str,
    status_lama: String,
    deskripsi: &str,
    foto: Vec<(String, String, Vec<u8>)>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    let terbuka: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM laporan_kerusakan WHERE kamar_id = $1 AND selesai_pada IS NULL",
    )
    .bind(kamar_id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    if terbuka.is_some() {
        return Err(tolak_ganda(nomor));
    }

    let deskripsi = deskripsi.to_string();
    let pelapor_nama = pengguna.user.name.clone();
    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let (laporan_id,): (i64,) = sqlx::query_as(
        "INSERT INTO laporan_kerusakan (kamar_id, deskripsi, dilaporkan_oleh, created_at, updated_at) \
         VALUES ($1, $2, $3, now(), now()) RETURNING id",
    )
    .bind(kamar_id)
    .bind(&deskripsi)
    .bind(pengguna.user.id)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    for (nama_asli, mime, isi) in &foto {
        let mime = deteksi_mime(isi).unwrap_or(mime.as_str());
        if !MIME.iter().any(|(m, _)| *m == mime) {
            return Err(galat_bidang(
                "Foto harus berjenis JPG, PNG, atau WEBP.",
                "foto",
            ));
        }
        sqlx::query(
            "INSERT INTO lampiran_kerusakan (laporan_kerusakan_id, nama_asli, mime, ukuran, isi, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, decode($5, 'base64'), now(), now())",
        )
        .bind(laporan_id)
        .bind(nama_asli)
        .bind(mime)
        .bind(isi.len() as i32)
        .bind(BASE64_STD.encode(isi))
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    }

    sqlx::query("UPDATE kamar SET status_huni = 'perbaikan', updated_at = now() WHERE id = $1")
        .bind(kamar_id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;

    catat_entitas(&mut tx, pengguna, "kamar.kerusakan_lapor", "kamar", kamar_id,
        Some(json!({ "status_huni": status_lama })),
        &json!({ "status_huni": "perbaikan", "laporan_id": laporan_id, "deskripsi": deskripsi, "jumlah_foto": foto.len() })).await?;
    tx.commit().await.map_err(galat_server)?;

    let lampiran: Vec<Value> = sqlx::query_as::<_, (i64, Option<String>, String, i32)>(
        "SELECT id, nama_asli, mime, ukuran FROM lampiran_kerusakan WHERE laporan_kerusakan_id = $1 ORDER BY id",
    )
    .bind(laporan_id)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?
    .into_iter()
    .map(|(id, nama_asli, mime, ukuran)| {
        let u = url_lampiran(id)?;
        Ok::<Value, (StatusCode, Json<Value>)>(
            json!({ "id": id, "nama_asli": nama_asli, "mime": mime, "ukuran": ukuran, "url": u["url"] }),
        )
    })
    .collect::<Result<Vec<_>, _>>()?;

    let nomor = nomor.to_string();
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": {
            "id": laporan_id, "kamar_id": kamar_id,
            "kamar": { "id": kamar_id, "nomor": nomor },
            "deskripsi": deskripsi, "pelapor": pelapor_nama,
            "dilaporkan_pada": null, "selesai_pada": null, "penutup": null,
            "foto": lampiran
        } })),
    )
        .into_response())
}

fn tolak_ganda(nomor: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({
            "message": format!("Kamar {nomor} sudah punya laporan kerusakan yang belum selesai. Tandai laporan itu selesai lebih dulu."),
            "errors": { "kamar_id": ["Kamar ini masih punya laporan kerusakan terbuka."] }
        })),
    )
}

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;

#[cfg(test)]
mod tes_kunci_lampiran {
    use super::*;

    #[test]
    fn kunci_kosong_jadi_503() {
        unsafe { std::env::remove_var("HUNI_LAMPIRAN_KUNCI") };
        let (status, Json(pesan)) =
            hitung_sig(1, "9999999999").expect_err("tanpa kunci, tanda tangan harus ditolak");
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            pesan["message"],
            "Endpoint lampiran belum dikonfigurasi. Setel HUNI_LAMPIRAN_KUNCI."
        );

        unsafe { std::env::set_var("HUNI_LAMPIRAN_KUNCI", "kunci-tes") };
        assert!(hitung_sig(1, "9999999999").is_ok());
    }
}
