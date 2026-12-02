//! Log audit (R-07) + status penyiapan (T19).
//!
//! Audit hanya punya satu aksi baca: log ditulis oleh `catat_entitas` di dalam
//! transaksi perubahan, bukan lewat HTTP. Endpoint tulis akan memungkinkan
//! jejak palsu, dan itu menghancurkan seluruh gunanya.
//!
//! Penyiapan dihitung dari keadaan tabel, bukan penanda tersimpan: penanda bisa
//! benar padahal kamarnya sudah dihapus, dan tidak pernah ikut pulih dari
//! backup.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{Datelike, FixedOffset, NaiveDate};
use serde_json::{Value, json};

use crate::AppState;
use crate::fasilitas::{galat_bidang, galat_server};
use crate::kebijakan::{TIPE_DENDA, TIPE_JATUH_TEMPO, TIPE_SATUAN_SEWA};
use crate::pengguna::{Pengguna, peran, wewenang};

fn waktu_iso(t: chrono::DateTime<chrono::Utc>) -> String {
    let wib = FixedOffset::east_opt(7 * 3600).expect("offset WIB tetap");
    t.with_timezone(&wib)
        .format("%Y-%m-%dT%H:%M:%S+07:00")
        .to_string()
}

#[derive(sqlx::FromRow)]
struct BarisAudit {
    id: i64,
    aktor_id: Option<i64>,
    aktor_nama: Option<String>,
    aksi: String,
    entitas: String,
    entitas_id: Option<i64>,
    dibuat_pada: chrono::DateTime<chrono::Utc>,
    nilai_lama: Option<Value>,
    nilai_baru: Option<Value>,
}

/// GET /api/audit-log — 5 filter, urut terbaru, meta jumlah/batas/dipotong.
pub async fn audit_index(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "baca_audit").await?;

    // `filled` + trim: kunci kosong berarti tanpa filter. Validasi Laravel
    // berjalan lebih dulu; nilai kosong lolos sebagai null.
    let teks = |kunci: &str, maks: usize| -> Result<Option<String>, (StatusCode, Json<Value>)> {
        let Some(v) = q.get(kunci) else {
            return Ok(None);
        };
        let v = v.trim();
        if v.is_empty() {
            return Ok(None);
        }
        if v.chars().count() > maks {
            return Err(galat_bidang(
                &format!("{kunci} tidak boleh lebih dari {maks} karakter."),
                kunci,
            ));
        }
        Ok(Some(v.to_string()))
    };
    let angka =
        |kunci: &str, maks: Option<i64>| -> Result<Option<i64>, (StatusCode, Json<Value>)> {
            let Some(v) = q.get(kunci) else {
                return Ok(None);
            };
            let v = v.trim();
            if v.is_empty() {
                return Ok(None);
            }
            let n = v.parse::<i64>().map_err(|_| {
                galat_bidang(&format!("{kunci} harus berupa bilangan bulat."), kunci)
            })?;
            if n < 1 {
                return Err(galat_bidang(&format!("{kunci} harus setidaknya 1."), kunci));
            }
            if let Some(maks) = maks
                && n > maks
            {
                return Err(galat_bidang(
                    &format!("{kunci} tidak boleh lebih dari {maks}."),
                    kunci,
                ));
            }
            Ok(Some(n))
        };

    let entitas = teks("entitas", 40)?;
    let entitas_id = angka("entitas_id", None)?;
    let aksi = teks("aksi", 60)?;
    let aktor_id = angka("aktor_id", None)?;
    let batas = angka("batas", Some(500))?.unwrap_or(200);

    let rows: Vec<BarisAudit> = sqlx::query_as(
        "SELECT id, aktor_id, aktor_nama, aksi, entitas, entitas_id, dibuat_pada, \
                nilai_lama, nilai_baru FROM log_audit \
         WHERE ($1::text IS NULL OR entitas = $1) \
           AND ($2::bigint IS NULL OR entitas_id = $2) \
           AND ($3::text IS NULL OR aksi = $3) \
           AND ($4::bigint IS NULL OR aktor_id = $4) \
         ORDER BY dibuat_pada DESC, id DESC LIMIT $5",
    )
    .bind(&entitas)
    .bind(entitas_id)
    .bind(&aksi)
    .bind(aktor_id)
    .bind(batas)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": rows.iter().map(|r| json!({
                "id": r.id,
                "aktor_id": r.aktor_id,
                "aktor_nama": r.aktor_nama,
                "aksi": r.aksi,
                "entitas": r.entitas,
                "entitas_id": r.entitas_id,
                "waktu": waktu_iso(r.dibuat_pada),
                "nilai_lama": r.nilai_lama,
                "nilai_baru": r.nilai_baru
            })).collect::<Vec<_>>(),
            "meta": {
                "jumlah": rows.len(),
                "batas": batas,
                "dipotong": rows.len() as i64 >= batas
            }
        })),
    ))
}

/// Ringkasan data yang dibutuhkan penyiapan — dipisah supaya string dan
/// hitungannya bisa diuji tanpa basis data.
struct Ringkasan {
    kebijakan_kurang: Vec<&'static str>,
    kamar: Vec<(String, bool)>, // nomor, punya tarif
    rekening_aktif: i64,
    ada_penghuni: bool,
}

fn label_tipe(tipe: &'static str) -> &'static str {
    match tipe {
        TIPE_SATUAN_SEWA => "satuan sewa",
        TIPE_JATUH_TEMPO => "cara jatuh tempo",
        TIPE_DENDA => "aturan denda",
        lain => lain,
    }
}

fn susun(r: &Ringkasan) -> Value {
    let kebijakan_selesai = r.kebijakan_kurang.is_empty();
    let kamar_selesai = !r.kamar.is_empty();
    let tanpa_tarif: Vec<&String> = r
        .kamar
        .iter()
        .filter(|(_, punya)| !punya)
        .map(|(nomor, _)| nomor)
        .collect();
    let tarif_selesai = kamar_selesai && tanpa_tarif.is_empty();
    let rekening_selesai = r.rekening_aktif > 0;

    let rincian_tarif = if !kamar_selesai {
        "Tambahkan kamar lebih dulu.".to_string()
    } else if tarif_selesai {
        "Semua kamar sudah punya tarif.".to_string()
    } else {
        let nomor = tanpa_tarif
            .iter()
            .take(5)
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let sisa = tanpa_tarif.len() - tanpa_tarif.len().min(5);
        format!(
            "Belum bertarif: {nomor}{}.",
            if sisa > 0 {
                format!(", dan {sisa} lainnya")
            } else {
                String::new()
            }
        )
    };

    let langkah = json!([
        {
            "kunci": "kebijakan",
            "judul": "Tetapkan kebijakan kos",
            "keterangan": "Satuan sewa, cara jatuh tempo, dan aturan denda. Tanpa ketiganya tagihan tidak bisa terbit - sistem tidak menebak kebijakan kos.",
            "selesai": kebijakan_selesai,
            "wajib": true,
            "rincian": if kebijakan_selesai {
                Value::Null
            } else {
                json!(format!(
                    "Belum ditetapkan: {}.",
                    r.kebijakan_kurang.iter().map(|t| label_tipe(t)).collect::<Vec<_>>().join(", ")
                ))
            },
            "tautan": "/pemilik/kebijakan",
            "aksi": "Isi kebijakan"
        },
        {
            "kunci": "kamar",
            "judul": "Tambahkan kamar",
            "keterangan": "Satu baris per kamar yang disewakan. Nomor kamar inilah yang muncul di tagihan penghuni.",
            "selesai": kamar_selesai,
            "wajib": true,
            "rincian": if kamar_selesai {
                format!("{} kamar terdaftar.", r.kamar.len())
            } else {
                "Belum ada kamar sama sekali.".to_string()
            },
            "tautan": "/pemilik/kamar",
            "aksi": "Tambah kamar"
        },
        {
            "kunci": "tarif",
            "judul": "Tetapkan tarif tiap kamar",
            "keterangan": "Tarif per bulan untuk setiap kamar. Tagihan dihitung dari sini, dan mengubahnya menambah baris baru - riwayat lama tetap tersimpan.",
            "selesai": tarif_selesai,
            "wajib": true,
            "rincian": rincian_tarif,
            "tautan": "/pemilik/kamar",
            "aksi": "Atur tarif"
        },
        {
            "kunci": "rekening",
            "judul": "Tambahkan rekening tujuan pembayaran",
            "keterangan": "Ke mana penghuni mentransfer. Tanpa ini portal penghuni tidak bisa memberi tahu cara membayar, dan setiap penghuni akan bertanya lewat WhatsApp.",
            "selesai": rekening_selesai,
            "wajib": true,
            "rincian": if rekening_selesai {
                format!("{} rekening aktif.", r.rekening_aktif)
            } else {
                "Belum ada rekening aktif.".to_string()
            },
            "tautan": "/pemilik/rekening",
            "aksi": "Tambah rekening"
        },
        {
            "kunci": "penghuni",
            "judul": "Catat penghuni pertama",
            "keterangan": "Tidak wajib untuk mulai. Kos yang baru dibuka boleh belum punya penghuni; langkah ini baru perlu saat kamar benar-benar ditempati.",
            "selesai": r.ada_penghuni,
            "wajib": false,
            "rincian": Value::Null,
            "tautan": "/pemilik/penghuni",
            "aksi": "Tambah penghuni"
        }
    ]);

    let wajib = langkah
        .as_array()
        .expect("larik langkah")
        .iter()
        .filter(|l| l["wajib"] == true)
        .collect::<Vec<_>>();
    let jumlah_selesai = wajib.iter().filter(|l| l["selesai"] == true).count();

    json!({
        "selesai": jumlah_selesai == wajib.len(),
        "jumlah_selesai": jumlah_selesai,
        "jumlah_wajib": wajib.len(),
        "langkah": langkah
    })
}

fn hari_ini_jakarta() -> NaiveDate {
    chrono::Utc::now()
        .with_timezone(&FixedOffset::east_opt(7 * 3600).expect("offset WIB tetap"))
        .date_naive()
}

/// GET /api/penyiapan — peran pemilik|pengelola, tanpa wewenang.
pub async fn penyiapan(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;

    let hari = hari_ini_jakarta();
    let awal_bulan = NaiveDate::from_ymd_opt(hari.year(), hari.month(), 1).expect("awal bulan");

    // `tipeYangKurang(awal bulan)` untuk kebijakan GLOBAL (kamar = null).
    let ada: Vec<(String,)> = sqlx::query_as(
        "SELECT DISTINCT ON (tipe) tipe FROM kebijakan_kos \
         WHERE kamar_id IS NULL AND berlaku_dari <= $1::date \
         ORDER BY tipe, berlaku_dari DESC, id DESC",
    )
    .bind(awal_bulan)
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    let ada: Vec<&str> = ada.iter().map(|r| r.0.as_str()).collect();
    let kebijakan_kurang: Vec<&'static str> = [TIPE_SATUAN_SEWA, TIPE_JATUH_TEMPO, TIPE_DENDA]
        .into_iter()
        .filter(|t| !ada.contains(t))
        .collect();

    // `with('tarifTerakhir')->orderBy('nomor')`: latestOfMany = id terbesar.
    let kamar: Vec<(String, bool)> = sqlx::query_as(
        "SELECT k.nomor, EXISTS (SELECT 1 FROM tarif_sewa t WHERE t.kamar_id = k.id) \
         FROM kamar k ORDER BY k.nomor",
    )
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let rekening_aktif: i64 =
        sqlx::query_scalar("SELECT count(*) FROM rekening WHERE aktif = true")
            .fetch_one(&state.db)
            .await
            .map_err(galat_server)?;

    let ada_penghuni: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM penghuni)")
        .fetch_one(&state.db)
        .await
        .map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({ "data": susun(&Ringkasan {
            kebijakan_kurang,
            kamar,
            rekening_aktif,
            ada_penghuni,
        }) })),
    ))
}

/// GET /api/pemilik/saja — hanya pemilik; 200 dengan pesan.
pub async fn pemilik_saja(
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": { "pesan": "Hanya pemilik yang bisa membaca ini." } })),
    ))
}

#[cfg(test)]
mod tes {
    use super::*;

    fn kosong() -> Ringkasan {
        Ringkasan {
            kebijakan_kurang: vec![TIPE_SATUAN_SEWA, TIPE_JATUH_TEMPO, TIPE_DENDA],
            kamar: Vec::new(),
            rekening_aktif: 0,
            ada_penghuni: false,
        }
    }

    #[test]
    fn penyiapan_kos_baru_verbatim() {
        let v = susun(&kosong());
        assert_eq!(v["selesai"], false);
        assert_eq!(v["jumlah_selesai"], 0);
        assert_eq!(v["jumlah_wajib"], 4);
        let l = v["langkah"].as_array().unwrap();
        assert_eq!(l.len(), 5);
        assert_eq!(
            l[0]["rincian"],
            "Belum ditetapkan: satuan sewa, cara jatuh tempo, aturan denda."
        );
        assert_eq!(l[1]["rincian"], "Belum ada kamar sama sekali.");
        assert_eq!(l[2]["rincian"], "Tambahkan kamar lebih dulu.");
        assert_eq!(l[3]["rincian"], "Belum ada rekening aktif.");
        assert_eq!(l[4]["rincian"], Value::Null);
        assert_eq!(l[4]["wajib"], false);
        assert_eq!(
            l.iter()
                .map(|s| s["kunci"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["kebijakan", "kamar", "tarif", "rekening", "penghuni"]
        );
    }

    #[test]
    fn penyiapan_semua_wajib_selesai_dan_tarif_kurang() {
        let r = Ringkasan {
            kebijakan_kurang: Vec::new(),
            kamar: (1..=7).map(|n| (format!("K{n}"), n > 6)).collect(),
            rekening_aktif: 2,
            ada_penghuni: true,
        };
        let v = susun(&r);
        assert_eq!(v["selesai"], false);
        assert_eq!(v["jumlah_selesai"], 3);
        let l = v["langkah"].as_array().unwrap();
        assert_eq!(l[0]["rincian"], Value::Null);
        assert_eq!(l[1]["rincian"], "7 kamar terdaftar.");
        assert_eq!(
            l[2]["rincian"],
            "Belum bertarif: K1, K2, K3, K4, K5, dan 1 lainnya."
        );
        assert_eq!(l[3]["rincian"], "2 rekening aktif.");

        let semua = Ringkasan {
            kebijakan_kurang: Vec::new(),
            kamar: vec![("K1".into(), true)],
            rekening_aktif: 1,
            ada_penghuni: false,
        };
        let v = susun(&semua);
        assert_eq!(v["selesai"], true);
        assert_eq!(v["jumlah_selesai"], 4);
        assert_eq!(v["langkah"][2]["rincian"], "Semua kamar sudah punya tarif.");
    }
}
