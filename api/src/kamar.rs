//! Kamar endpoints â€” KamarController + KamarResource parity (T2, REV-DAT-05).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::AppState;
use crate::pengguna::{Pengguna, peran, wewenang};

/// Row shape of SQL_DAFTAR â€” named so the query_as bound is readable.
type BarisKamar = (
    i64,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<Value>,
    Option<Value>,
);

/// KamarResource::toArray â€” every `whenLoaded` key is always present: the SPA
/// reads `k.laporan_terbuka` and `k.tarif_terakhir.nilai` directly, and a
/// missing key breaks the screen silently where a null does not.
/// One query per handler: the whole list joins kontrak, penghuni, tarif
/// terakhir, fasilitas pivot, and open damage reports in one pass.
const SQL_DAFTAR: &str = "\
SELECT k.id, k.nomor, k.tipe, k.status_huni, k.catatan, \
       ph.id AS penghuni_id, ph.nama AS penghuni_nama, \
       ts.nilai::text AS tarif_nilai, ts.berlaku_dari::text AS tarif_berlaku, \
       (SELECT json_agg(json_build_object('id', f.id, 'nama', f.nama, 'ikon', f.ikon) ORDER BY f.urutan) \
          FROM kamar_fasilitas kf JOIN fasilitas f ON f.id = kf.fasilitas_id WHERE kf.kamar_id = k.id) AS fasilitas, \
       (SELECT json_build_object('id', lk.id, 'deskripsi', lk.deskripsi, 'dilaporkan_pada', lk.created_at, \
                                 'pelapor', u2.name, 'foto', \
                                 COALESCE((SELECT json_agg(json_build_object('id', lp.id, 'nama_asli', lp.nama_asli, 'mime', lp.mime, 'ukuran', lp.ukuran)) \
                                           FROM lampiran_kerusakan lp WHERE lp.laporan_kerusakan_id = lk.id), '[]'::json)) \
          FROM laporan_kerusakan lk LEFT JOIN users u2 ON u2.id = lk.dilaporkan_oleh \
         WHERE lk.kamar_id = k.id AND lk.selesai_pada IS NULL \
         ORDER BY lk.id DESC LIMIT 1) AS laporan_terbuka \
FROM kamar k \
LEFT JOIN kontrak ko ON ko.kamar_id = k.id AND ko.status = 'aktif' \
LEFT JOIN penghuni ph ON ph.id = ko.penghuni_id \
LEFT JOIN LATERAL (SELECT nilai, berlaku_dari FROM tarif_sewa t WHERE t.kamar_id = k.id ORDER BY t.id DESC LIMIT 1) ts ON true \
";

/// GET /api/kamar â€” peran pemilik|pengelola (Laravel `index`).
pub async fn index(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let rows =
        sqlx::query_as::<_, BarisKamar>(crate::sql_aman(format!("{SQL_DAFTAR} ORDER BY k.nomor")))
            .fetch_all(&state.db)
            .await
            .map_err(galat_server)?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(baris_json)
        .collect::<Result<Vec<_>, _>>()?;
    Ok((StatusCode::OK, Json(json!({ "data": data }))))
}

/// GET /api/kamar/{kamar} â€” same shape, one row.
pub async fn tampilkan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let row =
        sqlx::query_as::<_, BarisKamar>(crate::sql_aman(format!("{SQL_DAFTAR} WHERE k.id = $1")))
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    match row {
        Some(r) => Ok((StatusCode::OK, Json(json!({ "data": baris_json(r)? })))),
        None => Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Kamar tidak ditemukan." })),
        )),
    }
}

/// GET /api/kamar/{kamar}/tarif-berlaku?tanggal=YYYY-MM-DD â€” the rate in force
/// on that date (or today).
pub async fn tarif_berlaku(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let ada: Option<i64> = sqlx::query_scalar("SELECT id FROM kamar WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    if ada.is_none() {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Kamar tidak ditemukan." })),
        ));
    }
    let t: Option<(String, String)> = sqlx::query_as(
        "SELECT nilai::text, berlaku_dari::text FROM tarif_sewa \
         WHERE kamar_id = $1 AND berlaku_dari <= CURRENT_DATE \
         ORDER BY berlaku_dari DESC, id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": t.map(|(nilai, dari)| json!({ "nilai": nilai.parse::<i64>().unwrap_or(0), "berlaku_dari": dari }))
                .unwrap_or(Value::Null)
        })),
    ))
}

/// POST /api/kamar â€” wewenang kelola_kamar; 201 + audit row in one tx.
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;

    let nomor = bodi["nomor"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if nomor.is_empty() {
        return Err(galat_bidang("Nomor kamar wajib diisi.", "nomor"));
    }
    if nomor.len() > 20 {
        return Err(galat_bidang("Nomor kamar maksimal 20 karakter.", "nomor"));
    }
    let tipe = bodi["tipe"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(t) = &tipe
        && t.len() > 40
    {
        return Err(galat_bidang("Tipe kamar maksimal 40 karakter.", "tipe"));
    }
    let catatan = bodi["catatan"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(c) = &catatan
        && c.len() > 500
    {
        return Err(galat_bidang("Catatan maksimal 500 karakter.", "catatan"));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;

    let duplikat: Option<i64> = sqlx::query_scalar("SELECT id FROM kamar WHERE nomor = $1")
        .bind(&nomor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(galat_server)?;
    if duplikat.is_some() {
        return Err(galat_bidang("Nomor kamar sudah dipakai.", "nomor"));
    }

    let (id, status_huni): (i64, String) = sqlx::query_as(
        "INSERT INTO kamar (nomor, tipe, status_huni, catatan, created_at, updated_at) \
         VALUES ($1, $2, 'kosong', $3, now(), now()) RETURNING id, status_huni",
    )
    .bind(&nomor)
    .bind(&tipe)
    .bind(&catatan)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| galat_unik(e, "nomor"))?;

    catat(
        &mut tx,
        &pengguna,
        "kamar.tambah",
        id,
        None,
        &nilai_baru(&nomor, &tipe, "kosong", &catatan),
    )
    .await?;

    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": json!({
            "id": id, "nomor": nomor, "tipe": tipe, "status_huni": status_huni,
            "catatan": catatan, "penghuni": Value::Null, "tarif_terakhir": Value::Null,
            "fasilitas": [], "laporan_terbuka": Value::Null
        }) })),
    ))
}

/// PUT /api/kamar/{kamar} â€” wewenang kelola_kamar; diff-only audit (Laravel).
pub async fn ubah(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;

    let (nomor_lama, tipe_lama, status_lama, catatan_lama): (
        String,
        Option<String>,
        String,
        Option<String>,
    ) = sqlx::query_as("SELECT nomor, tipe, status_huni, catatan FROM kamar WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?
        .ok_or((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Kamar tidak ditemukan." })),
        ))?;

    let nomor = bodi["nomor"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if nomor.is_empty() {
        return Err(galat_bidang("Nomor kamar wajib diisi.", "nomor"));
    }
    if nomor.len() > 20 {
        return Err(galat_bidang("Nomor kamar maksimal 20 karakter.", "nomor"));
    }
    let tipe = bodi["tipe"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let catatan = bodi["catatan"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    // `sometimes` + in:kosong,terisi â€” `perbaikan` only via laporan-kerusakan.
    let status_huni = bodi["status_huni"].as_str().map(|s| s.to_string());
    if let Some(s) = &status_huni
        && !["kosong", "terisi"].contains(&s.as_str())
    {
        return Err(galat_bidang("Status huni tidak sah.", "status_huni"));
    }
    let status_huni = status_huni.unwrap_or_else(|| status_lama.clone());

    // KamarController: reject status change while an open damage report exists.
    if status_huni != status_lama {
        let terbuka: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM laporan_kerusakan WHERE kamar_id = $1 AND selesai_pada IS NULL LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
        if terbuka.is_some() {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "message": "Kamar ini sedang diperbaiki. Tandai laporan kerusakannya selesai lebih dulu di layar Kamar.",
                    "errors": { "status_huni": ["Kamar sedang diperbaiki."] }
                })),
            ));
        }
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    if nomor != nomor_lama {
        let duplikat: Option<i64> =
            sqlx::query_scalar("SELECT id FROM kamar WHERE nomor = $1 AND id <> $2")
                .bind(&nomor)
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(galat_server)?;
        if duplikat.is_some() {
            return Err(galat_bidang("Nomor kamar sudah dipakai.", "nomor"));
        }
    }

    sqlx::query("UPDATE kamar SET nomor = $1, tipe = $2, status_huni = $3, catatan = $4, updated_at = now() WHERE id = $5")
        .bind(&nomor)
        .bind(&tipe)
        .bind(&status_huni)
        .bind(&catatan)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| galat_unik(e, "nomor"))?;

    // Laravel audits only columns that actually changed (array_diff_assoc).
    let mut lama = serde_json::Map::new();
    let mut baru = serde_json::Map::new();
    if nomor != nomor_lama {
        lama.insert("nomor".into(), json!(nomor_lama));
        baru.insert("nomor".into(), json!(nomor));
    }
    if tipe != tipe_lama {
        lama.insert("tipe".into(), json!(tipe_lama));
        baru.insert("tipe".into(), json!(tipe));
    }
    if status_huni != status_lama {
        lama.insert("status_huni".into(), json!(status_lama));
        baru.insert("status_huni".into(), json!(status_huni));
    }
    if catatan != catatan_lama {
        lama.insert("catatan".into(), json!(catatan_lama));
        baru.insert("catatan".into(), json!(catatan));
    }

    if !lama.is_empty() {
        catat(
            &mut tx,
            &pengguna,
            "kamar.ubah",
            id,
            Some(Value::Object(lama)),
            &Value::Object(baru),
        )
        .await?;
    }
    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({ "data": json!({
        "id": id, "nomor": nomor, "tipe": tipe, "status_huni": status_huni, "catatan": catatan
    }) })),
    ))
}

// --- helpers -------------------------------------------------------------

fn baris_json(r: BarisKamar) -> Result<Value, (StatusCode, Json<Value>)> {
    let (
        id,
        nomor,
        tipe,
        status_huni,
        catatan,
        penghuni_id,
        penghuni_nama,
        tarif_nilai,
        tarif_berlaku,
        fasilitas,
        laporan,
    ) = r;
    let laporan = match laporan {
        Some(Value::Object(mut o)) => {
            if let Some(foto) = o.remove("foto") {
                o.insert("foto".to_string(), crate::kerusakan::isi_url_foto(foto)?);
            }
            Some(Value::Object(o))
        }
        lain => lain,
    };
    Ok(json!({
        "id": id, "nomor": nomor, "tipe": tipe, "status_huni": status_huni, "catatan": catatan,
        "penghuni": penghuni_id.map(|i| json!({ "id": i, "nama": penghuni_nama })),
        "tarif_terakhir": tarif_nilai.zip(tarif_berlaku).map(|(n, d)| json!({
            "nilai": n.parse::<i64>().unwrap_or(0), "berlaku_dari": d
        })),
        "fasilitas": fasilitas.unwrap_or_else(|| json!([])),
        "laporan_terbuka": laporan,
    }))
}

/// `nilai_baru` carries all stored columns, not just what the client sent.
fn nilai_baru(
    nomor: &str,
    tipe: &Option<String>,
    status_huni: &str,
    catatan: &Option<String>,
) -> Value {
    json!({ "nomor": nomor, "tipe": tipe, "status_huni": status_huni, "catatan": catatan })
}

/// PencatatAudit parity: same transaction as the change it records, aktor
/// frozen from the session.
async fn catat(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    aktor: &Pengguna,
    aksi: &str,
    entitas_id: i64,
    nilai_lama: Option<Value>,
    nilai_baru: &Value,
) -> Result<(), (StatusCode, Json<Value>)> {
    sqlx::query(
        "INSERT INTO log_audit (aktor_id, aktor_nama, aksi, entitas, entitas_id, nilai_lama, nilai_baru, dibuat_pada) \
         VALUES ($1, $2, $3, 'kamar', $4, $5, $6, now())",
    )
    .bind(aktor.user.id)
    .bind(&aktor.user.name)
    .bind(aksi)
    .bind(entitas_id)
    .bind(nilai_lama)
    .bind(nilai_baru)
    .execute(&mut **tx)
    .await
    .map_err(galat_server)?;
    Ok(())
}

fn galat_bidang(pesan: &str, bidang: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({ "message": pesan, "errors": { bidang: [pesan] } })),
    )
}

fn galat_unik(e: sqlx::Error, bidang: &str) -> (StatusCode, Json<Value>) {
    let pesan = "Nomor kamar sudah dipakai.";
    if e.to_string().contains("23505") {
        galat_bidang(pesan, bidang)
    } else {
        galat_server(e)
    }
}

fn galat_server(e: sqlx::Error) -> (StatusCode, Json<Value>) {
    tracing::error!("kamar sql: {e}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "message": "Kesalahan server." })),
    )
}
