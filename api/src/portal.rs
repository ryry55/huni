//! Portal penghuni (T9, O-1, REV-UI-05): tagihan, aturan, rekening, kontrak.
//!
//! Endpoint terpisah dari versi pengurus bukan karena teknis, tetapi karena
//! bentuknya memang berbeda: portal hanya memuat baris aktif, tanpa meta
//! pengelolaan, dan relasi yang tidak dimuat dikirim `null` (bukan false).

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::AppState;
use crate::aturan::{BarisAturan, resource as aturan_json};
use crate::fasilitas::galat_server;
use crate::pengguna::{Pengguna, peran};
use crate::rekening::{BarisRekening, resource as rekening_json};
use crate::tagihan::{
    BarisTagihan, SQL_TAGIHAN, demo_mode, muat_pembayaran, muat_rincian, tagihan_json,
};

fn hari_ini_wib() -> chrono::NaiveDate {
    chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(7 * 3600).expect("offset WIB tetap"))
        .date_naive()
}

/// GET /api/penghuni/tagihan — semua tagihan milik sendiri, termasuk batal.
pub async fn tagihan(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["penghuni"])?;

    let sql = format!("{SQL_TAGIHAN} WHERE ko.penghuni_id = $1 ORDER BY t.periode DESC, t.id DESC");
    let rows: Vec<BarisTagihan> = sqlx::query_as(crate::sql_aman(sql))
        .bind(pengguna.user.penghuni_id.unwrap_or(0))
        .fetch_all(&state.db)
        .await
        .map_err(galat_server)?;

    let rincian = muat_rincian(&state.db, &rows).await?;
    // Relasi pembalik/penerima/verifikasi tidak dimuat di portal -> null.
    let pembayaran = muat_pembayaran(&state.db, &rows, false).await?;
    let hari = hari_ini_wib();
    let mut data = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        data.push(
            tagihan_json(
                &state.db,
                r,
                hari,
                &rincian[i],
                Some(&pembayaran[i]),
                false,
                false,
            )
            .await,
        );
    }

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": data,
            "meta": {
                "tanggal_acuan": hari.to_string(),
                "simulasi": false,
                "demo_mode": demo_mode(),
            }
        })),
    ))
}

/// GET /api/penghuni/aturan — hanya aturan aktif, tanpa meta kategori.
pub async fn aturan(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["penghuni"])?;
    let rows: Vec<BarisAturan> = sqlx::query_as(
        "SELECT id, judul, isi, kategori, sanksi, aktif, urutan::bigint AS urutan \
         FROM aturan_kos WHERE aktif ORDER BY urutan, id",
    )
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": rows.iter().map(aturan_json).collect::<Vec<_>>() })),
    ))
}

/// GET /api/penghuni/rekening — hanya rekening aktif, tanpa bytes gambar.
pub async fn rekening(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["penghuni"])?;
    let rows: Vec<BarisRekening> = sqlx::query_as(
        "SELECT id, jenis, nama, nomor, atas_nama, catatan, gambar_mime, \
                gambar_ukuran, aktif, urutan FROM rekening \
         WHERE aktif ORDER BY urutan, id",
    )
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": rows.iter().map(rekening_json).collect::<Vec<_>>() })),
    ))
}

#[derive(sqlx::FromRow)]
struct BarisKontrak {
    id: i64,
    kamar_id: i64,
    penghuni_id: i64,
    tgl_masuk: String,
    tgl_keluar: Option<String>,
    tarif_awal: i64,
    status: String,
    kamar_nomor: Option<String>,
}

/// GET /api/penghuni/kontrak — kontrak aktif sendiri; tanpa kontrak -> null.
pub async fn kontrak(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["penghuni"])?;
    let row: Option<BarisKontrak> = sqlx::query_as(
        "SELECT k.id, k.kamar_id, k.penghuni_id, k.tgl_masuk::text, k.tgl_keluar::text, \
                k.tarif_awal::bigint AS tarif_awal, k.status, \
                (SELECT nomor FROM kamar WHERE id = k.kamar_id) AS kamar_nomor \
         FROM kontrak k WHERE k.penghuni_id = $1 AND k.status = 'aktif' \
         ORDER BY k.id LIMIT 1",
    )
    .bind(pengguna.user.penghuni_id.unwrap_or(0))
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;

    let data = row.map(|k| {
        json!({
            "id": k.id,
            "kamar_id": k.kamar_id,
            "penghuni_id": k.penghuni_id,
            "tgl_masuk": k.tgl_masuk,
            "tgl_keluar": k.tgl_keluar,
            "tarif_awal": k.tarif_awal,
            "status": k.status,
            "kamar": k.kamar_nomor.map(|nomor| json!({ "id": k.kamar_id, "nomor": nomor })),
            // Hanya `with('kamar')` di controller: data diri sendiri tidak
            // diulang di sini.
            "penghuni": Value::Null,
        })
    });

    Ok((StatusCode::OK, Json(json!({ "data": data }))))
}
