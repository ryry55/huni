//! Pembayaran: daftar, pemeriksaan, pembalik, rekap (T20/T21, REV-FIN-01).
//!
//! Uang yang diterima dicatat lewat `POST /tagihan/{id}/pembayaran` (tagihan.rs);
//! modul ini membaca barisnya, memeriksanya, dan menariknya kembali. Satu
//! pembayaran bisa diperiksa beberapa kali: yang berlaku adalah baris
//! verifikasi terakhir, bukan "pernah ada yang menerima".

use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};

use crate::AppState;
use crate::billing::nama_bulan;
use crate::fasilitas::{catat_entitas, galat_bidang, galat_server};
use crate::pengguna::{Pengguna, peran, wewenang};
use crate::tagihan::{BarisTagihan, SQL_TAGIHAN, format_rp, hari_ini, hitung_denda_tagihan, iso};

const METODE: [(&str, &str); 4] = [
    ("tunai", "Tunai"),
    ("transfer", "Transfer bank"),
    ("qris", "QRIS"),
    ("gateway", "Payment gateway"),
];

pub(crate) fn metode_label(metode: Option<&str>) -> String {
    match metode {
        None => "Tidak tercatat".to_string(),
        Some(m) => METODE
            .iter()
            .find(|(k, _)| *k == m)
            .map(|(_, l)| (*l).to_string())
            .unwrap_or_else(|| m.to_string()),
    }
}

fn sumber_label(sumber: &str) -> &str {
    match sumber {
        "gateway_webhook" => "Webhook gateway",
        _ => "Dicatat manual",
    }
}

fn tidak_ditemukan() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Pembayaran tidak ditemukan." })),
    )
}

const SQL_PEMBAYARAN: &str = "\
SELECT p.id, p.tagihan_id, p.jumlah::bigint, p.tanggal_pembayaran::text, p.metode, p.sumber, \
       p.referensi, p.dicatat_oleh, p.diterima_oleh, p.pembalik_id, p.catatan, p.created_at::text, \
       (SELECT name FROM users WHERE id = p.dicatat_oleh) AS pencatat_nama, \
       (SELECT name FROM users WHERE id = p.diterima_oleh) AS penerima_nama, \
       EXISTS (SELECT 1 FROM pembayaran b WHERE b.pembalik_id = p.id) AS sudah_dibalik, \
       t.periode::text AS periode, ka.nomor AS kamar_nomor, ph.nama AS penghuni_nama, \
       (SELECT jsonb_build_object('id', v.id, 'keputusan', v.keputusan, 'catatan', v.catatan, \
            'diverifikasi_oleh', v.diverifikasi_oleh, \
            'diverifikasi_pada', to_char(v.created_at, 'YYYY-MM-DD\"T\"HH24:MI:SS') || '+07:00') \
        FROM verifikasi_pembayaran v WHERE v.pembayaran_id = p.id ORDER BY v.id DESC LIMIT 1) AS verifikasi \
FROM pembayaran p \
LEFT JOIN tagihan t ON t.id = p.tagihan_id \
LEFT JOIN kontrak ko ON ko.id = t.kontrak_id \
LEFT JOIN kamar ka ON ka.id = ko.kamar_id \
LEFT JOIN penghuni ph ON ph.id = ko.penghuni_id \
";

#[derive(sqlx::FromRow)]
struct BarisPembayaran {
    id: i64,
    tagihan_id: i64,
    jumlah: i64,
    tanggal_pembayaran: String,
    metode: Option<String>,
    sumber: String,
    referensi: Option<String>,
    dicatat_oleh: Option<i64>,
    diterima_oleh: Option<i64>,
    pembalik_id: Option<i64>,
    catatan: Option<String>,
    created_at: Option<String>,
    pencatat_nama: Option<String>,
    penerima_nama: Option<String>,
    sudah_dibalik: bool,
    periode: Option<String>,
    kamar_nomor: Option<String>,
    penghuni_nama: Option<String>,
    verifikasi: Option<Value>,
}

/// `muat_pembalik`/`muat_tagihan` = whenLoaded Laravel: kunci `sudah_dibalik`
/// hilang bila relasi tidak dimuat, dan nama penghuni null tanpa tagihan.
fn resource(p: &BarisPembayaran, muat_pembalik: bool, muat_tagihan: bool) -> Value {
    let mut v = json!({
        "id": p.id,
        "tagihan_id": p.tagihan_id,
        "pembalik_id": p.pembalik_id,
        "adalah_pembalik": p.pembalik_id.is_some(),
        "jumlah": p.jumlah,
        "tanggal_pembayaran": p.tanggal_pembayaran,
        "metode": p.metode,
        "metode_label": metode_label(p.metode.as_deref()),
        "sumber": p.sumber,
        "sumber_label": sumber_label(&p.sumber),
        "referensi": p.referensi,
        "dicatat_oleh": p.dicatat_oleh,
        "dicatat_oleh_nama": p.pencatat_nama,
        "diterima_oleh": p.diterima_oleh,
        "diterima_oleh_nama": p.penerima_nama,
        "penghuni_nama": if muat_tagihan { p.penghuni_nama.clone() } else { None },
        "kamar_nomor": if muat_tagihan { p.kamar_nomor.clone() } else { None },
        "tagihan_periode": if muat_tagihan { p.periode.clone() } else { None },
        "verifikasi_terakhir": p.verifikasi,
        "catatan": p.catatan,
        "dicatat_pada": iso(p.created_at.as_deref())
    });
    if muat_pembalik {
        v["sudah_dibalik"] = json!(p.sudah_dibalik);
    }
    v
}

fn tanggal_sah(s: &str) -> bool {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

fn demo_mode() -> bool {
    std::env::var("DEMO_MODE").ok().as_deref() == Some("1")
}

/// Rentang `dari`/`sampai` untuk rekap/tunai-saya: opsional, bawaan bulan ini.
fn rentang(
    q: &HashMap<String, String>,
) -> Result<(NaiveDate, NaiveDate), (StatusCode, Json<Value>)> {
    let hari = hari_ini();
    let baca = |kunci: &str| -> Result<Option<NaiveDate>, (StatusCode, Json<Value>)> {
        let Some(v) = q.get(kunci) else {
            return Ok(None);
        };
        let v = v.trim();
        if v.is_empty() {
            return Ok(None);
        }
        if !tanggal_sah(v) {
            return Err(galat_bidang(
                &format!("{kunci} harus berformat Y-m-d."),
                kunci,
            ));
        }
        Ok(Some(NaiveDate::parse_from_str(v, "%Y-%m-%d").unwrap()))
    };
    let dari = baca("dari")?.unwrap_or_else(|| {
        NaiveDate::from_ymd_opt(hari.year(), hari.month(), 1).expect("awal bulan")
    });
    let sampai = baca("sampai")?.unwrap_or(hari);
    if sampai < dari {
        return Err(galat_bidang(
            &format!("sampai harus tanggal setelah atau sama dengan {dari}."),
            "sampai",
        ));
    }
    Ok((dari, sampai))
}

/// GET /api/pembayaran?dari=&sampai=&per_page= — peran pemilik|pengelola.
pub async fn index(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;

    let wajib = |kunci: &str| -> Result<NaiveDate, (StatusCode, Json<Value>)> {
        let Some(v) = q.get(kunci) else {
            return Err(galat_bidang(&format!("{kunci} wajib diisi."), kunci));
        };
        let v = v.trim();
        if v.is_empty() {
            return Err(galat_bidang(&format!("{kunci} wajib diisi."), kunci));
        }
        if !tanggal_sah(v) {
            return Err(galat_bidang(
                &format!("{kunci} harus berformat Y-m-d."),
                kunci,
            ));
        }
        Ok(NaiveDate::parse_from_str(v, "%Y-%m-%d").unwrap())
    };
    let dari = wajib("dari")?;
    let sampai = wajib("sampai")?;
    if sampai < dari {
        return Err(galat_bidang(
            &format!("sampai harus tanggal setelah atau sama dengan {dari}."),
            "sampai",
        ));
    }

    let per_page = match q
        .get("per_page")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
    {
        None => None,
        Some(v) => {
            let n = v
                .parse::<i64>()
                .map_err(|_| galat_bidang("per_page harus berupa bilangan bulat.", "per_page"))?;
            if n < 1 {
                return Err(galat_bidang("per_page harus setidaknya 1.", "per_page"));
            }
            if n > 200 {
                return Err(galat_bidang(
                    "per_page tidak boleh lebih besar dari 200.",
                    "per_page",
                ));
            }
            Some(n)
        }
    };

    let rows: Vec<BarisPembayaran> = sqlx::query_as(crate::sql_aman(format!(
        "{SQL_PEMBAYARAN} WHERE p.tanggal_pembayaran BETWEEN $1::date AND $2::date \
         ORDER BY p.tanggal_pembayaran DESC, p.id DESC"
    )))
    .bind(dari.to_string())
    .bind(sampai.to_string())
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let mut meta = json!({
        "dari": dari.to_string(), "sampai": sampai.to_string(),
        "metode": METODE.iter().map(|(k, l)| (k.to_string(), *l)).collect::<HashMap<_, _>>()
    });
    let total = rows.len() as i64;
    let rows = match per_page {
        None => rows,
        Some(per_page) => {
            let halaman: i64 = q
                .get("page")
                .and_then(|v| v.trim().parse().ok())
                .filter(|n| *n >= 1)
                .unwrap_or(1);
            meta["per_page"] = json!(per_page);
            meta["halaman"] = json!(halaman);
            meta["halaman_terakhir"] = json!((total + per_page - 1) / per_page);
            meta["total"] = json!(total);
            rows.into_iter()
                .skip(((halaman - 1) * per_page) as usize)
                .take(per_page as usize)
                .collect()
        }
    };

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": rows.iter().map(|p| resource(p, true, true)).collect::<Vec<_>>(),
            "meta": meta
        })),
    ))
}

/// GET /api/pembayaran/penerima — pemilik+pengelola.
pub async fn penerima(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT id, name, peran FROM users WHERE peran IN ('pemilik','pengelola') ORDER BY name",
    )
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": rows.iter().map(|(id, nama, peran)| json!({
                "id": id, "nama": nama, "peran": peran
            })).collect::<Vec<_>>()
        })),
    ))
}

/// GET /api/pembayaran/tunai-saya — rekap tunai milik pemanggil.
pub async fn tunai_saya(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let (dari, sampai) = rentang(&q)?;

    let (jumlah, transaksi, pembalik_jumlah, pembalik_transaksi): (i64, i64, i64, i64) =
        sqlx::query_as(
            "SELECT COALESCE(SUM(jumlah), 0)::bigint, \
                    COUNT(*) FILTER (WHERE pembalik_id IS NULL)::bigint, \
                    COALESCE(SUM(jumlah) FILTER (WHERE pembalik_id IS NOT NULL), 0)::bigint, \
                    COUNT(*) FILTER (WHERE pembalik_id IS NOT NULL)::bigint \
             FROM pembayaran WHERE metode = 'tunai' AND diterima_oleh = $1 \
               AND tanggal_pembayaran BETWEEN $2::date AND $3::date",
        )
        .bind(pengguna.user.id)
        .bind(dari.to_string())
        .bind(sampai.to_string())
        .fetch_one(&state.db)
        .await
        .map_err(galat_server)?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": {
                "dari": dari.to_string(), "sampai": sampai.to_string(),
                "jumlah": jumlah, "transaksi": transaksi,
                "pembalik": { "jumlah": pembalik_jumlah, "transaksi": pembalik_transaksi },
                "catatan": "Uang tunai yang tercatat Anda terima pada rentang ini. Sistem belum mencatat setoran, jadi angka ini belum dikurangi setoran apa pun."
            },
            "meta": {
                "penerima_id": pengguna.user.id,
                "penerima_nama": pengguna.user.name,
                "simulasi": crate::simulasi::aktif(),
                "demo_mode": demo_mode()
            }
        })),
    ))
}

/// GET /api/rekap — pemilik saja (REV-SEC-06).
pub async fn rekap(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let (dari, sampai) = rentang(&q)?;
    let data = susun_rekap(&state, dari, sampai).await?;
    Ok((StatusCode::OK, Json(json!({ "data": data }))))
}

/// (metode, sumber, diterima_oleh, transaksi, transaksi_pembalik, jumlah, jumlah_pembalik)
type BarisRekap = (Option<String>, String, Option<i64>, i64, i64, i64, i64);

pub(crate) async fn susun_rekap(
    state: &AppState,
    dari: NaiveDate,
    sampai: NaiveDate,
) -> Result<Value, (StatusCode, Json<Value>)> {
    // Satu agregat per (metode, sumber, penerima); pembalik dihitung terpisah
    // seperti RekapPendapatan Laravel.
    let baris: Vec<BarisRekap> = sqlx::query_as(
        "SELECT metode, sumber, diterima_oleh, \
                COUNT(*) FILTER (WHERE pembalik_id IS NULL)::bigint, \
                COUNT(*) FILTER (WHERE pembalik_id IS NOT NULL)::bigint, \
                COALESCE(SUM(jumlah), 0)::bigint, \
                COALESCE(SUM(jumlah) FILTER (WHERE pembalik_id IS NOT NULL), 0)::bigint \
         FROM pembayaran WHERE tanggal_pembayaran BETWEEN $1::date AND $2::date \
         GROUP BY metode, sumber, diterima_oleh",
    )
    .bind(dari.to_string())
    .bind(sampai.to_string())
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let total: i64 = baris.iter().map(|r| r.5).sum();
    let jumlah_transaksi: i64 = baris.iter().map(|r| r.3).sum();
    let pembalik_jumlah: i64 = baris.iter().map(|r| r.6).sum();
    let pembalik_transaksi: i64 = baris.iter().map(|r| r.4).sum();

    let mut per_metode = Vec::new();
    for (k, label) in METODE {
        let milik: Vec<_> = baris.iter().filter(|r| r.0.as_deref() == Some(k)).collect();
        per_metode.push(json!({
            "metode": k, "label": label,
            "jumlah": milik.iter().map(|r| r.5).sum::<i64>(),
            "transaksi": milik.iter().map(|r| r.3).sum::<i64>()
        }));
    }
    let per_sumber = [
        ("dicatat_pemilik", "Dicatat manual"),
        ("gateway_webhook", "Webhook gateway"),
    ]
    .iter()
    .map(|(k, label)| {
        let milik: Vec<_> = baris.iter().filter(|r| r.1 == *k).collect();
        json!({
            "sumber": k, "label": label,
            "jumlah": milik.iter().map(|r| r.5).sum::<i64>(),
            "transaksi": milik.iter().map(|r| r.3).sum::<i64>()
        })
    })
    .collect::<Vec<_>>();
    let tanpa = baris.iter().filter(|r| r.0.is_none());
    let tanpa_metode = json!({
        "jumlah": tanpa.clone().map(|r| r.5).sum::<i64>(),
        "transaksi": tanpa.map(|r| r.3).sum::<i64>()
    });

    // Uang tunai per pemegang; nama diambil sekali.
    let tunai: Vec<_> = baris
        .iter()
        .filter(|r| r.0.as_deref() == Some("tunai"))
        .map(|r| (r.2, r.5, r.3))
        .collect();
    let ids: Vec<i64> = tunai.iter().filter_map(|(id, _, _)| *id).collect();
    let nama: HashMap<i64, String> = if ids.is_empty() {
        HashMap::new()
    } else {
        sqlx::query_as::<_, (i64, String)>("SELECT id, name FROM users WHERE id = ANY($1)")
            .bind(&ids)
            .fetch_all(&state.db)
            .await
            .map_err(galat_server)?
            .into_iter()
            .collect()
    };
    let mut per_penerima: HashMap<Option<i64>, (i64, i64)> = HashMap::new();
    for (id, jumlah, transaksi) in tunai {
        let slot = per_penerima.entry(id).or_insert((0, 0));
        slot.0 += jumlah;
        slot.1 += transaksi;
    }
    let mut tunai_di_tangan: Vec<Value> = per_penerima
        .into_iter()
        .map(|(id, (jumlah, transaksi))| {
            let (nama, tampil_id) = match id {
                None => ("Tidak tercatat".to_string(), Value::Null),
                Some(i) => (
                    nama.get(&i)
                        .cloned()
                        .unwrap_or_else(|| "Akun terhapus".into()),
                    json!(i),
                ),
            };
            json!({
                "diterima_oleh": tampil_id, "nama": nama,
                "jumlah": jumlah, "transaksi": transaksi
            })
        })
        .collect();
    tunai_di_tangan.sort_by(|a, b| b["jumlah"].as_i64().cmp(&a["jumlah"].as_i64()));

    // Piutang: denda tagihan terbuka, bukan pendapatan.
    let terbuka: Vec<BarisTagihan> = sqlx::query_as(crate::sql_aman(format!(
        "{SQL_TAGIHAN} WHERE t.status NOT IN ('lunas','dibatalkan') ORDER BY t.id"
    )))
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    let hari = hari_ini();
    let mut denda = 0i64;
    for t in &terbuka {
        denda += hitung_denda_tagihan(&state.db, t, hari).await.denda;
    }
    let piutang = json!({
        "tagihan_terbuka": terbuka.len() as i64,
        "denda_belum_dibayar": denda
    });

    // Hunian: hari-kamar, kedua ujung inklusif.
    let jumlah_kamar: i64 = sqlx::query_scalar("SELECT count(*) FROM kamar")
        .fetch_one(&state.db)
        .await
        .map_err(galat_server)?;
    let hari_rentang = (sampai - dari).num_days() + 1;
    // Hari-kamar unik: kontrak 'dipesan' belum dihuni, dan dua kontrak yang
    // tumpang-tindih di kamar yang sama tidak boleh dihitung dua kali
    // (occupancy tidak mungkin >100%).
    let kontrak: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT kamar_id, tgl_masuk::text, tgl_keluar::text FROM kontrak \
         WHERE status IN ('aktif', 'selesai') \
           AND tgl_masuk <= $1::date AND (tgl_keluar IS NULL OR tgl_keluar >= $2::date)",
    )
    .bind(sampai.to_string())
    .bind(dari.to_string())
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    let mut hari_terisi = HashSet::new();
    for (kamar_id, masuk, keluar) in kontrak {
        let masuk = NaiveDate::parse_from_str(&masuk, "%Y-%m-%d").expect("tanggal valid");
        let keluar =
            keluar.map(|k| NaiveDate::parse_from_str(&k, "%Y-%m-%d").expect("tanggal valid"));
        let mulai = masuk.max(dari);
        let selesai = keluar.map(|k| k.min(sampai)).unwrap_or(sampai);
        let mut hari = mulai;
        while hari <= selesai {
            hari_terisi.insert((kamar_id, hari));
            hari = hari + chrono::Days::new(1);
        }
    }
    let terisi = hari_terisi.len() as i64;
    let tersedia = jumlah_kamar * hari_rentang;
    let occupancy = if tersedia > 0 {
        json!(((terisi as f64 / tersedia as f64 * 1000.0).round() / 10.0))
    } else {
        Value::Null
    };
    let hunian = json!({
        "jumlah_kamar": jumlah_kamar,
        "hari": hari_rentang,
        "hari_tersedia": tersedia,
        "hari_terisi": terisi,
        "occupancy_rate": occupancy
    });

    Ok(json!({
        "dari": dari.to_string(),
        "sampai": sampai.to_string(),
        "total": total,
        "jumlah_transaksi": jumlah_transaksi,
        "pembalik": { "jumlah": pembalik_jumlah, "transaksi": pembalik_transaksi },
        "per_metode": per_metode,
        "per_sumber": per_sumber,
        "tanpa_metode": tanpa_metode,
        "tunai_di_tangan": tunai_di_tangan,
        "piutang": piutang,
        "hunian": hunian,
        "simulasi": crate::simulasi::aktif(),
        "demo_mode": demo_mode()
    }))
}

/// POST /api/pembayaran/{id}/verifikasi — wewenang verifikasi_pembayaran.
pub async fn verifikasi(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "verifikasi_pembayaran").await?;

    let row: Option<BarisPembayaran> =
        sqlx::query_as(crate::sql_aman(format!("{SQL_PEMBAYARAN} WHERE p.id = $1")))
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    let Some(row) = row else {
        return Err(tidak_ditemukan());
    };

    let keputusan = bodi["keputusan"].as_str().unwrap_or("").trim().to_string();
    if keputusan.is_empty() {
        return Err(galat_bidang(
            "Keputusan verifikasi wajib dipilih.",
            "keputusan",
        ));
    }
    if !["terima", "tolak"].contains(&keputusan.as_str()) {
        return Err(galat_bidang(
            "Keputusan verifikasi harus \"terima\" atau \"tolak\".",
            "keputusan",
        ));
    }
    let catatan_mentah = match bodi.get("catatan") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err(galat_bidang("catatan harus berupa teks.", "catatan")),
    };
    let catatan = catatan_mentah
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());
    if catatan.as_deref().is_some_and(|c| c.chars().count() > 255) {
        return Err(galat_bidang(
            "Catatan terlalu panjang (maksimal 255 karakter).",
            "catatan",
        ));
    }
    if keputusan == "tolak" && catatan.is_none() {
        let pesan = "Penolakan pembayaran harus menyebutkan alasannya, supaya yang mencatatnya tahu apa yang perlu diperbaiki dan tidak mencatat ulang baris yang sama.";
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "message": pesan,
                "errors": { "catatan": [pesan] }
            })),
        ));
    }

    // REV-FIN-03: pengelola tidak boleh memeriksa catatannya sendiri.
    if pengguna.user.peran == "pengelola" && row.dicatat_oleh == Some(pengguna.user.id) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "message": "Anda tidak bisa memeriksa pembayaran yang Anda catat sendiri. Minta pemilik atau pengelola lain yang memeriksanya.",
                "kode": "verifikasi_catatan_sendiri"
            })),
        ));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let (jumlah, metode): (i64, Option<String>) =
        sqlx::query_as("SELECT jumlah::bigint, metode FROM pembayaran WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(galat_server)?;
    let sebelum: Option<String> = sqlx::query_scalar(
        "SELECT keputusan FROM verifikasi_pembayaran WHERE pembayaran_id = $1 \
         ORDER BY id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(galat_server)?;

    let (verifikasi_id,): (i64,) = sqlx::query_as(
        "INSERT INTO verifikasi_pembayaran (pembayaran_id, diverifikasi_oleh, keputusan, catatan, created_at) \
         VALUES ($1, $2, $3, $4, now() AT TIME ZONE 'Asia/Jakarta') RETURNING id",
    )
    .bind(id)
    .bind(pengguna.user.id)
    .bind(&keputusan)
    .bind(&catatan)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    catat_entitas(
        &mut tx,
        &pengguna,
        "pembayaran.verifikasi",
        "pembayaran",
        id,
        Some(json!({ "verifikasi": sebelum })),
        &json!({
            "verifikasi": keputusan, "catatan": catatan,
            "jumlah": jumlah, "metode": metode
        }),
    )
    .await?;

    // Notifikasi in-app: pengurus lain + pencatat (kecuali pelaku).
    let penerima: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM users WHERE peran IN ('pemilik','pengelola') AND id <> $1 \
         UNION SELECT $2::bigint WHERE $2::bigint IS NOT NULL AND $2 <> $1",
    )
    .bind(pengguna.user.id)
    .bind(row.dicatat_oleh)
    .fetch_all(&mut *tx)
    .await
    .map_err(galat_server)?;
    let mut unik = HashSet::new();
    let pesan_ringkas = match row
        .periode
        .as_deref()
        .and_then(|p| NaiveDate::parse_from_str(p, "%Y-%m-%d").ok())
    {
        Some(p) => format!(
            "pembayaran Rp {} untuk tagihan {} {}",
            angka(jumlah),
            nama_bulan(p.month()),
            p.year()
        ),
        None => format!("pembayaran Rp {}", angka(jumlah)),
    };
    let judul = if keputusan == "terima" {
        "Pembayaran diterima"
    } else {
        "Pembayaran ditolak saat pemeriksaan"
    };
    let pesan = format!(
        "{} memeriksa {}: {}.",
        pengguna.user.name,
        pesan_ringkas,
        if keputusan == "terima" {
            "diterima"
        } else {
            "ditolak"
        }
    );
    for uid in penerima {
        if unik.insert(uid) {
            crate::notifikasi::kirim_in_app(
                &mut tx,
                uid,
                "pembayaran.diverifikasi",
                judul,
                &pesan,
                Some("/pemilik/rekap"),
            )
            .await
            .map_err(galat_server)?;
        }
    }

    tx.commit().await.map_err(galat_server)?;

    let sesudah: BarisPembayaran =
        sqlx::query_as(crate::sql_aman(format!("{SQL_PEMBAYARAN} WHERE p.id = $1")))
            .bind(id)
            .fetch_one(&state.db)
            .await
            .map_err(galat_server)?;
    let waktu: Option<String> =
        sqlx::query_scalar("SELECT created_at::text FROM verifikasi_pembayaran WHERE id = $1")
            .bind(verifikasi_id)
            .fetch_one(&state.db)
            .await
            .map_err(galat_server)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": {
                "verifikasi": {
                    "id": verifikasi_id,
                    "keputusan": keputusan,
                    "catatan": catatan,
                    "diverifikasi_pada": iso(waktu.as_deref())
                },
                "pembayaran": resource(&sesudah, false, true)
            }
        })),
    ))
}

/// POST /api/pembayaran/{id}/pembalik — baris negatif + status tagihan turun.
pub async fn pembalik(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "verifikasi_pembayaran").await?;

    // Route model binding Laravel berjalan sebelum validasi: 404 dulu.
    let ada: Option<i64> = sqlx::query_scalar("SELECT id FROM pembayaran WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    if ada.is_none() {
        return Err(tidak_ditemukan());
    }

    let alasan = match bodi.get("alasan") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(_) => return Err(galat_bidang("alasan harus berupa teks.", "alasan")),
    };
    if alasan.is_empty() {
        return Err(galat_bidang("alasan wajib diisi.", "alasan"));
    }
    if alasan.chars().count() > 255 {
        return Err(galat_bidang(
            "alasan tidak boleh lebih dari 255 karakter.",
            "alasan",
        ));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let (tagihan_id, jumlah, metode, referensi, diterima_oleh): (
        i64,
        i64,
        Option<String>,
        Option<String>,
        Option<i64>,
    ) = sqlx::query_as(
        "SELECT tagihan_id, jumlah::bigint, metode, referensi, diterima_oleh \
         FROM pembayaran WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    let baris_pembalik: Option<i64> =
        sqlx::query_scalar("SELECT id FROM pembayaran WHERE pembalik_id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(galat_server)?;
    // Baris asal dicek lebih dulu: pembalik tidak bisa dibalik lagi.
    let asal_adalah_pembalik: bool =
        sqlx::query_scalar("SELECT pembalik_id IS NOT NULL FROM pembayaran WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(galat_server)?;
    if asal_adalah_pembalik {
        let pesan = "Baris ini adalah pembalik, bukan pembayaran. Pembalik tidak bisa dibalik lagi; catat pembayaran baru bila uangnya memang diterima.";
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": pesan, "errors": { "alasan": [pesan] } })),
        ));
    }
    if baris_pembalik.is_some() {
        let pesan = format!(
            "Pembayaran {} sudah dibalik sebelumnya. Satu pembayaran hanya bisa dibalik sekali.",
            format_rp(jumlah)
        );
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": pesan, "errors": { "alasan": [pesan] } })),
        ));
    }

    let (status_sebelum,): (String,) =
        sqlx::query_as("SELECT status FROM tagihan WHERE id = $1 FOR UPDATE")
            .bind(tagihan_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(galat_server)?;
    // SUM setelah lock: snapshot di dalam SELECT ... FOR UPDATE diambil
    // sebelum lock menunggu, jadi audit bisa mencatat total basi.
    let dibayar_sebelum: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(jumlah), 0)::bigint FROM pembayaran WHERE tagihan_id = $1",
    )
    .bind(tagihan_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    let (pembalik_id_baru,): (i64,) = sqlx::query_as(
        "INSERT INTO pembayaran (tagihan_id, jumlah, metode, sumber, referensi, dicatat_oleh, \
                diterima_oleh, tanggal_pembayaran, catatan, pembalik_id, created_at) \
         VALUES ($1, $2, $3, 'dicatat_pemilik', $4, $5, $6, $7::date, $8, $9, \
                 now() AT TIME ZONE 'Asia/Jakarta') RETURNING id",
    )
    .bind(tagihan_id)
    .bind(-jumlah)
    .bind(&metode)
    .bind(&referensi)
    .bind(pengguna.user.id)
    .bind(diterima_oleh)
    .bind(hari_ini().to_string())
    .bind(&alasan)
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    let dibayar_sesudah: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(jumlah), 0)::bigint FROM pembayaran WHERE tagihan_id = $1",
    )
    .bind(tagihan_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;
    let status_sesudah = match status_sebelum.as_str() {
        "dibatalkan" => "dibatalkan",
        _ if dibayar_sesudah <= 0 => "belum_bayar",
        _ => "sebagian",
    };
    sqlx::query(
        "UPDATE tagihan SET status = $1, total_final = NULL, updated_at = now() WHERE id = $2",
    )
    .bind(status_sesudah)
    .bind(tagihan_id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    catat_entitas(
        &mut tx,
        &pengguna,
        "pembayaran.balik",
        "pembayaran",
        pembalik_id_baru,
        Some(json!({
            "pembayaran_id": id, "jumlah": jumlah,
            "status_tagihan": status_sebelum, "dibayar": dibayar_sebelum
        })),
        &json!({
            "status_tagihan": status_sesudah, "dibayar": dibayar_sesudah,
            "pembalik_id": id, "jumlah": -jumlah, "alasan": alasan
        }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    let baris: BarisPembayaran =
        sqlx::query_as(crate::sql_aman(format!("{SQL_PEMBAYARAN} WHERE p.id = $1")))
            .bind(pembalik_id_baru)
            .fetch_one(&state.db)
            .await
            .map_err(galat_server)?;
    let asal: BarisPembayaran =
        sqlx::query_as(crate::sql_aman(format!("{SQL_PEMBAYARAN} WHERE p.id = $1")))
            .bind(id)
            .fetch_one(&state.db)
            .await
            .map_err(galat_server)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": {
                "pembalik": resource(&baris, false, false),
                "pembayaran": resource(&asal, true, true),
                "status_tagihan": status_sesudah
            }
        })),
    ))
}

fn angka(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().rev().collect::<Vec<_>>().into_iter().enumerate() {
        if i % 3 == 0 && i != 0 {
            out.insert(0, '.');
        }
        out.insert(0, c);
    }
    if n < 0 { format!("-{out}") } else { out }
}
