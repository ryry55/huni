//! Tunggakan per kelompok umur (R-04) + ekspor CSV (T21/O-6).
//!
//! Denda memakai `hitung_denda_tagihan` yang sama dengan endpoint denda dan
//! rekap - satu penghitung, bukan salinan. CSV mengikuti byte fputcsv PHP:
//! BOM UTF-8, pemisah `;`, escape `\`, dan netralisasi formula Excel.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{Datelike, FixedOffset, NaiveDate};
use serde_json::{Value, json};

use crate::AppState;
use crate::fasilitas::{galat_bidang, galat_server};
use crate::pembayaran::{metode_label, susun_rekap};
use crate::pengguna::{Pengguna, peran};
use crate::tagihan::{BarisTagihan, SQL_TAGIHAN, hitung_denda_tagihan};

const KELOMPOK: [(&str, &str, &str); 4] = [
    (
        "belum_jatuh_tempo",
        "Belum jatuh tempo",
        "Belum waktunya bayar",
    ),
    ("0_30", "0-30 hari", "Baru terlambat, cukup diingatkan"),
    ("31_60", "31-60 hari", "Perlu ditagih langsung"),
    (
        "lebih_60",
        "Lebih dari 60 hari",
        "Perlu keputusan: tegur atau akhiri kontrak",
    ),
];

fn kelompok(hari_terlambat: i64) -> &'static str {
    if hari_terlambat < 0 {
        "belum_jatuh_tempo"
    } else if hari_terlambat <= 30 {
        "0_30"
    } else if hari_terlambat <= 60 {
        "31_60"
    } else {
        "lebih_60"
    }
}

fn hari_ini_wib() -> NaiveDate {
    chrono::Utc::now()
        .with_timezone(&FixedOffset::east_opt(7 * 3600).expect("offset WIB tetap"))
        .date_naive()
}

fn demo_mode() -> bool {
    std::env::var("DEMO_MODE").ok().as_deref() == Some("1")
}

fn tidak_sah_tanggal(kunci: &str) -> (StatusCode, Json<Value>) {
    galat_bidang(&format!("{kunci} harus berformat Y-m-d."), kunci)
}

async fn susun(state: &AppState) -> Result<Value, (StatusCode, Json<Value>)> {
    let hari = hari_ini_wib();
    let rows: Vec<BarisTagihan> = sqlx::query_as(crate::sql_aman(format!(
        "{SQL_TAGIHAN} WHERE t.status NOT IN ('lunas','dibatalkan') \
         ORDER BY t.jatuh_tempo, t.id"
    )))
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    // Wadah lengkap: kelompok kosong tetap muncul (kabar baik, bukan hilang).
    let mut kelompok_isi: Vec<Value> = KELOMPOK
        .iter()
        .map(|(kunci, label, keterangan)| {
            let mut v = json!({
                "kunci": kunci, "label": label, "keterangan": keterangan,
                "jumlah": 0, "total_pokok": 0, "total_denda": 0, "total": 0,
                "tagihan": []
            });
            let _ = &mut v;
            v
        })
        .collect();
    let mut ringkasan = (0i64, 0i64, 0i64, 0i64);

    for r in &rows {
        let h = hitung_denda_tagihan(&state.db, r, hari).await;
        let kunci = kelompok(h.hari_terlambat);
        let idx = KELOMPOK
            .iter()
            .position(|(k, _, _)| *k == kunci)
            .expect("kunci kelompok dikenal");
        let total = r.pokok + h.denda;
        let baris = json!({
            "id": r.id,
            "penghuni": r.penghuni_nama,
            "kamar": r.kamar_nomor,
            "periode": r.periode,
            "jatuh_tempo": r.jatuh_tempo,
            "pokok": r.pokok,
            "denda": h.denda,
            "total": total,
            "hari_terlambat": h.hari_terlambat,
            "hari_denda": h.hari_denda,
            "status": r.status
        });
        let g = &mut kelompok_isi[idx];
        g["jumlah"] = json!(g["jumlah"].as_i64().unwrap() + 1);
        g["total_pokok"] = json!(g["total_pokok"].as_i64().unwrap() + r.pokok);
        g["total_denda"] = json!(g["total_denda"].as_i64().unwrap() + h.denda);
        g["total"] = json!(g["total"].as_i64().unwrap() + total);
        g["tagihan"].as_array_mut().unwrap().push(baris);

        ringkasan.0 += 1;
        ringkasan.1 += r.pokok;
        ringkasan.2 += h.denda;
        ringkasan.3 += total;
    }

    Ok(json!({
        "tanggal_acuan": hari.to_string(),
        "simulasi": false,
        "demo_mode": demo_mode(),
        "kelompok": kelompok_isi,
        "ringkasan": {
            "jumlah": ringkasan.0, "total_pokok": ringkasan.1,
            "total_denda": ringkasan.2, "total": ringkasan.3
        }
    }))
}

/// GET /api/tunggakan — pemilik|pengelola, tanpa parameter.
pub async fn index(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    Ok((
        StatusCode::OK,
        Json(json!({ "data": susun(&state).await? })),
    ))
}

// --- CSV writer (paritas fputcsv) -----------------------------------------

/// Angka yang dikirim sebagai teks tetap angka (tidak dikutip).
fn numerik(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    if b.first() == Some(&b'-') {
        i = 1;
    }
    let mulai = i;
    let mut ada_titik = false;
    while i < b.len() {
        if b[i] == b'.' && !ada_titik {
            ada_titik = true;
        } else if !b[i].is_ascii_digit() {
            return false;
        }
        i += 1;
    }
    i > mulai
}

fn sel(teks: Option<String>) -> String {
    let Some(teks) = teks else {
        return String::new();
    };
    if numerik(&teks) {
        return teks;
    }
    let teks = match teks.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r') => format!("'{teks}"),
        _ => teks,
    };
    let perlu_kutip = teks.contains([';', '"', '\\', '\n', '\r', '\t'])
        || teks.starts_with(' ')
        || teks.ends_with(' ');
    if perlu_kutip {
        format!("\"{}\"", teks.replace('"', "\"\""))
    } else {
        teks
    }
}

fn baris(nilai: &[Option<String>]) -> String {
    let mut out = nilai
        .iter()
        .map(|v| sel(v.clone()))
        .collect::<Vec<_>>()
        .join(";");
    out.push('\n');
    out
}

fn unduh(nama: &str, rows: Vec<Vec<Option<String>>>) -> Response {
    let mut isi = vec![0xEF, 0xBB, 0xBF];
    for r in rows {
        isi.extend_from_slice(baris(&r).as_bytes());
    }
    let mut hm = HeaderMap::new();
    hm.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=UTF-8"),
    );
    hm.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{nama}\"")).expect("nama berkas"),
    );
    hm.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, max-age=0"),
    );
    (StatusCode::OK, hm, isi).into_response()
}

/// (tanggal, penghuni, kamar, periode, metode, sumber, jumlah, penerima,
/// pencatat, referensi, pembalik, catatan, keputusan)
type BarisEksporPembayaran = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
    Option<String>,
    Option<String>,
);

/// (tanggal, penghuni, kamar, periode, metode, sumber, jumlah, penerima,
/// pencatat, referensi, pembalik, catatan)
type BarisEksporRekap = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
    Option<String>,
);

fn teks(s: impl Into<String>) -> Option<String> {
    Some(s.into())
}

fn angka(n: i64) -> Option<String> {
    Some(n.to_string())
}

fn rentang_opsional(
    q: &HashMap<String, String>,
) -> Result<(NaiveDate, NaiveDate), (StatusCode, Json<Value>)> {
    let hari = hari_ini_wib();
    let baca = |kunci: &str| -> Result<Option<NaiveDate>, (StatusCode, Json<Value>)> {
        let Some(v) = q.get(kunci) else {
            return Ok(None);
        };
        let v = v.trim();
        if v.is_empty() {
            return Ok(None);
        }
        NaiveDate::parse_from_str(v, "%Y-%m-%d")
            .map(Some)
            .map_err(|_| tidak_sah_tanggal(kunci))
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

fn rentang_wajib(
    q: &HashMap<String, String>,
) -> Result<(NaiveDate, NaiveDate), (StatusCode, Json<Value>)> {
    let wajib = |kunci: &str| -> Result<NaiveDate, (StatusCode, Json<Value>)> {
        let Some(v) = q.get(kunci) else {
            return Err(galat_bidang(&format!("{kunci} wajib diisi."), kunci));
        };
        let v = v.trim();
        if v.is_empty() {
            return Err(galat_bidang(&format!("{kunci} wajib diisi."), kunci));
        }
        NaiveDate::parse_from_str(v, "%Y-%m-%d").map_err(|_| tidak_sah_tanggal(kunci))
    };
    let dari = wajib("dari")?;
    let sampai = wajib("sampai")?;
    if sampai < dari {
        return Err(galat_bidang(
            &format!("sampai harus tanggal setelah atau sama dengan {dari}."),
            "sampai",
        ));
    }
    Ok((dari, sampai))
}

/// GET /api/ekspor/tunggakan — pemilik|pengelola, tabel bersih 10 kolom.
pub async fn ekspor_tunggakan(
    State(state): State<AppState>,
    pengguna: Pengguna,
) -> Result<Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let data = susun(&state).await?;
    let mut rows = vec![vec![
        teks("Kelompok"),
        teks("Penghuni"),
        teks("Kamar"),
        teks("Periode"),
        teks("Jatuh tempo"),
        teks("Pokok (Rp)"),
        teks("Denda (Rp)"),
        teks("Total (Rp)"),
        teks("Hari terlambat"),
        teks("Status"),
    ]];
    for g in data["kelompok"].as_array().expect("kelompok") {
        let label = g["label"].as_str().unwrap_or_default();
        for t in g["tagihan"].as_array().expect("tagihan") {
            rows.push(vec![
                teks(label),
                t["penghuni"].as_str().map(str::to_string),
                t["kamar"].as_str().map(str::to_string),
                t["periode"].as_str().map(str::to_string),
                t["jatuh_tempo"].as_str().map(str::to_string),
                angka(t["pokok"].as_i64().unwrap_or(0)),
                angka(t["denda"].as_i64().unwrap_or(0)),
                angka(t["total"].as_i64().unwrap_or(0)),
                angka(t["hari_terlambat"].as_i64().unwrap_or(0)),
                t["status"].as_str().map(str::to_string),
            ]);
        }
    }
    let nama = format!(
        "tunggakan-{}.csv",
        data["tanggal_acuan"].as_str().unwrap_or_default()
    );
    Ok(unduh(&nama, rows))
}

/// GET /api/ekspor/pembayaran — pemilik|pengelola, rentang wajib, 13 kolom.
pub async fn ekspor_pembayaran(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    pengguna: Pengguna,
) -> Result<Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let (dari, sampai) = rentang_wajib(&q)?;

    let rows_db: Vec<BarisEksporPembayaran> = sqlx::query_as(
        "SELECT p.tanggal_pembayaran::text, ph.nama, ka.nomor, t.periode::text, p.metode, p.sumber, \
                p.jumlah::bigint, penerima.name, pencatat.name, p.referensi, \
                (p.pembalik_id IS NOT NULL), p.catatan, \
                (SELECT keputusan FROM verifikasi_pembayaran v WHERE v.pembayaran_id = p.id \
                 ORDER BY v.id DESC LIMIT 1) \
         FROM pembayaran p \
         LEFT JOIN tagihan t ON t.id = p.tagihan_id \
         LEFT JOIN kontrak ko ON ko.id = t.kontrak_id \
         LEFT JOIN kamar ka ON ka.id = ko.kamar_id \
         LEFT JOIN penghuni ph ON ph.id = ko.penghuni_id \
         LEFT JOIN users penerima ON penerima.id = p.diterima_oleh \
         LEFT JOIN users pencatat ON pencatat.id = p.dicatat_oleh \
         WHERE p.tanggal_pembayaran BETWEEN $1::date AND $2::date \
         ORDER BY p.tanggal_pembayaran, p.id",
    )
    .bind(dari.to_string())
    .bind(sampai.to_string())
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let mut rows = vec![vec![
        teks("Tanggal"),
        teks("Penghuni"),
        teks("Kamar"),
        teks("Periode"),
        teks("Metode"),
        teks("Sumber"),
        teks("Jumlah (Rp)"),
        teks("Diterima oleh"),
        teks("Dicatat oleh"),
        teks("Pemeriksaan"),
        teks("Ditarik kembali"),
        teks("Referensi"),
        teks("Catatan"),
    ]];
    for (
        tanggal,
        penghuni,
        kamar,
        periode,
        metode,
        sumber,
        jumlah,
        penerima,
        pencatat,
        referensi,
        ditarik,
        catatan,
        keputusan,
    ) in rows_db
    {
        rows.push(vec![
            teks(tanggal),
            penghuni,
            kamar,
            periode,
            Some(metode_label(metode.as_deref()).replace("Tidak tercatat", "Tanpa metode")),
            teks(sumber),
            angka(jumlah),
            penerima,
            pencatat,
            Some(keputusan.unwrap_or_else(|| "belum diperiksa".into())),
            teks(if ditarik { "ya" } else { "tidak" }),
            referensi,
            catatan,
        ]);
    }
    Ok(unduh(
        &format!("pembayaran-{dari}-sampai-{sampai}.csv"),
        rows,
    ))
}

/// GET /api/ekspor/rekap — pemilik saja; dua tabel dalam satu berkas.
pub async fn ekspor_rekap(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    pengguna: Pengguna,
) -> Result<Response, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;
    let (dari, sampai) = rentang_opsional(&q)?;
    let r = susun_rekap(&state, dari, sampai).await?;

    let mut rows = vec![
        vec![teks("Rekap pendapatan")],
        vec![teks("Dari"), teks(dari.to_string())],
        vec![teks("Sampai"), teks(sampai.to_string())],
        vec![
            teks("Total diterima (Rp)"),
            angka(r["total"].as_i64().unwrap_or(0)),
        ],
        vec![
            teks("Jumlah transaksi"),
            angka(r["jumlah_transaksi"].as_i64().unwrap_or(0)),
        ],
        vec![
            teks("Ditarik kembali (Rp)"),
            angka(r["pembalik"]["jumlah"].as_i64().unwrap_or(0)),
        ],
        vec![
            teks("Denda belum dibayar - piutang, bukan pendapatan (Rp)"),
            angka(r["piutang"]["denda_belum_dibayar"].as_i64().unwrap_or(0)),
        ],
        vec![],
        vec![teks("Per metode"), teks("Jumlah (Rp)"), teks("Transaksi")],
    ];
    for m in r["per_metode"].as_array().expect("per metode") {
        rows.push(vec![
            m["label"].as_str().map(str::to_string),
            angka(m["jumlah"].as_i64().unwrap_or(0)),
            angka(m["transaksi"].as_i64().unwrap_or(0)),
        ]);
    }
    if r["tanpa_metode"]["transaksi"].as_i64().unwrap_or(0) > 0 {
        rows.push(vec![
            teks("Tanpa metode"),
            angka(r["tanpa_metode"]["jumlah"].as_i64().unwrap_or(0)),
            angka(r["tanpa_metode"]["transaksi"].as_i64().unwrap_or(0)),
        ]);
    }
    rows.push(vec![]);
    if let Some(tunai) = r["tunai_di_tangan"].as_array()
        && !tunai.is_empty()
    {
        rows.push(vec![
            teks("Uang tunai di tangan"),
            teks("Jumlah (Rp)"),
            teks("Transaksi"),
        ]);
        for t in tunai {
            rows.push(vec![
                t["nama"].as_str().map(str::to_string),
                angka(t["jumlah"].as_i64().unwrap_or(0)),
                angka(t["transaksi"].as_i64().unwrap_or(0)),
            ]);
        }
        rows.push(vec![]);
    }

    rows.push(vec![teks("Daftar transaksi")]);
    rows.push(vec![
        teks("Tanggal"),
        teks("Penghuni"),
        teks("Kamar"),
        teks("Periode"),
        teks("Metode"),
        teks("Sumber"),
        teks("Jumlah (Rp)"),
        teks("Diterima oleh"),
        teks("Dicatat oleh"),
        teks("Referensi"),
        teks("Ditarik kembali"),
        teks("Catatan"),
    ]);
    let transaksi: Vec<BarisEksporRekap> = sqlx::query_as(
        "SELECT p.tanggal_pembayaran::text, ph.nama, ka.nomor, t.periode::text, p.metode, p.sumber, \
                p.jumlah::bigint, penerima.name, pencatat.name, p.referensi, \
                (p.pembalik_id IS NOT NULL), p.catatan \
         FROM pembayaran p \
         LEFT JOIN tagihan t ON t.id = p.tagihan_id \
         LEFT JOIN kontrak ko ON ko.id = t.kontrak_id \
         LEFT JOIN kamar ka ON ka.id = ko.kamar_id \
         LEFT JOIN penghuni ph ON ph.id = ko.penghuni_id \
         LEFT JOIN users penerima ON penerima.id = p.diterima_oleh \
         LEFT JOIN users pencatat ON pencatat.id = p.dicatat_oleh \
         WHERE p.tanggal_pembayaran BETWEEN $1::date AND $2::date \
         ORDER BY p.tanggal_pembayaran, p.id",
    )
    .bind(dari.to_string())
    .bind(sampai.to_string())
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;
    for (
        tanggal,
        penghuni,
        kamar,
        periode,
        metode,
        sumber,
        jumlah,
        penerima,
        pencatat,
        referensi,
        ditarik,
        catatan,
    ) in transaksi
    {
        rows.push(vec![
            teks(tanggal),
            penghuni,
            kamar,
            periode,
            Some(metode_label(metode.as_deref()).replace("Tidak tercatat", "Tanpa metode")),
            teks(sumber),
            angka(jumlah),
            penerima,
            pencatat,
            referensi,
            teks(if ditarik { "ya" } else { "tidak" }),
            catatan,
        ]);
    }

    Ok(unduh(&format!("rekap-{dari}-sampai-{sampai}.csv"), rows))
}

/// Dipakai tes unit: hari ini tidak boleh memengaruhi kelompok umur.
#[cfg(test)]
mod tes {
    use super::*;

    #[test]
    fn batas_kelompok_umur() {
        assert_eq!(kelompok(-1), "belum_jatuh_tempo");
        assert_eq!(kelompok(0), "0_30");
        assert_eq!(kelompok(30), "0_30");
        assert_eq!(kelompok(31), "31_60");
        assert_eq!(kelompok(60), "31_60");
        assert_eq!(kelompok(61), "lebih_60");
    }

    #[test]
    fn sel_csv_paritas_fputcsv() {
        assert_eq!(sel(None), "");
        assert_eq!(sel(teks("Budi")), "Budi");
        assert_eq!(sel(teks("-500000")), "-500000");
        assert_eq!(sel(teks("a;b")), "\"a;b\"");
        assert_eq!(sel(teks("x\"y")), "\"x\"\"y\"");
        assert_eq!(sel(teks("back\\slash")), "\"back\\slash\"");
        assert_eq!(sel(teks(" spaced ")), "\" spaced \"");
        assert_eq!(sel(teks("=HYPERLINK(1)")), "'=HYPERLINK(1)");
        assert_eq!(baris(&[teks("a"), angka(1)]), "a;1\n");
    }
}
