//! Fasilitas endpoints — FasilitasController parity (T18, REV-DAT-05).
//!
//! Fasilitas menjawab "kamar ini PUNYA apa" — tidak menyentuh tagihan
//! (yang menagih adalah komponen_biaya, dikelola di tempatnya sendiri).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::AppState;
use crate::pengguna::{Pengguna, peran, wewenang};

const BATAS_NAMA: usize = 60;
const BATAS_IKON: usize = 40;

/// GET /api/fasilitas — peran pemilik|pengelola; urutan urutan,nama.
pub async fn index(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let rows: Vec<(i64, String, Option<String>, i16, i64)> = sqlx::query_as(
        "SELECT f.id, f.nama, f.ikon, f.urutan, count(kf.kamar_id) \
         FROM fasilitas f LEFT JOIN kamar_fasilitas kf ON kf.fasilitas_id = f.id \
         GROUP BY f.id ORDER BY f.urutan, f.nama",
    )
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(|(id, nama, ikon, urutan, dipakai)| {
            json!({ "id": id, "nama": nama, "ikon": ikon, "urutan": urutan, "dipakai_kamar": dipakai })
        })
        .collect();
    Ok((StatusCode::OK, Json(json!({ "data": data }))))
}

/// POST /api/fasilitas — wewenang kelola_kamar; audit fasilitas.tambah.
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let nama = bodi["nama"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if nama.is_empty() {
        return Err(galat_bidang("Nama fasilitas wajib diisi.", "nama"));
    }
    if nama.len() > BATAS_NAMA {
        return Err(galat_bidang("Nama fasilitas maksimal 60 karakter.", "nama"));
    }
    let ikon = bodi["ikon"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if ikon.as_deref().is_some_and(|i| i.len() > BATAS_IKON) {
        return Err(galat_bidang("Ikon maksimal 40 karakter.", "ikon"));
    }
    let urutan = bodi.get("urutan").and_then(|v| {
        v.as_i64().or(if v.is_null() {
            None
        } else {
            Some(v.as_i64().unwrap_or(-1))
        })
    });
    if let Some(u) = urutan
        && !(0..=65535).contains(&u)
    {
        return Err(galat_bidang("Urutan harus antara 0 dan 65535.", "urutan"));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let ada: Option<i64> = sqlx::query_scalar("SELECT id FROM fasilitas WHERE nama = $1")
        .bind(&nama)
        .fetch_optional(&mut *tx)
        .await
        .map_err(galat_server)?;
    if ada.is_some() {
        return Err(galat_bidang("Fasilitas dengan nama ini sudah ada.", "nama"));
    }
    let urutan = urutan.unwrap_or(0);
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO fasilitas (nama, ikon, urutan, created_at, updated_at) \
         VALUES ($1, $2, $3, now(), now()) RETURNING id",
    )
    .bind(&nama)
    .bind(&ikon)
    .bind(urutan as i16)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| galat_unik(e, "nama"))?;
    catat(
        &mut tx,
        &pengguna,
        "fasilitas.tambah",
        id,
        None,
        &json!({ "nama": nama, "ikon": ikon, "urutan": urutan }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": { "id": id, "nama": nama, "ikon": ikon, "urutan": urutan } })),
    ))
}

/// PUT /api/fasilitas/{fasilitas} — wewenang kelola_kamar; diff-only audit.
pub async fn ubah(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let (nama_lama, ikon_lama, urutan_lama): (String, Option<String>, i16) =
        sqlx::query_as("SELECT nama, ikon, urutan FROM fasilitas WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?
            .ok_or(tidak_ditemukan())?;

    let nama = bodi["nama"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if nama.is_empty() {
        return Err(galat_bidang("Nama fasilitas wajib diisi.", "nama"));
    }
    if nama.len() > BATAS_NAMA {
        return Err(galat_bidang("Nama fasilitas maksimal 60 karakter.", "nama"));
    }
    let ikon = bodi["ikon"]
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let urutan = bodi.get("urutan").and_then(|v| {
        v.as_i64().or(if v.is_null() {
            None
        } else {
            Some(v.as_i64().unwrap_or(-1))
        })
    });
    if let Some(u) = urutan
        && !(0..=65535).contains(&u)
    {
        return Err(galat_bidang("Urutan harus antara 0 dan 65535.", "urutan"));
    }
    let urutan_baru = urutan.unwrap_or(urutan_lama as i64);

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    if nama != nama_lama {
        let ada: Option<i64> =
            sqlx::query_scalar("SELECT id FROM fasilitas WHERE nama = $1 AND id <> $2")
                .bind(&nama)
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(galat_server)?;
        if ada.is_some() {
            return Err(galat_bidang("Fasilitas dengan nama ini sudah ada.", "nama"));
        }
    }
    sqlx::query(
        "UPDATE fasilitas SET nama = $1, ikon = $2, urutan = $3, updated_at = now() WHERE id = $4",
    )
    .bind(&nama)
    .bind(&ikon)
    .bind(urutan_baru as i16)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| galat_unik(e, "nama"))?;

    // Diff-only audit (array_diff_assoc Laravel).
    let mut lama = serde_json::Map::new();
    let mut baru = serde_json::Map::new();
    if nama != nama_lama {
        lama.insert("nama".into(), json!(nama_lama));
        baru.insert("nama".into(), json!(nama));
    }
    if ikon != ikon_lama {
        lama.insert("ikon".into(), json!(ikon_lama));
        baru.insert("ikon".into(), json!(ikon));
    }
    if urutan_baru != urutan_lama as i64 {
        lama.insert("urutan".into(), json!(urutan_lama));
        baru.insert("urutan".into(), json!(urutan_baru));
    }
    if !lama.is_empty() {
        catat(
            &mut tx,
            &pengguna,
            "fasilitas.ubah",
            id,
            Some(Value::Object(lama)),
            &Value::Object(baru),
        )
        .await?;
    }
    tx.commit().await.map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "id": id, "nama": nama, "ikon": ikon, "urutan": urutan_baru } })),
    ))
}

/// DELETE /api/fasilitas/{fasilitas} — wewenang kelola_kamar; nilai_lama nama.
pub async fn hapus(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let (nama, ikon, urutan): (String, Option<String>, i16) =
        sqlx::query_as("SELECT nama, ikon, urutan FROM fasilitas WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?
            .ok_or(tidak_ditemukan())?;

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    sqlx::query("DELETE FROM fasilitas WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;
    catat(
        &mut tx,
        &pengguna,
        "fasilitas.hapus",
        id,
        Some(json!({ "nama": nama, "ikon": ikon, "urutan": urutan })),
        &Value::Null,
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;
    Ok((StatusCode::OK, Json(json!({ "data": { "id": id } }))))
}

/// PUT /api/kamar/{kamar}/fasilitas — sync seluruh daftar; audit nama.
pub async fn pasang_untuk_kamar(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(kamar_id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_kamar").await?;
    let kamar_ada: Option<i64> = sqlx::query_scalar("SELECT id FROM kamar WHERE id = $1")
        .bind(kamar_id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    if kamar_ada.is_none() {
        return Err(tidak_ditemukan());
    }
    let daftar = bodi.get("fasilitas").cloned().unwrap_or(Value::Null);
    let ids: Vec<i64> = match &daftar {
        Value::Array(a) => {
            let ids: Vec<i64> = a.iter().filter_map(Value::as_i64).collect();
            // Id non-numerik yang diam-diam dibuang akan menghapus semua
            // fasilitas kamar; tolak seperti id tak dikenal.
            if ids.len() != a.len() {
                return Err(galat_bidang(
                    "Ada fasilitas yang tidak dikenal.",
                    "fasilitas",
                ));
            }
            ids
        }
        _ => {
            return Err(galat_bidang(
                "Daftar fasilitas wajib dikirim (boleh kosong).",
                "fasilitas",
            ));
        }
    };
    if ids.len() > ids.iter().filter(|v| *v > &0).count() {
        // distinct check: same id twice
    }
    if ids.iter().any(|v| *v <= 0) {
        return Err(galat_bidang(
            "Ada fasilitas yang tidak dikenal.",
            "fasilitas",
        ));
    }
    if ids.len() != ids.iter().collect::<std::collections::HashSet<_>>().len() {
        return Err(galat_bidang(
            "Ada fasilitas yang dikirim dua kali.",
            "fasilitas",
        ));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    // Validasi semua id dikenal — sync() Laravel menolak id tak ada.
    let dikenal: i64 = sqlx::query_scalar("SELECT count(*) FROM fasilitas WHERE id = ANY($1)")
        .bind(&ids)
        .fetch_one(&mut *tx)
        .await
        .map_err(galat_server)?;
    if dikenal != ids.len() as i64 {
        return Err(galat_bidang(
            "Ada fasilitas yang tidak dikenal.",
            "fasilitas",
        ));
    }

    // sync(): hitung selisih, jangan delete-then-insert (created_at pivot berubah).
    let lama: Vec<i64> =
        sqlx::query_scalar("SELECT fasilitas_id FROM kamar_fasilitas WHERE kamar_id = $1")
            .bind(kamar_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(galat_server)?;
    let baru_set: std::collections::HashSet<i64> = ids.iter().copied().collect();
    let lama_set: std::collections::HashSet<i64> = lama.iter().copied().collect();
    let dipasang: Vec<i64> = baru_set.difference(&lama_set).copied().collect();
    let dilepas: Vec<i64> = lama_set.difference(&baru_set).copied().collect();

    if !dipasang.is_empty() {
        for f in &dipasang {
            sqlx::query("INSERT INTO kamar_fasilitas (kamar_id, fasilitas_id, created_at, updated_at) VALUES ($1, $2, now(), now())")
                .bind(kamar_id)
                .bind(f)
                .execute(&mut *tx)
                .await
                .map_err(galat_server)?;
        }
    }
    if !dilepas.is_empty() {
        sqlx::query("DELETE FROM kamar_fasilitas WHERE kamar_id = $1 AND fasilitas_id = ANY($2)")
            .bind(kamar_id)
            .bind(&dilepas)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
    }

    if !dipasang.is_empty() || !dilepas.is_empty() {
        let nama_dipasang = nama_fasilitas(&mut tx, &dipasang).await?;
        let nama_dilepas = nama_fasilitas(&mut tx, &dilepas).await?;
        catat(
            &mut tx,
            &pengguna,
            "fasilitas.ubah",
            kamar_id,
            Some(json!({ "fasilitas_dilepas": nama_dilepas })),
            &json!({ "fasilitas_dipasang": nama_dipasang }),
        )
        .await?;
    }
    tx.commit().await.map_err(galat_server)?;

    let fasilitas: Vec<Value> = sqlx::query_as::<_, (i64, String, Option<String>, i16)>(
        "SELECT f.id, f.nama, f.ikon, f.urutan FROM kamar_fasilitas kf JOIN fasilitas f ON f.id = kf.fasilitas_id \
         WHERE kf.kamar_id = $1 ORDER BY f.urutan, f.nama",
    )
    .bind(kamar_id)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?
    .into_iter()
    .map(|(id, nama, ikon, urutan)| json!({ "id": id, "nama": nama, "ikon": ikon, "urutan": urutan }))
    .collect();

    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "kamar_id": kamar_id, "fasilitas": fasilitas } })),
    ))
}

// --- shared helpers (also used by kerusakan.rs) --------------------------

pub(crate) async fn catat(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    aktor: &Pengguna,
    aksi: &str,
    entitas_id: i64,
    nilai_lama: Option<Value>,
    nilai_baru: &Value,
) -> Result<(), (StatusCode, Json<Value>)> {
    catat_entitas(
        tx,
        aktor,
        aksi,
        "fasilitas",
        entitas_id,
        nilai_lama,
        nilai_baru,
    )
    .await
}

pub(crate) async fn catat_entitas(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    aktor: &Pengguna,
    aksi: &str,
    entitas: &str,
    entitas_id: i64,
    nilai_lama: Option<Value>,
    nilai_baru: &Value,
) -> Result<(), (StatusCode, Json<Value>)> {
    catat_entitas_aktor(
        tx,
        Some((aktor.user.id, &aktor.user.name)),
        aksi,
        entitas,
        entitas_id,
        nilai_lama,
        nilai_baru,
    )
    .await
}

/// Sama seperti `catat_entitas`, tetapi aktornya boleh `None` (cron/webhook:
/// tidak ada sesi, dan Laravel menulis `auth()->id()` yang juga null).
pub(crate) async fn catat_entitas_aktor(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    aktor: Option<(i64, &str)>,
    aksi: &str,
    entitas: &str,
    entitas_id: i64,
    nilai_lama: Option<Value>,
    nilai_baru: &Value,
) -> Result<(), (StatusCode, Json<Value>)> {
    sqlx::query(
        "INSERT INTO log_audit (aktor_id, aktor_nama, aksi, entitas, entitas_id, nilai_lama, nilai_baru, dibuat_pada) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, now())",
    )
    .bind(aktor.map(|a| a.0))
    .bind(aktor.map(|a| a.1))
    .bind(aksi)
    .bind(entitas)
    .bind(entitas_id)
    .bind(nilai_lama)
    // PHP null = SQL NULL. Value::Null dipakai pemanggil untuk "tidak ada
    // nilai baru" (hapus), dan jsonb 'null' akan tampil beda dari SQL NULL.
    .bind((!nilai_baru.is_null()).then_some(nilai_baru))
    .execute(&mut **tx)
    .await
    .map_err(galat_server)?;
    Ok(())
}

async fn nama_fasilitas(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ids: &[i64],
) -> Result<Vec<String>, (StatusCode, Json<Value>)> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<(String,)> =
        sqlx::query_as("SELECT nama FROM fasilitas WHERE id = ANY($1) ORDER BY nama")
            .bind(ids)
            .fetch_all(&mut **tx)
            .await
            .map_err(galat_server)?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

fn tidak_ditemukan() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Fasilitas tidak ditemukan." })),
    )
}

pub(crate) fn galat_bidang(pesan: &str, bidang: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({ "message": pesan, "errors": { bidang: [pesan] } })),
    )
}

pub(crate) fn galat_unik(e: sqlx::Error, bidang: &str) -> (StatusCode, Json<Value>) {
    let pesan = if bidang == "nama" {
        "Fasilitas dengan nama ini sudah ada."
    } else {
        "Data sudah dipakai."
    };
    if e.to_string().contains("23505") {
        galat_bidang(pesan, bidang)
    } else {
        galat_server(e)
    }
}

pub(crate) fn galat_server(e: sqlx::Error) -> (StatusCode, Json<Value>) {
    tracing::error!("fasilitas sql: {e}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "message": "Kesalahan server." })),
    )
}
