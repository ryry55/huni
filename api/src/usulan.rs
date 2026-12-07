//! Usulan perubahan — PengajuUsulan + PemutusUsulan + UsulanController parity (T26).
//!
//! Yang boleh MENGUSULKAN (pengelola, wewenang ubah_tarif/ubah_kebijakan)
//! tidak boleh MEMUTUSKAN usulannya sendiri (peran pemilik). Kedaluwarsa
//! diperiksa saat diputuskan, bukan oleh penjadwal — tanpa bergantung cron.

use axum::Json;
use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::AppState;
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::pengguna::{Pengguna, peran};

/// Tujuh hari: cukup lama untuk pemilik yang di luar kota, cukup pendek untuk
/// tidak menggantung.
const HARI_KEDALUWARSA: i64 = 7;

/// GET /api/usulan?status= — pemilik semua; pengelola hanya miliknya.
/// `kedaluwarsa` bukan barisnya sendiri: `menunggu` DAN batas lewat.
pub async fn index(
    State(state): State<AppState>,
    pengguna: Pengguna,
    RawQuery(q): RawQuery,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let status = q.as_deref().and_then(sisa_status).unwrap_or("");
    let pemilik = pengguna.user.peran == "pemilik";

    let mut sql = String::from(
        "SELECT u.id, u.tipe, u.ringkasan, u.status, u.alasan, \
                u.dibuat_pada::text, u.diputuskan_pada::text, u.kedaluwarsa_pada::text, \
                (SELECT name FROM users WHERE id = u.diajukan_oleh), \
                (SELECT name FROM users WHERE id = u.diputuskan_oleh), \
                u.payload, CASE WHEN u.status = 'menunggu' AND u.kedaluwarsa_pada < now() \
                  THEN 'kedaluwarsa' ELSE u.status END, \
                (u.status = 'menunggu' AND u.kedaluwarsa_pada >= now()) \
         FROM usulan_perubahan u",
    );
    let mut bind: Vec<i64> = Vec::new();
    let mut syarat: Vec<String> = Vec::new();
    if !pemilik {
        bind.push(pengguna.user.id);
        syarat.push(format!("u.diajukan_oleh = ${}", bind.len()));
    }
    match status {
        "kedaluwarsa" => {
            syarat.push("u.status = 'menunggu' AND u.kedaluwarsa_pada < now()".to_string())
        }
        "menunggu" => {
            syarat.push("u.status = 'menunggu' AND u.kedaluwarsa_pada >= now()".to_string())
        }
        "disetujui" | "ditolak" => syarat.push(format!("u.status = '{status}'")),
        _ => {}
    }
    // Rakit WHERE sekali di akhir: subquery di SELECT juga memuat kata WHERE,
    // jadi menebak dari isi string SQL pernah menempelkan AND tanpa WHERE (500).
    if !syarat.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&syarat.join(" AND "));
    }
    sql.push_str(" ORDER BY u.dibuat_pada DESC, u.id DESC");

    let mut q = sqlx::query_as::<_, BarisUsulan>(crate::sql_aman(sql));
    for b in &bind {
        q = q.bind(*b);
    }
    let rows = q.fetch_all(&state.db).await.map_err(galat_server)?;

    // jumlah_menunggu dari cakupan yang SAMA (pengelola: miliknya saja —
    // angka seluruh tabel membocorkan berapa usulan rekan yang menunggu).
    let menunggu: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM usulan_perubahan WHERE status = 'menunggu' AND kedaluwarsa_pada >= now() \
         AND ($1 OR diajukan_oleh = $2)",
    )
    .bind(pemilik)
    .bind(pengguna.user.id)
    .fetch_one(&state.db)
    .await
    .map_err(galat_server)?;

    let data: Vec<Value> = rows.iter().map(usulan_json).collect();
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": data,
            "meta": {
                "tipe": ["tarif", "kebijakan", "komponen"],
                "label_tipe": { "tarif": "Tarif sewa", "kebijakan": "Kebijakan", "komponen": "Komponen biaya" },
                "jumlah_menunggu": menunggu,
            }
        })),
    )
        .into_response())
}

type BarisUsulan = (
    i64,
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<String>,
    Option<Value>,
    String,
    bool,
);

fn usulan_json(r: &BarisUsulan) -> Value {
    let label_tipe = match r.1.as_str() {
        "tarif" => "Tarif sewa",
        "kebijakan" => "Kebijakan",
        "komponen" => "Komponen biaya",
        _ => "Usulan",
    };
    json!({
        "id": r.0, "tipe": r.1, "ringkasan": r.2, "status": r.3,
        "status_efektif": r.11, "bisa_diputuskan": r.12, "label_tipe": label_tipe,
        "pengusul": r.8, "pemutus": r.9, "alasan": r.4,
        "diajukan_oleh": { "id": null, "nama": r.8 },
        "dibuat_pada": r.5, "diputuskan_pada": r.6, "kedaluwarsa_pada": r.7,
        "diputuskan_oleh": if r.9.is_some() { json!({ "id": null, "nama": r.9 }) } else { Value::Null },
        "payload": r.10.clone().unwrap_or(Value::Null),
    })
}

/// POST /api/usulan/{usulan}/setujui — peran pemilik (T26 inti: pengusul tak
/// boleh memutuskan usulannya sendiri). 409 untuk sudah-diputuskan/kedaluwarsa.
pub async fn setujui(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(usulan_id): Path<i64>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    putuskan(&state, &pengguna, usulan_id, Putusan::Setujui).await
}

/// POST /api/usulan/{usulan}/tolak — alasan wajib; tanpa alasan pengelola
/// mengajukan ulang hal yang sama persis.
pub async fn tolak(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(usulan_id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let alasan = bodi["alasan"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if alasan.is_empty() {
        return Err(galat_bidang("Alasan penolakan wajib diisi.", "alasan"));
    }
    if alasan.len() > 500 {
        return Err(galat_bidang("Alasan maksimal 500 karakter.", "alasan"));
    }
    putuskan(&state, &pengguna, usulan_id, Putusan::Tolak(alasan)).await
}

enum Putusan {
    Setujui,
    Tolak(String),
}

/// PemutusUsulan port: baris dikunci sebelum diperiksa; persetujuan yang
/// gagal 23505 TIDAK menutup usulan (pengelola mengajukan ulang); kedaluwarsa
/// ditolak di sini dengan pesan yang menjelaskan.
async fn putuskan(
    state: &AppState,
    pengguna: &Pengguna,
    usulan_id: i64,
    putusan: Putusan,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    let mut tx = state.db.begin().await.map_err(galat_server)?;

    // FOR UPDATE: dua pemilik yang menekan Setujui bersamaan akan lolos
    // pemeriksaan status tanpa kunci, dan keduanya menulis baris tarif.
    let usulan: Option<BarisUsulan> = sqlx::query_as(
        "SELECT u.id, u.tipe, u.ringkasan, u.status, u.alasan, \
                u.dibuat_pada::text, u.diputuskan_pada::text, u.kedaluwarsa_pada::text, \
                (SELECT name FROM users WHERE id = u.diajukan_oleh), \
                (SELECT name FROM users WHERE id = u.diputuskan_oleh), \
                u.payload, CASE WHEN u.status = 'menunggu' AND u.kedaluwarsa_pada < now() \
                  THEN 'kedaluwarsa' ELSE u.status END, \
                (u.status = 'menunggu' AND u.kedaluwarsa_pada >= now()) \
         FROM usulan_perubahan u WHERE u.id = $1 FOR UPDATE",
    )
    .bind(usulan_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(galat_server)?;
    let Some(u) = usulan else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Usulan tidak ditemukan." })),
        ));
    };

    if u.3 != "menunggu" {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({ "message": "Usulan ini sudah diputuskan." })),
        ));
    }
    let kedaluwarsa: bool =
        sqlx::query_scalar("SELECT kedaluwarsa_pada < now() FROM usulan_perubahan WHERE id = $1")
            .bind(usulan_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(galat_server)?;
    if kedaluwarsa {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({
                "message": "Usulan ini sudah lewat 7 hari sejak diajukan, jadi ditutup otomatis. Minta pengelola mengajukan ulang bila perubahannya masih diperlukan."
            })),
        ));
    }

    // Payload sudah divalidasi saat diajukan — tidak divalidasi ulang.
    let payload = u.10.clone().unwrap_or(json!({}));

    match &putusan {
        Putusan::Setujui => {
            // Baris sungguhan ditulis lewat jalur yang sama dengan pemilik
            // langsung, aksi auditnya `*.setujui` — kalimatnya beda: menjawab
            // "siapa yang menyetujui" (pengusul sudah tercatat di `*.usul`).
            let hasil =
                crate::tarif::terapkan_payload(&mut tx, &u.1, &payload, pengguna, "setujui")
                    .await?;
            if let Err(resp) = hasil {
                return Ok(resp.into_response());
            }
            sqlx::query(
                "UPDATE usulan_perubahan SET status = 'disetujui', diputuskan_oleh = $1, diputuskan_pada = now() WHERE id = $2",
            )
            .bind(pengguna.user.id)
            .bind(usulan_id)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
        }
        Putusan::Tolak(alasan) => {
            sqlx::query(
                "UPDATE usulan_perubahan SET status = 'ditolak', diputuskan_oleh = $1, diputuskan_pada = now(), alasan = $2 WHERE id = $3",
            )
            .bind(pengguna.user.id)
            .bind(alasan)
            .bind(usulan_id)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
            // Penolakan adalah keputusan yang sama nyatanya — jejaknya harus
            // menjawab "kenapa tarif ini tidak jadi naik".
            catat_entitas(
                &mut tx,
                pengguna,
                "usulan.tolak",
                "usulan_perubahan",
                usulan_id,
                None,
                &json!({ "status": "ditolak", "alasan": alasan, "ringkasan": u.2 }),
            )
            .await?;
        }
    }
    tx.commit().await.map_err(galat_server)?;

    let segar = muat_segar(state, usulan_id).await?;
    Ok((StatusCode::OK, Json(json!({ "data": segar }))).into_response())
}

async fn muat_segar(state: &AppState, usulan_id: i64) -> Result<Value, (StatusCode, Json<Value>)> {
    let row: Option<BarisUsulan> = sqlx::query_as(
        "SELECT u.id, u.tipe, u.ringkasan, u.status, u.alasan, \
                u.dibuat_pada::text, u.diputuskan_pada::text, u.kedaluwarsa_pada::text, \
                (SELECT name FROM users WHERE id = u.diajukan_oleh), \
                (SELECT name FROM users WHERE id = u.diputuskan_oleh), \
                u.payload, CASE WHEN u.status = 'menunggu' AND u.kedaluwarsa_pada < now() \
                  THEN 'kedaluwarsa' ELSE u.status END, \
                (u.status = 'menunggu' AND u.kedaluwarsa_pada >= now()) \
         FROM usulan_perubahan u WHERE u.id = $1",
    )
    .bind(usulan_id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    Ok(row.map(|r| usulan_json(&r)).unwrap_or(Value::Null))
}

/// PengajuUsulan port — menulis baris usulan + jejak `*.usul`, TIDAK menulis
/// tarif/kebijakan/komponen. Itu satu-satunya beda "mengusulkan" vs "menetapkan".
pub(crate) async fn ajukan(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    pengaju: &Pengguna,
    tipe: &str,
    payload: &Value,
) -> Result<i64, (StatusCode, Json<Value>)> {
    let ringkasan = ringkas(tipe, payload);
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO usulan_perubahan (tipe, payload, ringkasan, status, diajukan_oleh, dibuat_pada, kedaluwarsa_pada) \
         VALUES ($1, $2, $3, 'menunggu', $4, now(), now() + ($5::int * interval '1 day')) RETURNING id",
    )
    .bind(tipe)
    .bind(payload)
    .bind(&ringkasan)
    .bind(pengaju.user.id)
    .bind(HARI_KEDALUWARSA)
    .fetch_one(&mut **tx)
    .await
    .map_err(galat_server)?;

    // Jejak ditulis saat diajukan, bukan saat disetujui: usulan yang tidak
    // pernah diputuskan tetap meninggalkan jejak bahwa ia pernah ada.
    catat_entitas(
        tx,
        pengaju,
        &format!("{tipe}.usul"),
        "usulan_perubahan",
        id,
        None,
        &json!({ "tipe": tipe, "ringkasan": ringkasan, "diajukan_oleh": pengaju.user.name }),
    )
    .await?;
    Ok(id)
}

/// Ringkasan satu kalimat untuk antrean — JenisUsulan::ringkasan parity.
fn ringkas(tipe: &str, payload: &Value) -> String {
    let kamar = payload["kamar_id"].as_i64().map(|k| format!("kamar {k}"));
    match tipe {
        "tarif" => {
            let nilai = payload["nilai"].as_i64().unwrap_or(0);
            let dari = payload["berlaku_dari"].as_str().unwrap_or("");
            format!(
                "Tarif {} menjadi Rp {} per bulan sejak {}.",
                kamar.map(|k| k.to_string()).unwrap_or_default(),
                crate::tagihan::format_rp(nilai).trim_start_matches("Rp "),
                dari
            )
        }
        "kebijakan" => {
            format!(
                "Kebijakan {:?} menjadi {:?}.",
                payload["tipe"], payload["nilai"]
            )
        }
        "komponen" => {
            format!(
                "Komponen {:?} menjadi Rp {:?} per bulan.",
                payload["nama"], payload["nilai"]
            )
        }
        lain => format!("Usulan {lain}."),
    }
}

fn sisa_status(q: &str) -> Option<&str> {
    q.split('&').find_map(|p| p.strip_prefix("status="))
}
