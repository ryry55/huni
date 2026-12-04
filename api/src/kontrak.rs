//! Kontrak sewa — KontrakController parity (S1.9, REV-SEC-02, temuan #4).
//!
//! Tarif kontrak berasal dari satu tempat: riwayat `tarif_sewa`. Angka yang
//! diketik formulir hanya boleh menjadi baris PERTAMA riwayat kamar itu, dan
//! hanya oleh pemilik. Kontrak masa depan lahir `dipesan` — tidak ditagih dan
//! tidak menempati kamar.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::AppState;
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::pengguna::{Pengguna, peran, wewenang};

/// Satu query: kontrak + kamar + penghuni.
const SQL_KONTRAK: &str = "\
SELECT k.id, k.kamar_id, k.penghuni_id, k.tgl_masuk::text, k.tgl_keluar::text, \
       k.tarif_awal::text, k.status, ka.nomor, p.nama \
FROM kontrak k \
LEFT JOIN kamar ka ON ka.id = k.kamar_id \
LEFT JOIN penghuni p ON p.id = k.penghuni_id \
";

type BarisKontrak = (
    i64,
    i64,
    i64,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
    Option<String>,
);

fn baris_json(r: &BarisKontrak) -> Value {
    json!({
        "id": r.0, "kamar_id": r.1, "penghuni_id": r.2,
        "tgl_masuk": r.3, "tgl_keluar": r.4,
        "tarif_awal": r.5.parse::<i64>().unwrap_or(0),
        "status": r.6,
        "kamar": json!({ "id": r.1, "nomor": r.7 }),
        "penghuni": json!({ "id": r.2, "nama": r.8 }),
    })
}

fn galat_404() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Kontrak tidak ditemukan." })),
    )
}

/// GET /api/kontrak — peran pemilik|pengelola, terbaru (tgl_masuk) dulu.
pub async fn index(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let rows: Vec<BarisKontrak> = sqlx::query_as(crate::sql_aman(format!(
        "{SQL_KONTRAK} ORDER BY k.tgl_masuk DESC, k.id DESC"
    )))
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": rows.iter().map(baris_json).collect::<Vec<_>>() })),
    ))
}

/// GET /api/kontrak/{id} — satu baris.
pub async fn tampilkan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let row: Option<BarisKontrak> =
        sqlx::query_as(crate::sql_aman(format!("{SQL_KONTRAK} WHERE k.id = $1")))
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    match row {
        Some(r) => Ok((StatusCode::OK, Json(json!({ "data": baris_json(&r) })))),
        None => Err(galat_404()),
    }
}

/// POST /api/kontrak — wewenang kelola_penghuni; tarif dari satu sumber.
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_penghuni").await?;

    let kamar_id = bodi["kamar_id"]
        .as_i64()
        .ok_or_else(|| galat_bidang("Kamar wajib dipilih.", "kamar_id"))?;
    let penghuni_id = bodi["penghuni_id"]
        .as_i64()
        .ok_or_else(|| galat_bidang("Penghuni wajib dipilih.", "penghuni_id"))?;
    let tgl_masuk = bodi["tgl_masuk"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if tgl_masuk.is_empty() {
        return Err(galat_bidang("Tanggal masuk wajib diisi.", "tgl_masuk"));
    }
    let tgl = chrono::NaiveDate::parse_from_str(&tgl_masuk, "%Y-%m-%d").map_err(|_| {
        // Laravel 'date': teks yang tidak bisa diurai → pesan validasi sama.
        galat_bidang("Tanggal masuk wajib diisi.", "tgl_masuk")
    })?;
    let hari_ini = crate::tagihan::hari_ini();
    let batas = hari_ini + chrono::Duration::days(365);
    if tgl > batas {
        return Err(galat_bidang(
            "Tanggal masuk terlalu jauh di masa depan (maksimal satu tahun).",
            "tgl_masuk",
        ));
    }
    let tarif_diminta = match bodi.get("tarif") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_i64() {
            Some(n) if n >= 0 => Some(n),
            Some(_) => return Err(galat_bidang("Tarif tidak boleh negatif.", "tarif")),
            None => {
                return Err(galat_bidang(
                    "Tarif harus angka bulat rupiah, tanpa desimal.",
                    "tarif",
                ));
            }
        },
    };

    // Kamar + penghuni harus ada (Rule::exists).
    let (nomor, status_huni): (String, String) =
        sqlx::query_as("SELECT nomor, status_huni FROM kamar WHERE id = $1")
            .bind(kamar_id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?
            .ok_or_else(|| galat_bidang("Kamar tidak ditemukan.", "kamar_id"))?;
    let ada_penghuni: Option<i64> = sqlx::query_scalar("SELECT id FROM penghuni WHERE id = $1")
        .bind(penghuni_id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    if ada_penghuni.is_none() {
        return Err(galat_bidang("Penghuni tidak ditemukan.", "penghuni_id"));
    }

    // Kamar sedang diperbaiki tidak boleh disewakan (T14).
    if status_huni == "perbaikan" {
        return Err(galat_bidang(
            &format!(
                "Kamar {nomor} sedang diperbaiki. Tandai laporan kerusakannya selesai lebih dulu di layar Kamar."
            ),
            "kamar_id",
        ));
    }

    // Tarif berlaku pada tanggal masuk: baris berlaku_dari terbesar <= tgl.
    let tarif_berlaku: Option<(i64, String)> = sqlx::query_as(
        "SELECT nilai::bigint, berlaku_dari::text FROM tarif_sewa \
         WHERE kamar_id = $1 AND berlaku_dari <= $2::date \
         ORDER BY berlaku_dari DESC, id DESC LIMIT 1",
    )
    .bind(kamar_id)
    .bind(&tgl_masuk)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;

    match (&tarif_berlaku, tarif_diminta) {
        (Some((nilai, dari)), Some(diminta)) if *nilai != diminta => {
            return Err(galat_422(
                &format!(
                    "Kamar {nomor} sudah punya tarif {} yang berlaku sejak {dari}. Untuk mengubah tarif, pakai menu Atur tarif pada kamar tersebut.",
                    crate::tagihan::format_rp(*nilai)
                ),
                "tarif",
                "Tarif tidak sama dengan tarif yang sudah berlaku untuk kamar ini.",
            ));
        }
        (None, None) => {
            return Err(galat_422(
                "Tarif kamar belum ditetapkan. Isi tarif pada formulir, atau atur tarif kamar lebih dulu.",
                "tarif",
                "Tarif wajib diisi karena kamar ini belum punya tarif.",
            ));
        }
        // REV-SEC-02: menetapkan tarif pertama = wewenang pemilik.
        (None, Some(_)) if pengguna.user.peran != "pemilik" => {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "message": format!(
                        "Kamar {nomor} belum punya tarif. Penetapan tarif adalah wewenang pemilik: minta pemilik menetapkannya lewat menu Atur tarif, atau ajukan usulan tarif dari menu itu."
                    ),
                    "kode": "tarif_perlu_pemilik",
                    "errors": { "tarif": ["Kamar ini belum punya tarif, dan Anda bukan pemilik yang berwenang menetapkannya."] }
                })),
            ));
        }
        _ => {}
    }

    // Kontrak aktif/dipesan sudah ada? Partial unique index adalah pengaman
    // balapan dua sisi (store vs akhiri sama-sama mengunci baris kamar);
    // pre-check di sini menerjemahkannya lebih awal ke pesan yang jelas.
    let sibuk: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM kontrak WHERE kamar_id = $1 AND status IN ('aktif', 'dipesan') LIMIT 1",
    )
    .bind(kamar_id)
    .fetch_optional(&state.db)
    .await
    .map_err(galat_server)?;
    if sibuk.is_some() {
        return Err(galat_422(
            "Kamar ini sudah punya kontrak aktif atau sudah dipesan. Pilih kamar lain, atau akhiri kontrak yang ada.",
            "kamar_id",
            "Kamar ini sudah punya kontrak aktif atau sudah dipesan.",
        ));
    }

    let status_kontrak = if tgl > hari_ini { "dipesan" } else { "aktif" };

    let mut tx = state.db.begin().await.map_err(galat_server)?;

    // Kunci baris kamar (temuan #4): akhiri() mengunci baris yang sama.
    sqlx::query("SELECT id FROM kamar WHERE id = $1 FOR UPDATE")
        .bind(kamar_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(galat_server)?;

    // Kamar belum punya tarif: baris pertama riwayat dari angka pemilik,
    // lewat jalur yang sama dengan menu Atur tarif (jejak audit).
    let tarif_akhir = match tarif_berlaku {
        Some((nilai, _)) => nilai,
        None => {
            let payload = json!({
                "kamar_id": kamar_id,
                "nilai": tarif_diminta.unwrap_or(0),
                "berlaku_dari": tgl_masuk,
            });
            let hasil =
                crate::tarif::terapkan_payload(&mut tx, "tarif", &payload, &pengguna, "tambah")
                    .await?;
            if let Err(resp) = hasil {
                return Ok(resp.into_response());
            }
            tarif_diminta.unwrap_or(0)
        }
    };

    let (kontrak_id,): (i64,) = sqlx::query_as(
        "INSERT INTO kontrak (kamar_id, penghuni_id, tgl_masuk, tarif_awal, status, created_at, updated_at) \
         VALUES ($1, $2, $3::date, $4, $5, now(), now()) RETURNING id",
    )
    .bind(kamar_id)
    .bind(penghuni_id)
    .bind(&tgl_masuk)
    .bind(tarif_akhir)
    .bind(status_kontrak)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        // Balapan dua POST: pre-check lolos, lock kamar antre, lalu INSERT
        // kalah oleh index unik parsial. Terjemahkan seperti pre-check.
        if e.to_string().contains("23505") {
            galat_422(
                "Kamar ini sudah punya kontrak aktif atau sudah dipesan. Pilih kamar lain, atau akhiri kontrak yang ada.",
                "kamar_id",
                "Kamar ini sudah punya kontrak aktif atau sudah dipesan.",
            )
        } else {
            galat_server(e)
        }
    })?;

    sqlx::query("UPDATE kamar SET status_huni = $1, updated_at = now() WHERE id = $2")
        .bind(if status_kontrak == "aktif" {
            "terisi"
        } else {
            "dipesan"
        })
        .bind(kamar_id)
        .execute(&mut *tx)
        .await
        .map_err(galat_server)?;

    catat_entitas(
        &mut tx,
        &pengguna,
        "kontrak.tambah",
        "kontrak",
        kontrak_id,
        None,
        &json!({
            "kamar_id": kamar_id, "penghuni_id": penghuni_id,
            "tgl_masuk": tgl_masuk, "tarif_awal": tarif_akhir, "status": status_kontrak
        }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    let row: BarisKontrak = sqlx::query_as(crate::sql_aman(format!(
        "{SQL_KONTRAK} WHERE k.id = {kontrak_id}"
    )))
    .fetch_one(&state.db)
    .await
    .map_err(galat_server)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": baris_json(&row) })),
    )
        .into_response())
}

/// POST /api/kontrak/{id}/akhiri — kamar pulih bila tak ada kontrak aktif lain.
pub async fn akhiri(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "kelola_penghuni").await?;

    let (status, tgl_keluar, kamar_id): (String, Option<String>, i64) =
        sqlx::query_as("SELECT status, tgl_keluar::text, kamar_id FROM kontrak WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?
            .ok_or(galat_404())?;

    if status == "selesai" {
        return Err(galat_422(
            "Kontrak ini sudah berstatus selesai.",
            "status",
            "Kontrak ini sudah berstatus selesai.",
        ));
    }

    let hari_ini = crate::tagihan::hari_ini().to_string();
    let keluar = tgl_keluar.clone().unwrap_or(hari_ini);

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    // Kunci baris kamar sebelum memeriksa kontrak aktif (temuan #4, sisi kedua).
    sqlx::query("SELECT id FROM kamar WHERE id = $1 FOR UPDATE")
        .bind(kamar_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(galat_server)?;

    sqlx::query(
        "UPDATE kontrak SET status = 'selesai', tgl_keluar = $1::date, updated_at = now() WHERE id = $2",
    )
    .bind(&keluar)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    let masih_aktif: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM kontrak WHERE kamar_id = $1 AND status = 'aktif' AND id <> $2 LIMIT 1",
    )
    .bind(kamar_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(galat_server)?;

    if masih_aktif.is_none() {
        // Kamar yang sedang diperbaiki tetap `perbaikan` (T14).
        let diperbaiki: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM laporan_kerusakan WHERE kamar_id = $1 AND selesai_pada IS NULL LIMIT 1",
        )
        .bind(kamar_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(galat_server)?;
        sqlx::query("UPDATE kamar SET status_huni = $1, updated_at = now() WHERE id = $2")
            .bind(if diperbaiki.is_some() {
                "perbaikan"
            } else {
                "kosong"
            })
            .bind(kamar_id)
            .execute(&mut *tx)
            .await
            .map_err(galat_server)?;
    }

    catat_entitas(
        &mut tx,
        &pengguna,
        "kontrak.akhir",
        "kontrak",
        id,
        Some(json!({ "status": status, "tgl_keluar": tgl_keluar.clone() })),
        &json!({ "status": "selesai", "tgl_keluar": keluar }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    let row: BarisKontrak =
        sqlx::query_as(crate::sql_aman(format!("{SQL_KONTRAK} WHERE k.id = {id}")))
            .fetch_one(&state.db)
            .await
            .map_err(galat_server)?;
    Ok((StatusCode::OK, Json(json!({ "data": baris_json(&row) }))))
}

fn galat_422(pesan: &str, bidang: &str, pesan_bidang: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({ "message": pesan, "errors": { bidang: [pesan_bidang] } })),
    )
}

/// GET /api/cron/kontrak — `kontrak:mulai` 00:05 WIB: kontrak `dipesan`
/// yang tanggal masuknya tiba berubah menjadi `aktif` (idempoten).
pub async fn cron_mulai(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    let rahasia = std::env::var("CRON_SECRET").unwrap_or_default();
    if rahasia.is_empty() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "message": "Endpoint cron belum dikonfigurasi. Setel CRON_SECRET." })),
        );
    }
    let dikirim = crate::gateway::bearer(&headers);
    if dikirim.is_empty() || !crate::gateway::sama_waktu(rahasia.as_bytes(), dikirim.as_bytes()) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "Tidak berwenang." })),
        );
    }

    let mut koneksi = match state.db.acquire().await {
        Ok(k) => k,
        Err(e) => {
            tracing::error!("cron.kontrak.koneksi: {e}");
            return galat_server_value();
        }
    };
    let dapat: bool = match sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(7_331_000_003_i64)
        .fetch_one(&mut *koneksi)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("cron.kontrak.kunci: {e}");
            return galat_server_value();
        }
    };
    if !dapat {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "data": { "dijalankan": false, "keluaran": "Pemulaan kontrak lain sedang berjalan." }
            })),
        );
    }

    let tanggal = crate::tagihan::hari_ini();
    let hasil = mulai_kontrak(&state, tanggal).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(7_331_000_003_i64)
        .execute(&mut *koneksi)
        .await;
    drop(koneksi);

    match hasil {
        Ok(keluaran) => (
            StatusCode::OK,
            Json(json!({ "data": { "dijalankan": true, "keluaran": keluaran } })),
        ),
        Err(sebab) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "message": "Kontrak gagal dijalankan.",
                "errors": { "kontrak": [sebab] }
            })),
        ),
    }
}

async fn mulai_kontrak(state: &AppState, tanggal: chrono::NaiveDate) -> Result<String, String> {
    let baris: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT k.id, k.kamar_id, ka.nomor FROM kontrak k \
         LEFT JOIN kamar ka ON ka.id = k.kamar_id \
         WHERE k.status = 'dipesan' AND k.tgl_masuk <= $1 ORDER BY k.id",
    )
    .bind(tanggal)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;

    if baris.is_empty() {
        return Ok(format!(
            "Tidak ada kontrak yang perlu dimulai pada {tanggal}."
        ));
    }

    let total = baris.len();
    let mut tx = state.db.begin().await.map_err(|e| e.to_string())?;
    let mut jumlah = 0;
    let mut catatan = String::new();

    for (id, kamar_id, nomor) in &baris {
        let sudah_ada: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM kontrak WHERE kamar_id = $1 AND status = 'aktif' AND id <> $2)",
        )
        .bind(kamar_id)
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        if sudah_ada {
            catatan.push_str(&format!(
                "\n  dilewati: kontrak #{id} (kamar {} sudah punya kontrak aktif)",
                nomor.as_deref().unwrap_or("-")
            ));
            continue;
        }

        sqlx::query("UPDATE kontrak SET status = 'aktif', updated_at = now() WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;

        let diperbaiki: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM laporan_kerusakan WHERE kamar_id = $1 AND selesai_pada IS NULL)",
        )
        .bind(kamar_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        sqlx::query("UPDATE kamar SET status_huni = $1, updated_at = now() WHERE id = $2")
            .bind(if diperbaiki { "perbaikan" } else { "terisi" })
            .bind(kamar_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        jumlah += 1;
    }

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(format!("Kontrak dimulai: {jumlah} dari {total}.{catatan}"))
}

fn galat_server_value() -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "message": "Kesalahan server." })),
    )
}
