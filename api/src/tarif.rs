//! Tarif sewa + komponen biaya + kebijakan â€” dual-path 201/202 parity (T26).
//!
//! Pemilik menetapkan (201, baris ditulis); pengelola mengusulkan (202, baris
//! usulan; tarif BELUM berubah). Keduanya sengaja di endpoint yang sama:
//! niatnya satu, dan dua endpoint berarti dua jalan ke angka uang â€” satu
//! pasti lupa diperiksa.
//!
//! Append-only: tidak ada PUT/PATCH/DELETE. Mengubah = menambah baris baru;
//! trigger basis data menolak perubahan langsung (R-06).

use axum::Json;
use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::AppState;
use crate::billing::{DendaTerpilih, hitung_denda_menurut, plafon_denda_menurut};
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::kebijakan as pilihan;
use crate::pengguna::{Pengguna, peran, wewenang};
use crate::usulan;

/// Row shape of the kebijakan query.
type BarisKebijakan = (
    i64,
    Option<i64>,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<i16>,
    Option<i64>,
    Option<i16>,
    String,
    Option<String>,
    Option<String>,
);

// ============================================================ GET handlers

/// GET /api/tarif?kamar_id= â€” riwayat per kamar, terbaru dulu.
pub async fn tarif_index(
    State(state): State<AppState>,
    pengguna: Pengguna,
    RawQuery(q): RawQuery,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let kamar_id = q.as_deref().and_then(sisa_i64("kamar_id"));
    let (sql, bind): (String, Option<i64>) = match kamar_id {
        Some(k) => ("WHERE t.kamar_id = $1".into(), Some(k)),
        None => (String::new(), None),
    };
    let rows: Vec<(i64, i64, String, String, String)> = sqlx::query_as(crate::sql_aman(format!(
        "SELECT t.id, t.kamar_id, t.nilai::text, t.berlaku_dari::text, \
                (SELECT nomor FROM kamar WHERE id = t.kamar_id) \
         FROM tarif_sewa t {sql} ORDER BY t.kamar_id, t.berlaku_dari DESC"
    )))
    .bind(bind)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(|(id, kamar_id, nilai, dari, nomor)| {
            json!({
                "id": id, "kamar_id": kamar_id,
                "kamar": { "id": kamar_id, "nomor": nomor },
                "nilai": nilai.parse::<i64>().unwrap_or(0),
                "berlaku_dari": dari,
            })
        })
        .collect();
    Ok((StatusCode::OK, Json(json!({ "data": data }))).into_response())
}

/// GET /api/komponen-biaya?kamar_id=&berlaku_pada= â€” global atau khusus kamar;
/// `berlaku_pada` memilih komponen yang berlaku pada tanggal itu.
pub async fn komponen_index(
    State(state): State<AppState>,
    pengguna: Pengguna,
    RawQuery(q): RawQuery,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let kamar_id = q.as_deref().and_then(sisa_i64("kamar_id"));
    let berlaku_pada_str = q
        .as_deref()
        .and_then(sisa_str("berlaku_pada"))
        .unwrap_or_default();

    type BarisKomponen = (i64, Option<i64>, String, String, String, Option<String>);
    let rows: Vec<BarisKomponen> = match (kamar_id, berlaku_pada_str.is_empty()) {
        // berlaku_pada: komponen yang benar-benar berlaku (global + khusus
        // kamar itu), bukan seluruh riwayat.
        (k, false) => sqlx::query_as(
            "SELECT DISTINCT ON (kb.nama) kb.id, kb.kamar_id, kb.nama, kb.nilai::text, kb.berlaku_dari::text, \
                    (SELECT nomor FROM kamar WHERE id = kb.kamar_id) \
             FROM komponen_biaya kb \
             WHERE (kb.kamar_id IS NULL OR kb.kamar_id = $1) AND kb.berlaku_dari <= $2::date \
             ORDER BY kb.nama, kb.kamar_id IS NULL ASC, kb.berlaku_dari DESC, kb.id DESC",
        )
        .bind(k)
        .bind(&berlaku_pada_str)
        .fetch_all(&state.db)
        .await
        .map_err(galat_server)?,
        (Some(k), true) => sqlx::query_as(
            "SELECT kb.id, kb.kamar_id, kb.nama, kb.nilai::text, kb.berlaku_dari::text, \
                    (SELECT nomor FROM kamar WHERE id = kb.kamar_id) \
             FROM komponen_biaya kb WHERE kb.kamar_id = $1 \
             ORDER BY kb.nama, kb.berlaku_dari DESC",
        )
        .bind(k)
        .fetch_all(&state.db)
        .await
        .map_err(galat_server)?,
        (None, true) => sqlx::query_as(
            "SELECT kb.id, kb.kamar_id, kb.nama, kb.nilai::text, kb.berlaku_dari::text, \
                    (SELECT nomor FROM kamar WHERE id = kb.kamar_id) \
             FROM komponen_biaya kb WHERE kb.kamar_id IS NULL \
             ORDER BY kb.nama, kb.berlaku_dari DESC",
        )
        .fetch_all(&state.db)
        .await
        .map_err(galat_server)?,
    };
    let data: Vec<Value> = rows
        .into_iter()
        .map(|(id, kamar_id, nama, nilai, dari, nomor)| {
            json!({
                "id": id, "kamar_id": kamar_id,
                "kamar": kamar_id.map(|k| json!({ "id": k, "nomor": nomor })).unwrap_or(Value::Null),
                "nama": nama, "nilai": nilai.parse::<i64>().unwrap_or(0), "berlaku_dari": dari,
            })
        })
        .collect();
    Ok((StatusCode::OK, Json(json!({ "data": data }))).into_response())
}

/// GET /api/kebijakan?berlaku_pada=&kamar_id= â€” riwayat + meta lengkap
/// (berlaku per tipe, kurang, pilihan, kolom, label, tipe global/teks,
/// boleh_menetapkan).
pub async fn kebijakan_index(
    State(state): State<AppState>,
    pengguna: Pengguna,
    RawQuery(q): RawQuery,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let berlaku_pada = q
        .as_deref()
        .and_then(sisa_str("berlaku_pada"))
        .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());
    let kamar_id = q.as_deref().and_then(sisa_i64("kamar_id"));

    // Riwayat: seluruh baris (global, atau global+khusus kamar bila diminta).
    let (syarat, bind): (String, Vec<i64>) = match kamar_id {
        Some(k) => ("(k.kamar_id IS NULL OR k.kamar_id = $1)".into(), vec![k]),
        None => ("k.kamar_id IS NULL".into(), Vec::new()),
    };
    let sql_text = format!(
        "SELECT k.id, k.kamar_id, k.tipe, k.nilai, k.persen::text, k.plafon_persen::text, \
                k.masa_tenggang, k.nominal::bigint, k.tanggal, k.berlaku_dari::text, \
                (SELECT nomor FROM kamar WHERE id = k.kamar_id), k.dibuat_pada::text \
         FROM kebijakan_kos k WHERE {syarat} ORDER BY k.berlaku_dari DESC, k.id DESC"
    );
    let mut sql = sqlx::query_as::<_, BarisKebijakan>(crate::sql_aman(sql_text));
    for b in &bind {
        sql = sql.bind(*b);
    }
    let riwayat = sql.fetch_all(&state.db).await.map_err(galat_server)?;

    let data: Vec<Value> = riwayat.iter().map(kebijakan_json).collect();
    // Berlaku per tipe: baris khusus kamar menang atas global (sama dengan
    // tagihan.rs::kebijakan_berlaku), lalu yang paling baru di antara
    // kelompoknya. Tanpa kamar_id hanya baris global yang berlaku.
    let berlaku_rows: Vec<BarisKebijakan> = sqlx::query_as::<_, BarisKebijakan>(
        "SELECT k.id, k.kamar_id, k.tipe, k.nilai, k.persen::text, k.plafon_persen::text, \
                k.masa_tenggang, k.nominal::bigint, k.tanggal, k.berlaku_dari::text, \
                (SELECT nomor FROM kamar WHERE id = k.kamar_id), k.dibuat_pada::text \
         FROM kebijakan_kos k \
         WHERE k.berlaku_dari <= $1::date AND (k.kamar_id IS NULL OR k.kamar_id = $2) \
         ORDER BY k.tipe, k.kamar_id IS NULL ASC, k.berlaku_dari DESC, k.id DESC",
    )
    .bind(&berlaku_pada)
    .bind(kamar_id)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let mut berlaku = serde_json::Map::new();
    for tipe in pilihan::tipe_tersedia() {
        let pilih = berlaku_rows.iter().find(|r| r.2 == tipe);
        berlaku.insert(
            tipe.into(),
            pilih.map(kebijakan_json).unwrap_or(Value::Null),
        );
    }

    // Gerbang penyiapan (T16) hanya tiga tipe yang menghalangi penerbitan —
    // sama dengan pesan tagihan.rs dan audit penyiapan. `pola_tagihan` dan
    // `tanggal_terbit` punya nilai cadangan (billing.rs), jadi bukan "kurang".
    let kurang: Vec<String> = [
        pilihan::TIPE_SATUAN_SEWA,
        pilihan::TIPE_JATUH_TEMPO,
        pilihan::TIPE_DENDA,
    ]
    .into_iter()
    .filter(|t| berlaku.get(*t).map(Value::is_null).unwrap_or(true))
    .map(str::to_string)
    .collect();

    // Menu/kolom dikirim server â€” layar tidak menyimpan salinan kedua.
    let menu = pilihan::menu();
    let kolom: serde_json::Map<String, Value> = menu
        .as_object()
        .unwrap()
        .iter()
        .map(|(tipe, nilai)| {
            let kolom_tipe: serde_json::Map<String, Value> = nilai
                .as_object()
                .unwrap()
                .keys()
                .map(|kode| (kode.clone(), pilihan::kolom_angka(tipe, kode)))
                .collect();
            (tipe.clone(), Value::Object(kolom_tipe))
        })
        .collect();

    let label_tipe: serde_json::Map<String, Value> = pilihan::tipe_tersedia()
        .into_iter()
        .map(|t| (t.to_string(), json!(pilihan::label_tipe(t))))
        .collect();

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": data,
            "meta": {
                "berlaku_pada": berlaku_pada,
                "kamar_id": kamar_id,
                "berlaku": berlaku,
                "kurang": kurang,
                "lengkap": kurang.is_empty(),
                "tipe": pilihan::tipe_tersedia(),
                "pilihan": menu,
                "kolom": kolom,
                "label_tipe": label_tipe,
                "tipe_global": pilihan::tipe_global(),
                "tipe_teks": pilihan::tipe_teks(),
                "maks_teks": { pilihan::TIPE_NAMA_KOS: pilihan::maks_teks(pilihan::TIPE_NAMA_KOS) },
                "boleh_menetapkan": pengguna.user.peran == "pemilik",
            }
        })),
    )
        .into_response())
}

fn kebijakan_json(r: &BarisKebijakan) -> Value {
    json!({
        "id": r.0, "kamar_id": r.1, "tipe": r.2, "nilai": r.3,
        "persen": r.4, "plafon_persen": r.5, "masa_tenggang": r.6,
        "nominal": r.7, "tanggal": r.8, "berlaku_dari": r.9,
        "kamar": r.1.map(|k| json!({ "id": k, "nomor": r.10 })).unwrap_or(Value::Null),
        "dibuat_pada": r.11,
    })
}

/// GET /api/kebijakan/pratinjau-denda?pokok=&hari_terlambat=&berlaku_pada=
/// Angkanya dari Kalkulator yang sama dengan tagihan â€” salinan JS dilarang:
/// denda punya empat bentuk, half-up, plafon, tenggang; salinan peramban
/// akan beda satu rupiah pada pokok besar.
pub async fn pratinjau_denda(
    State(state): State<AppState>,
    pengguna: Pengguna,
    RawQuery(q): RawQuery,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let pokok = q.as_deref().and_then(sisa_i64("pokok")).unwrap_or(0);
    let hari = q
        .as_deref()
        .and_then(sisa_i64("hari_terlambat"))
        .unwrap_or(0);
    let berlaku_pada = q
        .as_deref()
        .and_then(sisa_str("berlaku_pada"))
        .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());

    type BarisDenda = (String, Option<String>, Option<String>, Option<i16>, i64);
    let baris: Option<BarisDenda> = sqlx::query_as(
        "SELECT nilai, persen::text, plafon_persen::text, masa_tenggang, COALESCE(nominal, 0)::bigint \
         FROM kebijakan_kos WHERE tipe = 'denda' AND berlaku_dari <= $1::date \
         ORDER BY berlaku_dari DESC, id DESC LIMIT 1",
    )
    .bind(&berlaku_pada)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;

    let Some((nilai, persen, plafon, tenggang, nominal)) = baris else {
        return Ok((
            StatusCode::OK,
            Json(
                json!({ "data": null, "meta": { "alasan": "Kebijakan denda belum ditetapkan." } }),
            ),
        )
            .into_response());
    };

    let denda = DendaTerpilih::dari_nilai(
        &nilai,
        persen,
        plafon,
        tenggang.unwrap_or(0) as i64,
        nominal,
    );
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": {
                "denda": hitung_denda_menurut(&denda, pokok, hari),
                // null = bentuk tak berplafon â€” bukan "plafonnya nol".
                "plafon": plafon_denda_menurut(&denda, pokok),
                "hari_denda": crate::billing::hari_denda(hari, tenggang.unwrap_or(0) as i64),
                "bentuk": denda.bentuk(),
                "nilai": nilai,
            }
        })),
    )
        .into_response())
}

// ============================================================ POST handlers

/// POST /api/tarif â€” pemilik 201 (baris + audit tarif.tambah); pengelola 202
/// (usulan + audit tarif.usul). 23505 â†’ 422 pesan Laravel.
pub async fn tarif_simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "ubah_tarif").await?;
    let kamar_id = validasi_tarif(&state, &bodi).await?;

    if pengguna.user.peran != "pemilik" {
        return ajukan_202(
            &state,
            &pengguna,
            "tarif",
            &bodi,
            "Usulan terkirim. Tarif belum berubah sampai pemilik menyetujuinya.",
        )
        .await;
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let hasil = terapkan_tarif(&mut tx, kamar_id, &bodi, &pengguna, "tambah").await?;
    if let Err(resp) = hasil {
        return Ok(resp.into_response());
    }
    tx.commit().await.map_err(galat_server)?;
    let id = kamar_id;
    let nilai = bodi["nilai"].as_i64().unwrap_or(0);
    let dari = bodi["berlaku_dari"].as_str().unwrap_or("").to_string();
    let nomor = nomor_kamar(&state.db, kamar_id).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": { "id": id, "kamar_id": kamar_id, "kamar": { "id": kamar_id, "nomor": nomor },
                       "nilai": nilai, "berlaku_dari": dari },
            "meta": { "diajukan": false }
        })),
    )
        .into_response())
}

/// POST /api/komponen-biaya â€” jalur sama (REV-SEC-07).
pub async fn komponen_simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "ubah_tarif").await?;
    validasi_komponen(&state, &bodi).await?;

    if pengguna.user.peran != "pemilik" {
        return ajukan_202(
            &state,
            &pengguna,
            "komponen",
            &bodi,
            "Usulan terkirim. Komponen biaya belum berubah sampai pemilik menyetujuinya.",
        )
        .await;
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let hasil = terapkan_komponen(&mut tx, &bodi, &pengguna, "tambah").await?;
    if let Err(resp) = hasil {
        return Ok(resp.into_response());
    }
    tx.commit().await.map_err(galat_server)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": { "id": Value::Null, "kamar_id": bodi["kamar_id"], "nama": bodi["nama"],
                       "nilai": bodi["nilai"], "berlaku_dari": bodi["berlaku_dari"] },
            "meta": { "diajukan": false }
        })),
    )
        .into_response())
}

/// POST /api/kebijakan â€” jalur sama, wewenang ubah_kebijakan.
pub async fn kebijakan_simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "ubah_kebijakan").await?;
    validasi_kebijakan(&state, &bodi).await?;

    if pengguna.user.peran != "pemilik" {
        return ajukan_202(
            &state,
            &pengguna,
            "kebijakan",
            &bodi,
            "Usulan terkirim. Kebijakan belum berubah sampai pemilik menyetujuinya.",
        )
        .await;
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let hasil = terapkan_kebijakan(&mut tx, &bodi, &pengguna, "tambah").await?;
    if let Err(resp) = hasil {
        return Ok(resp.into_response());
    }
    tx.commit().await.map_err(galat_server)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": { "id": Value::Null, "tipe": bodi["tipe"], "nilai": bodi["nilai"], "berlaku_dari": bodi["berlaku_dari"] },
            "meta": { "diajukan": false }
        })),
    )
        .into_response())
}

// ============================================================ terapkan (dipakai pemilik + setujui)

/// Jalur penetapan yang sama untuk pemilik langsung dan persetujuan usulan
/// (aksi audit beda: tambah vs setujui â€” kalimat yang dijawab beda).
pub(crate) async fn terapkan_payload(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tipe: &str,
    payload: &Value,
    pengguna: &Pengguna,
    aksi: &str,
) -> Result<Result<(), (StatusCode, Json<Value>)>, (StatusCode, Json<Value>)> {
    match tipe {
        "tarif" => {
            let kamar_id = payload["kamar_id"].as_i64().unwrap_or(0);
            terapkan_tarif(tx, kamar_id, payload, pengguna, aksi).await
        }
        "komponen" => terapkan_komponen(tx, payload, pengguna, aksi).await,
        "kebijakan" => terapkan_kebijakan(tx, payload, pengguna, aksi).await,
        lain => Err(galat_bidang(
            &format!("Tipe usulan \"{lain}\" tidak dikenal."),
            "tipe",
        )),
    }
}

async fn terapkan_tarif(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kamar_id: i64,
    payload: &Value,
    pengguna: &Pengguna,
    aksi: &str,
) -> Result<Result<(), (StatusCode, Json<Value>)>, (StatusCode, Json<Value>)> {
    let duplikat: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM tarif_sewa WHERE kamar_id = $1 AND berlaku_dari = $2::date",
    )
    .bind(kamar_id)
    .bind(payload["berlaku_dari"].as_str().unwrap_or(""))
    .fetch_optional(&mut **tx)
    .await
    .map_err(galat_server)?;
    if duplikat.is_some() {
        return Ok(Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "message": "Kamar ini sudah punya tarif yang berlaku dari tanggal tersebut.",
                "errors": { "berlaku_dari": ["Sudah ada tarif dengan tanggal berlaku ini."] }
            })),
        )));
    }

    let hasil = sqlx::query(
        "INSERT INTO tarif_sewa (kamar_id, nilai, berlaku_dari, created_at, updated_at) \
         VALUES ($1, $2, $3::date, now(), now())",
    )
    .bind(kamar_id)
    .bind(payload["nilai"].as_i64().unwrap_or(0))
    .bind(payload["berlaku_dari"].as_str().unwrap_or(""))
    .execute(&mut **tx)
    .await;
    if let Err(e) = hasil {
        if e.to_string().contains("23505") {
            return Ok(Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "message": "Kamar ini sudah punya tarif yang berlaku dari tanggal tersebut.",
                    "errors": { "berlaku_dari": ["Sudah ada tarif dengan tanggal berlaku ini."] }
                })),
            )));
        }
        return Err(galat_server(e));
    }
    catat_entitas(tx, pengguna, &format!("tarif.{aksi}"), "tarif_sewa", kamar_id, None,
        &json!({ "kamar_id": kamar_id, "nilai": payload["nilai"], "berlaku_dari": payload["berlaku_dari"] })).await?;
    Ok(Ok(()))
}

async fn terapkan_komponen(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    payload: &Value,
    pengguna: &Pengguna,
    aksi: &str,
) -> Result<Result<(), (StatusCode, Json<Value>)>, (StatusCode, Json<Value>)> {
    let duplikat: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM komponen_biaya WHERE nama = $1 AND berlaku_dari = $2::date AND kamar_id IS NOT DISTINCT FROM $3",
    )
    .bind(payload["nama"].as_str().unwrap_or(""))
    .bind(payload["berlaku_dari"].as_str().unwrap_or(""))
    .bind(payload["kamar_id"].as_i64())
    .fetch_optional(&mut **tx)
    .await
    .map_err(galat_server)?;
    if duplikat.is_some() {
        return Ok(Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "message": "Komponen dengan nama dan tanggal berlaku itu sudah ada.",
                "errors": { "berlaku_dari": ["Sudah ada baris dengan tanggal berlaku ini."] }
            })),
        )));
    }

    let hasil = sqlx::query(
        "INSERT INTO komponen_biaya (nama, nilai, berlaku_dari, kamar_id, created_at, updated_at) \
         VALUES ($1, $2, $3::date, $4, now(), now())",
    )
    .bind(payload["nama"].as_str().unwrap_or(""))
    .bind(payload["nilai"].as_i64().unwrap_or(0))
    .bind(payload["berlaku_dari"].as_str().unwrap_or(""))
    .bind(payload["kamar_id"].as_i64())
    .execute(&mut **tx)
    .await;
    if let Err(e) = hasil {
        if e.to_string().contains("23505") {
            return Ok(Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "message": "Komponen dengan nama dan tanggal berlaku itu sudah ada.",
                    "errors": { "berlaku_dari": ["Sudah ada baris dengan tanggal berlaku ini."] }
                })),
            )));
        }
        return Err(galat_server(e));
    }
    catat_entitas(tx, pengguna, &format!("komponen.{aksi}"), "komponen_biaya", 0, None,
        &json!({ "nama": payload["nama"], "nilai": payload["nilai"], "kamar_id": payload["kamar_id"], "berlaku_dari": payload["berlaku_dari"] })).await?;
    Ok(Ok(()))
}

async fn terapkan_kebijakan(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    payload: &Value,
    pengguna: &Pengguna,
    aksi: &str,
) -> Result<Result<(), (StatusCode, Json<Value>)>, (StatusCode, Json<Value>)> {
    let duplikat: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM kebijakan_kos WHERE tipe = $1 AND berlaku_dari = $2::date AND kamar_id IS NOT DISTINCT FROM $3",
    )
    .bind(payload["tipe"].as_str().unwrap_or(""))
    .bind(payload["berlaku_dari"].as_str().unwrap_or(""))
    .bind(payload["kamar_id"].as_i64())
    .fetch_optional(&mut **tx)
    .await
    .map_err(galat_server)?;
    if duplikat.is_some() {
        return Ok(Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "message": "Kebijakan untuk jenis dan tanggal berlaku itu sudah ada.",
                "errors": { "berlaku_dari": ["Sudah ada kebijakan dengan tanggal berlaku ini."] }
            })),
        )));
    }

    let hasil = sqlx::query(
        "INSERT INTO kebijakan_kos (tipe, nilai, kamar_id, berlaku_dari, persen, plafon_persen, masa_tenggang, nominal, tanggal, dibuat_pada) \
         VALUES ($1, $2, $3, $4::date, $5::numeric, $6::numeric, $7::smallint, $8, $9::smallint, now())",
    )
    .bind(payload["tipe"].as_str().unwrap_or(""))
    .bind(payload["nilai"].as_str().unwrap_or(""))
    .bind(payload["kamar_id"].as_i64())
    .bind(payload["berlaku_dari"].as_str().unwrap_or(""))
    .bind(payload["persen"].as_str().map(|s| s.to_string()))
    .bind(payload["plafon_persen"].as_str().map(|s| s.to_string()))
    .bind(payload["masa_tenggang"].as_i64())
    .bind(payload["nominal"].as_i64())
    .bind(payload["tanggal"].as_i64())
    .execute(&mut **tx)
    .await;
    if let Err(e) = hasil {
        if e.to_string().contains("23505") {
            return Ok(Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "message": "Kebijakan untuk jenis dan tanggal berlaku itu sudah ada.",
                    "errors": { "berlaku_dari": ["Sudah ada baris dengan tanggal berlaku ini."] }
                })),
            )));
        }
        return Err(galat_server(e));
    }
    catat_entitas(
        tx,
        pengguna,
        &format!("kebijakan.{aksi}"),
        "kebijakan_kos",
        0,
        None,
        payload,
    )
    .await?;
    Ok(Ok(()))
}

// ============================================================ validasi (Laravel wording)

async fn validasi_tarif(state: &AppState, bodi: &Value) -> Result<i64, (StatusCode, Json<Value>)> {
    let kamar_id = bodi["kamar_id"]
        .as_i64()
        .ok_or_else(|| galat_bidang("Kamar wajib dipilih.", "kamar_id"))?;
    let ada: Option<i64> = sqlx::query_scalar("SELECT id FROM kamar WHERE id = $1")
        .bind(kamar_id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    if ada.is_none() {
        return Err(galat_bidang("Kamar tidak ditemukan.", "kamar_id"));
    }
    let nilai = bodi["nilai"]
        .as_i64()
        .ok_or_else(|| galat_bidang("Nilai tarif wajib diisi.", "nilai"))?;
    if nilai < 0 {
        return Err(galat_bidang("Tarif tidak boleh negatif.", "nilai"));
    }
    let dari = bodi["berlaku_dari"].as_str().unwrap_or("");
    if dari.is_empty() {
        return Err(galat_bidang("Tanggal berlaku wajib diisi.", "berlaku_dari"));
    }
    if !tanggal_sah(dari) {
        return Err(galat_bidang(
            "Format tanggal harus YYYY-MM-DD.",
            "berlaku_dari",
        ));
    }
    Ok(kamar_id)
}

async fn validasi_komponen(
    state: &AppState,
    bodi: &Value,
) -> Result<(), (StatusCode, Json<Value>)> {
    let nama = bodi["nama"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if nama.is_empty() {
        return Err(galat_bidang("Nama komponen wajib diisi.", "nama"));
    }
    if nama.len() > 100 {
        return Err(galat_bidang("Nama komponen maksimal 100 karakter.", "nama"));
    }
    let nilai = bodi["nilai"]
        .as_i64()
        .ok_or_else(|| galat_bidang("Nilai komponen wajib diisi.", "nilai"))?;
    if nilai < 0 {
        return Err(galat_bidang("Nilai komponen tidak boleh negatif.", "nilai"));
    }
    let dari = bodi["berlaku_dari"].as_str().unwrap_or("");
    if !tanggal_sah(dari) {
        return Err(galat_bidang(
            "Format tanggal harus YYYY-MM-DD.",
            "berlaku_dari",
        ));
    }
    if let Some(k) = bodi["kamar_id"].as_i64() {
        let ada: Option<i64> = sqlx::query_scalar("SELECT id FROM kamar WHERE id = $1")
            .bind(k)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
        if ada.is_none() {
            return Err(galat_bidang("Kamar tidak ditemukan.", "kamar_id"));
        }
    }
    Ok(())
}

/// Matriks kolom dari satu sumber: kolom tak relevan yang tetap dikirim â†’ 422
/// (salah paham ketahuan di awal, bukan diabaikan). Tipe global menolak
/// `kamar_id`; tipe teks membatasi panjang, bukan `in`.
async fn validasi_kebijakan(
    state: &AppState,
    bodi: &Value,
) -> Result<(), (StatusCode, Json<Value>)> {
    let tipe = bodi["tipe"].as_str().unwrap_or("");
    if !pilihan::tipe_tersedia().contains(&tipe) {
        return Err(galat_bidang("Jenis kebijakan tidak dikenal.", "tipe"));
    }
    let nilai = bodi["nilai"].as_str().unwrap_or("");
    let kamar_id = bodi["kamar_id"].as_i64();

    if pilihan::tipe_global().contains(&tipe) && kamar_id.is_some() {
        return Err(galat_bidang(
            "Kebijakan ini berlaku untuk seluruh kos dan tidak boleh diatur per kamar.",
            "kamar_id",
        ));
    }
    if tipe == pilihan::TIPE_NAMA_KOS {
        if nilai.is_empty() {
            return Err(galat_bidang("Nama kos wajib diisi.", "nilai"));
        }
        if nilai.len() > pilihan::MAKS_NAMA_KOS {
            return Err(galat_bidang("Nama kos maksimal 60 karakter.", "nilai"));
        }
    } else if let Some(sah) = pilihan::nilai_sah(tipe)
        && !sah.iter().any(|s| s == nilai)
    {
        return Err(galat_bidang("Nilai kebijakan tidak dikenal.", "nilai"));
    }
    if let Some(k) = kamar_id {
        let ada: Option<i64> = sqlx::query_scalar("SELECT id FROM kamar WHERE id = $1")
            .bind(k)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
        if ada.is_none() {
            return Err(galat_bidang("Kamar tidak ditemukan.", "kamar_id"));
        }
    }
    let dari = bodi["berlaku_dari"].as_str().unwrap_or("");
    if !tanggal_sah(dari) {
        return Err(galat_bidang(
            "Format tanggal harus YYYY-MM-DD.",
            "berlaku_dari",
        ));
    }

    // Kolom wajib ada, kolom terlarang tidak boleh dikirim.
    let wajib = pilihan::kolom_wajib(tipe, nilai);
    for k in &wajib {
        let ada = bodi.get(*k).map(|v| !v.is_null()).unwrap_or(false);
        if !ada {
            return Err(galat_bidang(
                &format!("Kolom {k} wajib diisi untuk kebijakan ini."),
                k,
            ));
        }
    }
    // Kolom bulat yang wajib tidak boleh lolos sebagai string: cek rentang
    // memakai as_i64() sehingga string akan melewati batas dan masuk NULL.
    for k in ["masa_tenggang", "nominal", "tanggal"] {
        if wajib.contains(&k)
            && bodi
                .get(k)
                .map(|v| !v.is_null() && v.as_i64().is_none())
                .unwrap_or(false)
        {
            return Err(galat_bidang(&format!("Kolom {k} harus berupa angka."), k));
        }
    }
    for k in [
        "persen",
        "plafon_persen",
        "masa_tenggang",
        "nominal",
        "tanggal",
    ] {
        if !wajib.contains(&k) && bodi.get(k).map(|v| !v.is_null()).unwrap_or(false) {
            return Err(galat_bidang(
                &format!("Kolom {k} tidak relevan untuk kebijakan ini dan tidak boleh dikirim."),
                k,
            ));
        }
    }
    if let Some(t) = bodi["tanggal"].as_i64()
        && !(1..=pilihan::maks_tanggal(tipe)).contains(&t)
    {
        return Err(galat_bidang(
            &format!("Tanggal harus 1â€“{}.", pilihan::maks_tanggal(tipe)),
            "tanggal",
        ));
    }
    if let Some(p) = bodi["persen"].as_str()
        && !persen_sah(p)
    {
        return Err(galat_bidang(
            "Persen harus angka 0â€“100 dengan maksimal dua desimal.",
            "persen",
        ));
    }
    if let Some(p) = bodi["plafon_persen"].as_str()
        && !persen_sah(p)
    {
        return Err(galat_bidang(
            "Plafon harus angka 0â€“100 dengan maksimal dua desimal.",
            "plafon_persen",
        ));
    }
    if let Some(t) = bodi["masa_tenggang"].as_i64()
        && !(0..=30).contains(&t)
    {
        return Err(galat_bidang("Masa tenggang 0â€“30 hari.", "masa_tenggang"));
    }
    if let Some(n) = bodi["nominal"].as_i64()
        && n < 0
    {
        return Err(galat_bidang("Nominal tidak boleh negatif.", "nominal"));
    }
    Ok(())
}

async fn ajukan_202(
    state: &AppState,
    pengguna: &Pengguna,
    tipe: &str,
    payload: &Value,
    pesan: &str,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let id = usulan::ajukan(&mut tx, pengguna, tipe, payload).await?;
    let ringkasan: String =
        sqlx::query_scalar("SELECT ringkasan FROM usulan_perubahan WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(galat_server)?;
    let penerima: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT id, name, email FROM users WHERE peran = 'pemilik' AND id <> $1 ORDER BY id",
    )
    .bind(pengguna.user.id)
    .fetch_all(&mut *tx)
    .await
    .map_err(galat_server)?;
    let pesan_notifikasi = format!(
        "{} mengusulkan: {} Usulan ditutup otomatis dalam 7 hari.",
        pengguna.user.name, ringkasan
    );
    let mut penerima_email = Vec::new();
    for (user_id, nama, email) in &penerima {
        crate::notifikasi::kirim_in_app(
            &mut tx,
            *user_id,
            "usulan.diajukan",
            "Usulan perubahan menunggu keputusan",
            &pesan_notifikasi,
            Some("/pemilik/persetujuan"),
        )
        .await
        .map_err(galat_server)?;
        if crate::notifikasi::kanal_aktif(&mut tx, *user_id, "usulan.diajukan", "email")
            .await
            .map_err(galat_server)?
        {
            penerima_email.push((nama.clone(), email.clone()));
        }
    }
    tx.commit().await.map_err(galat_server)?;
    for (nama, email) in penerima_email {
        let _ = crate::email::kirim_notifikasi(
            &email,
            &nama,
            "usulan.diajukan",
            "Usulan perubahan menunggu keputusan",
            &pesan_notifikasi,
            Some("/pemilik/persetujuan"),
        )
        .await;
    }
    let ringkasan = usulan_muat_ringkasan(state, id).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "data": { "id": id, "tipe": tipe, "ringkasan": ringkasan, "status": "menunggu", "payload": payload },
            "meta": { "diajukan": true, "pesan": pesan }
        })),
    )
        .into_response())
}

async fn usulan_muat_ringkasan(
    state: &AppState,
    id: i64,
) -> Result<String, (StatusCode, Json<Value>)> {
    let (r,): (String,) = sqlx::query_as("SELECT ringkasan FROM usulan_perubahan WHERE id = $1")
        .bind(id)
        .fetch_one(&state.db)
        .await
        .map_err(galat_server)?;
    Ok(r)
}

async fn nomor_kamar(
    db: &sqlx::PgPool,
    kamar_id: i64,
) -> Result<String, (StatusCode, Json<Value>)> {
    let (n,): (String,) = sqlx::query_as("SELECT nomor FROM kamar WHERE id = $1")
        .bind(kamar_id)
        .fetch_one(db)
        .await
        .map_err(galat_server)?;
    Ok(n)
}

fn tanggal_sah(t: &str) -> bool {
    chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d").is_ok()
}

fn persen_sah(p: &str) -> bool {
    p.parse::<f64>()
        .map(|v| (0.0..=100.0).contains(&v))
        .unwrap_or(false)
}

fn sisa_i64(kunci: &str) -> impl Fn(&str) -> Option<i64> + '_ {
    move |q: &str| {
        q.split('&')
            .find_map(|p| p.strip_prefix(&format!("{kunci}=")))
            .and_then(|v| v.parse().ok())
    }
}

fn sisa_str(kunci: &str) -> impl Fn(&str) -> Option<String> + '_ {
    move |q: &str| {
        q.split('&')
            .find_map(|p| p.strip_prefix(&format!("{kunci}=")))
            .map(|v| v.to_string())
    }
}
