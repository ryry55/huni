//! Tagihan prorata — TagihanController parity (R-01, R-02, REV-FIN-02, REV-FIN-07).
//!
//! R-06 lapis 2: `pokok`, `tarif_terpakai`, dan `kebijakan_terpakai` dibekukan
//! saat terbit. Denda satu-satunya angka yang dihitung ulang tiap dibaca —
//! bentuknya dibaca dari dokumen beku, bukan kebijakan terkini, supaya
//! menaikkan denda bulan depan tidak mengubah denda bulan lalu.

use axum::Json;
use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};

use crate::AppState;
use crate::billing::{
    self, DendaTerpilih, hitung_denda_menurut, hitung_sewa, nama_bulan, plafon_denda, pola,
    selisih_hari, tanggal_jatuh_tempo_menurut,
};
use crate::fasilitas::{catat_entitas, catat_entitas_aktor, galat_bidang, galat_server};
use crate::kebijakan::{
    DENDA_NOMINAL_TETAP, DENDA_PERSEN_BULANAN, DENDA_PERSEN_HARIAN, DENDA_TANPA_DENDA, TIPE_DENDA,
    TIPE_JATUH_TEMPO, TIPE_POLA_TAGIHAN, TIPE_SATUAN_SEWA, TIPE_TANGGAL_TERBIT,
};
use crate::pengguna::{Pengguna, peran, wewenang};

const STATUS_LUNAS: &str = "lunas";
const STATUS_DIBATALKAN: &str = "dibatalkan";
const STATUS_SEBAGIAN: &str = "sebagian";
const STATUS_BELUM_BAYAR: &str = "belum_bayar";

/// Satu query: tagihan + kontrak.kamar.penghuni + total pembayaran + nama
/// pelaku (pembatal/pemaaf). R-07 isolasi lewat WHERE, bukan setelah diambil.
pub(crate) const SQL_TAGIHAN: &str = "\
SELECT t.id, t.kontrak_id, t.periode::text, t.pokok::bigint, t.jatuh_tempo::text, t.status, \
       t.terbit_pada::text, t.total_final::text, \
       t.denda_dimaafkan::bigint, t.alasan_maaf_denda, t.denda_dimaafkan_pada::text, \
       t.denda_dimaafkan_oleh, t.alasan_batal, t.dibatalkan_pada::text, t.dibatalkan_oleh, \
       t.tarif_terpakai::text, t.kebijakan_terpakai::text, \
       t.tarif_denda_persen::text, t.plafon_persen::text, t.masa_tenggang::int, \
       ko.id AS kontrak, ka.id AS kamar_id, ka.nomor AS kamar_nomor, \
       p.id AS penghuni_id, p.nama AS penghuni_nama, p.no_hp AS penghuni_no_hp, \
       COALESCE((SELECT SUM(jumlah) FROM pembayaran pm WHERE pm.tagihan_id = t.id), 0)::bigint AS total_dibayar, \
       (SELECT name FROM users WHERE id = t.dibatalkan_oleh) AS dibatalkan_oleh_nama, \
       (SELECT name FROM users WHERE id = t.denda_dimaafkan_oleh) AS denda_dimaafkan_oleh_nama \
FROM tagihan t \
JOIN kontrak ko ON ko.id = t.kontrak_id \
LEFT JOIN kamar ka ON ka.id = ko.kamar_id \
LEFT JOIN penghuni p ON p.id = ko.penghuni_id \
";

/// Semua kolom TagihanResource yang bukan relasi berat; rincian dan pembayaran
/// diambil terpisah (index tidak memuat pembayaran — whenLoaded).
#[derive(sqlx::FromRow, Clone)]
pub(crate) struct BarisTagihan {
    pub(crate) id: i64,
    kontrak_id: i64,
    pub(crate) periode: String,
    pub(crate) pokok: i64,
    pub(crate) jatuh_tempo: String,
    pub(crate) status: String,
    terbit_pada: Option<String>,
    pub(crate) total_final: Option<String>,
    denda_dimaafkan: i64,
    alasan_maaf_denda: Option<String>,
    denda_dimaafkan_pada: Option<String>,
    alasan_batal: Option<String>,
    dibatalkan_pada: Option<String>,
    tarif_terpakai: Option<String>,
    kebijakan_terpakai: Option<String>,
    tarif_denda_persen: Option<String>,
    plafon_persen: Option<String>,
    masa_tenggang: Option<i32>,
    kontrak: i64,
    kamar_id: Option<i64>,
    pub(crate) kamar_nomor: Option<String>,
    penghuni_id: Option<i64>,
    pub(crate) penghuni_nama: Option<String>,
    pub(crate) penghuni_no_hp: Option<String>,
    pub(crate) total_dibayar: i64,
    dibatalkan_oleh_nama: Option<String>,
    denda_dimaafkan_oleh_nama: Option<String>,
}

/// Baris kebijakan yang berlaku — hanya kolom yang dipakai penerbitan.
type BarisKebijakan = (
    i64,            // id
    Option<i64>,    // kamar_id
    String,         // nilai
    Option<String>, // persen
    Option<String>, // plafon_persen
    Option<i32>,    // masa_tenggang
    Option<i64>,    // nominal
    Option<i32>,    // tanggal
    String,         // berlaku_dari
);

fn tanggal(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").expect("tanggal dari basis data valid")
}

/// Tanggal hari ini menurut WIB tanpa simulasi — dipakai mode demo untuk
/// mengumumkan tanggal sistem yang sebenarnya lewat `X-Tanggal-Sistem`.
pub(crate) fn hari_ini_sistem() -> NaiveDate {
    chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(7 * 3600).expect("offset WIB tetap"))
        .date_naive()
}

/// Tanggal hari ini menurut WIB — satu-satunya jam bisnis aplikasi. Container
/// deploy berjalan di UTC; tanggal UTC membuat denda dan validasi tanggal
/// pembayaran meleset antara 00:00–07:00 WIB. Mode demo dapat menggeser
/// tanggal per-request lewat `X-Simulasi-Tanggal`.
pub(crate) fn hari_ini() -> NaiveDate {
    crate::simulasi::tanggal().unwrap_or_else(hari_ini_sistem)
}

pub(crate) fn demo_mode() -> bool {
    std::env::var("DEMO_MODE").ok().as_deref() == Some("1")
}

pub(crate) fn format_rp(n: i64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().rev().collect::<Vec<_>>().into_iter().enumerate() {
        if i % 3 == 0 && i != 0 {
            out.insert(0, '.');
        }
        out.insert(0, c);
    }
    format!("Rp {out}")
}

// --- Bentuk denda + penghitung (PenghitungDenda parity) -------------------

/// Bentuk denda dari dokumen beku `kebijakan_terpakai.denda`; tagihan pra-T17
/// jatuh ke kolom lama (`dariKolomLama` Laravel).
fn bentuk_denda(r: &BarisTagihan) -> DendaTerpilih {
    let dokumen: Option<Value> = r
        .kebijakan_terpakai
        .as_deref()
        .and_then(|t| serde_json::from_str(t).ok());
    if let Some(d) = dokumen
        .as_ref()
        .and_then(|d| d.get("denda"))
        .filter(|d| d.get("tipe").is_some())
    {
        return DendaTerpilih::dari_nilai(
            d["tipe"].as_str().unwrap_or_default(),
            d["persen"].as_str().map(|s| s.to_string()),
            d["plafon_persen"].as_str().map(|s| s.to_string()),
            d["masa_tenggang"].as_i64().unwrap_or(0),
            d["nominal"].as_i64().unwrap_or(0),
        );
    }
    match r.tarif_denda_persen.as_deref() {
        // Tanpa dokumen dan tanpa kolom lama: tanpa denda lebih jujur
        // daripada menebak 1%/hari.
        None => DendaTerpilih::TanpaDenda,
        Some(persen) => DendaTerpilih::PersenHarian {
            persen: persen.to_string(),
            plafon_persen: r.plafon_persen.clone().unwrap_or_else(|| "0.00".into()),
            masa_tenggang: r.masa_tenggang.unwrap_or(0) as i64,
        },
    }
}

fn tipe_dari(d: &DendaTerpilih) -> String {
    match d {
        DendaTerpilih::PersenHarian { .. } => DENDA_PERSEN_HARIAN,
        DendaTerpilih::PersenBulanan { .. } => DENDA_PERSEN_BULANAN,
        DendaTerpilih::NominalTetap { .. } => DENDA_NOMINAL_TETAP,
        DendaTerpilih::TanpaDenda => DENDA_TANPA_DENDA,
    }
    .into()
}

fn masa_tenggang_dari(d: &DendaTerpilih) -> i64 {
    match d {
        DendaTerpilih::PersenHarian { masa_tenggang, .. }
        | DendaTerpilih::PersenBulanan { masa_tenggang, .. } => *masa_tenggang,
        _ => 0,
    }
}

fn persen_dari(d: &DendaTerpilih) -> String {
    match d {
        DendaTerpilih::PersenHarian { persen, .. }
        | DendaTerpilih::PersenBulanan { persen, .. } => persen.clone(),
        _ => "0.00".into(),
    }
}

fn plafon_persen_dari(d: &DendaTerpilih) -> String {
    match d {
        DendaTerpilih::PersenHarian { plafon_persen, .. }
        | DendaTerpilih::PersenBulanan { plafon_persen, .. } => plafon_persen.clone(),
        _ => "0.00".into(),
    }
}

fn parameter_dari(d: &DendaTerpilih) -> billing::ParameterDenda {
    billing::ParameterDenda {
        tarif_persen: persen_dari(d),
        plafon_persen: plafon_persen_dari(d),
        masa_tenggang: masa_tenggang_dari(d),
    }
}

/// Hasil hitung denda — field `denda_ringkas` TagihanResource.
pub(crate) struct HasilDendaTagihan {
    pub tipe: String,
    pub masa_tenggang: i64,
    pub hari_terlambat: i64,
    pub hari_denda: i64,
    pub denda: i64,
    pub denda_sebelum_maaf: i64,
    pub dimaafkan: i64,
    pub plafon: Option<i64>,
    pub sisa_hari_ke_plafon: Option<i64>,
    pub berhenti: bool,
    pub alasan_berhenti: String,
}

/// `tanggalPokokLunas` — window SUM tanggal berurutan; null bila belum
/// mencapai pokok. Pembalik (jumlah negatif) ikut terjumlah. Jalur cepat:
/// total_dibayar < pokok → tidak menelusuri apa pun.
async fn tanggal_pokok_lunas(
    db: &sqlx::PgPool,
    tagihan_id: i64,
    pokok: i64,
    total_dibayar: i64,
) -> Option<NaiveDate> {
    if pokok <= 0 || total_dibayar < pokok {
        return None;
    }
    let baris: Vec<(String, i64)> = sqlx::query_as(
        "SELECT tanggal_pembayaran::text, jumlah::bigint FROM pembayaran \
         WHERE tagihan_id = $1 ORDER BY tanggal_pembayaran, id",
    )
    .bind(tagihan_id)
    .fetch_all(db)
    .await
    .ok()?;
    let mut kumulatif = 0i64;
    for (t, jumlah) in baris {
        kumulatif += jumlah;
        if kumulatif >= pokok {
            return Some(tanggal(&t));
        }
    }
    None
}

/// PenghitungDenda parity — denda pada "hari ini" (D3: selisih hari eksak).
pub(crate) async fn hitung_denda_tagihan(
    db: &sqlx::PgPool,
    r: &BarisTagihan,
    hari_ini: NaiveDate,
) -> HasilDendaTagihan {
    let denda = bentuk_denda(r);
    let pokok = r.pokok;
    let dimaafkan = r.denda_dimaafkan;
    let jatuh_tempo = tanggal(&r.jatuh_tempo);
    let masa_tenggang = masa_tenggang_dari(&denda);
    let plafon = if denda.berplafon() {
        Some(plafon_denda(pokok, &parameter_dari(&denda)))
    } else {
        None
    };

    // Lunas/batal: tidak berjalan terus, tapi pemaafan tetap dilaporkan.
    let alasan_berhenti = match r.status.as_str() {
        STATUS_LUNAS => Some("Tagihan sudah lunas.".to_string()),
        STATUS_DIBATALKAN => Some("Tagihan dibatalkan.".to_string()),
        _ => None,
    };
    if let Some(alasan) = alasan_berhenti {
        return HasilDendaTagihan {
            tipe: tipe_dari(&denda),
            masa_tenggang,
            hari_terlambat: selisih_hari(jatuh_tempo, hari_ini),
            hari_denda: 0,
            denda: 0,
            denda_sebelum_maaf: 0,
            dimaafkan,
            plafon,
            sisa_hari_ke_plafon: None,
            berhenti: true,
            alasan_berhenti: alasan,
        };
    }

    // REV-FIN-07: denda berhenti bertambah pada hari pokoknya lunas —
    // dibekukan, bukan dinolkan.
    let tanggal_pokok_lunas = tanggal_pokok_lunas(db, r.id, pokok, r.total_dibayar)
        .await
        .filter(|t| *t < hari_ini);
    let acuan_denda = tanggal_pokok_lunas.unwrap_or(hari_ini);

    let hari_terlambat = selisih_hari(jatuh_tempo, hari_ini);
    let hari_terlambat_denda = selisih_hari(jatuh_tempo, acuan_denda);
    let denda_sebelum_maaf = hitung_denda_menurut(&denda, pokok, hari_terlambat_denda);
    let hari_denda = billing::hari_denda(hari_terlambat_denda, masa_tenggang);
    // Pemaafan melebihi denda saat ini tidak boleh menghasilkan negatif.
    let denda_rupiah = (denda_sebelum_maaf - dimaafkan).max(0);

    let sisa_hari_ke_plafon = if denda.berplafon() {
        let h = billing::hari_hingga_plafon(&parameter_dari(&denda));
        Some(if h > 0 { (h - hari_denda).max(0) } else { 0 })
    } else {
        None
    };

    HasilDendaTagihan {
        tipe: tipe_dari(&denda),
        masa_tenggang,
        hari_terlambat,
        hari_denda,
        denda: denda_rupiah,
        denda_sebelum_maaf,
        dimaafkan,
        plafon,
        sisa_hari_ke_plafon,
        berhenti: tanggal_pokok_lunas.is_some(),
        alasan_berhenti: tanggal_pokok_lunas
            .map(|t| {
                format!(
                    "Pokok tagihan sudah dibayar penuh pada {t}, jadi denda berhenti bertambah."
                )
            })
            .unwrap_or_default(),
    }
}

// --- Resource (TagihanResource parity) ------------------------------------

fn parse_json(teks: Option<&str>) -> Value {
    teks.and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or(Value::Null)
}

/// timestamp(0) "2027-03-01 09:00:00" → ISO 8601 Jakarta; teks bertoffset
/// (timestamptz) digeser ke +07:00.
pub(crate) fn iso(teks: Option<&str>) -> Option<String> {
    let t = teks?;
    if let Ok(n) = chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S") {
        return Some(format!("{}+07:00", n.format("%Y-%m-%dT%H:%M:%S")));
    }
    if t.contains('+')
        && let Ok(n) = chrono::NaiveDateTime::parse_from_str(
            t.trim_end_matches(|c: char| c.is_ascii_digit() || c == '+'),
            "%Y-%m-%d %H:%M:%S",
        )
    {
        // Geser offset DB (biasanya +00) ke WIB.
        let wib = n + chrono::Duration::hours(7);
        return Some(format!("{}+07:00", wib.format("%Y-%m-%dT%H:%M:%S")));
    }
    Some(t.to_string())
}

/// TagihanResource parity. `muat_pembatal`/`muat_pemaaf` = whenLoaded;
/// kontrak dan rincian selalu dimuat di semua jalur controller.
pub(crate) async fn tagihan_json(
    db: &sqlx::PgPool,
    r: &BarisTagihan,
    hari_ini: NaiveDate,
    rincian: &[Value],
    pembayaran: Option<&Vec<Value>>,
    muat_pembatal: bool,
    muat_pemaaf: bool,
) -> Value {
    let h = hitung_denda_tagihan(db, r, hari_ini).await;
    let total_final = r.total_final.as_deref().and_then(|t| t.parse::<i64>().ok());
    let total = total_final.unwrap_or_else(|| r.pokok + h.denda);
    let denda = total_final.map(|t| (t - r.pokok).max(0)).unwrap_or(h.denda);
    let mut v = json!({
        "id": r.id, "kontrak_id": r.kontrak_id, "periode": r.periode, "pokok": r.pokok,
        "jatuh_tempo": r.jatuh_tempo, "status": r.status, "terbit_pada": iso(r.terbit_pada.as_deref()),
        "denda": denda, "total": total,
        "denda_dimaafkan": r.denda_dimaafkan, "alasan_maaf_denda": r.alasan_maaf_denda,
        "denda_dimaafkan_pada": iso(r.denda_dimaafkan_pada.as_deref()),
        "denda_dimaafkan_oleh_nama": if muat_pemaaf { r.denda_dimaafkan_oleh_nama.clone() } else { None },
        "dibayar": r.total_dibayar, "sisa": (total - r.total_dibayar).max(0),
        "lunas_pada_total": total_final,
        "alasan_batal": r.alasan_batal, "dibatalkan_pada": iso(r.dibatalkan_pada.as_deref()),
        "dibatalkan_oleh_nama": if muat_pembatal { r.dibatalkan_oleh_nama.clone() } else { None },
        "denda_ringkas": {
            "tipe": h.tipe, "bentuk": h_bentuk(&h.tipe), "berjalan": h_berjalan(&h.tipe),
            "hari_terlambat": h.hari_terlambat, "masa_tenggang": h.masa_tenggang,
            "hari_denda": h.hari_denda, "plafon": h.plafon,
            "sisa_hari_ke_plafon": h.sisa_hari_ke_plafon, "berhenti": h.berhenti,
            "alasan_berhenti": h.alasan_berhenti, "denda_sebelum_maaf": h.denda_sebelum_maaf,
            "dimaafkan": h.dimaafkan, "ada_pemaafan": h.dimaafkan > 0,
        },
        "rincian": rincian,
        "kontrak": {
            "id": r.kontrak,
            "kamar": r.kamar_id.map(|k| json!({ "id": k, "nomor": r.kamar_nomor })),
            "penghuni": r.penghuni_id.map(|p| json!({ "id": p, "nama": r.penghuni_nama, "no_hp": r.penghuni_no_hp })),
        },
        "tarif_terpakai": parse_json(r.tarif_terpakai.as_deref()),
        "kebijakan_terpakai": parse_json(r.kebijakan_terpakai.as_deref()),
    });
    if let Some(pembayaran) = pembayaran {
        v["pembayaran"] = json!(pembayaran);
    }
    v
}

fn h_bentuk(tipe: &str) -> &'static str {
    match tipe {
        DENDA_PERSEN_HARIAN | DENDA_PERSEN_BULANAN => "persen",
        DENDA_NOMINAL_TETAP => "nominal",
        _ => "tanpa",
    }
}

fn h_berjalan(tipe: &str) -> bool {
    matches!(tipe, DENDA_PERSEN_HARIAN | DENDA_PERSEN_BULANAN)
}

/// Rincian satu batch: satu query untuk seluruh halaman (bukan per tagihan).
pub(crate) async fn muat_rincian(
    db: &sqlx::PgPool,
    rows: &[BarisTagihan],
) -> Result<Vec<Vec<Value>>, (StatusCode, Json<Value>)> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let riwayat: Vec<(i64, i64, String, String, i16)> = sqlx::query_as(
        "SELECT tagihan_id, id, nama, nilai::text, urutan FROM tagihan_rincian \
         WHERE tagihan_id = ANY($1) ORDER BY tagihan_id, urutan",
    )
    .bind(&ids)
    .fetch_all(db)
    .await
    .map_err(galat_server)?;
    let mut per_tagihan: Vec<Vec<Value>> = rows.iter().map(|_| Vec::new()).collect();
    for (tagihan_id, id, nama, nilai, urutan) in riwayat {
        if let Some(i) = rows.iter().position(|r| r.id == tagihan_id) {
            per_tagihan[i].push(json!({
                "id": id, "nama": nama,
                "nilai": nilai.parse::<i64>().unwrap_or(0), "urutan": urutan,
            }));
        }
    }
    Ok(per_tagihan)
}

fn label_metode(m: Option<&str>) -> String {
    // `null` berarti "Tidak tercatat" — dipisah dari kode tak dikenal.
    match m {
        None => "Tidak tercatat".into(),
        Some("tunai") => "Tunai".into(),
        Some("transfer") => "Transfer bank".into(),
        Some("qris") => "QRIS".into(),
        Some("gateway") => "Payment gateway".into(),
        Some(lain) => lain.into(),
    }
}

/// Pembayaran + verifikasi + penerima + pembalik untuk daftar tagihan —
/// `PembayaranResource` parity, satu query per kelompok.
pub(crate) async fn muat_pembayaran(
    db: &sqlx::PgPool,
    rows: &[BarisTagihan],
    muat_relasi: bool,
) -> Result<Vec<Vec<Value>>, (StatusCode, Json<Value>)> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let riwayat: Vec<BarisPembayaran> = sqlx::query_as(
        "SELECT pm.id, pm.tagihan_id, pm.jumlah::text AS jumlah, \
                pm.tanggal_pembayaran::text AS tanggal_pembayaran, \
                pm.catatan, pm.created_at::text AS dicatat_pada, pm.metode, pm.referensi, \
                pm.diterima_oleh, pm.pembalik_id, \
                (SELECT name FROM users WHERE id = pm.diterima_oleh) AS diterima_oleh_nama, \
                (SELECT json_build_object('keputusan', v.keputusan, 'catatan', v.catatan, \
                        'diverifikasi_pada', to_char(v.created_at, 'YYYY-MM-DD\"T\"HH24:MI:SS') || '+07:00') \
                 FROM verifikasi_pembayaran v WHERE v.pembayaran_id = pm.id \
                 ORDER BY v.id DESC LIMIT 1)::text AS verifikasi, \
                EXISTS(SELECT 1 FROM pembayaran b WHERE b.pembalik_id = pm.id) AS sudah_dibalik \
         FROM pembayaran pm \
         WHERE pm.tagihan_id = ANY($1) \
         ORDER BY pm.tanggal_pembayaran, pm.id",
    )
    .bind(&ids)
    .fetch_all(db)
    .await
    .map_err(galat_server)?;
    let mut hasil: Vec<Vec<Value>> = rows.iter().map(|_| Vec::new()).collect();
    for r in riwayat {
        let Some(i) = rows.iter().position(|t| t.id == r.tagihan_id) else {
            continue;
        };
        hasil[i].push(json!({
            "id": r.id,
            "jumlah": r.jumlah.parse::<i64>().unwrap_or(0),
            "tanggal_pembayaran": r.tanggal_pembayaran,
            "catatan": r.catatan,
            "dicatat_pada": iso(r.dicatat_pada.as_deref()),
            "pembalik_id": r.pembalik_id,
            "adalah_pembalik": r.pembalik_id.is_some(),
            "sudah_dibalik": if muat_relasi { json!(r.sudah_dibalik) } else { Value::Null },
            "metode": r.metode,
            "metode_label": label_metode(r.metode.as_deref()),
            "referensi": r.referensi,
            "diterima_oleh": r.diterima_oleh,
            "diterima_oleh_nama": if muat_relasi { json!(r.diterima_oleh_nama) } else { Value::Null },
            "verifikasi_terakhir": if muat_relasi {
                json!(r
                    .verifikasi
                    .as_deref()
                    .and_then(|v| serde_json::from_str::<Value>(v).ok()))
            } else {
                Value::Null
            },
        }));
    }
    Ok(hasil)
}

// --- Kebijakan/tarif/komponen (PenyelesaiKebijakan + PencariTarif) --------

/// Baris pembayaran + relasi ringan (muat_pembayaran) — kolom-kolomnya
/// persis subquery `muat_pembayaran` di atas.
#[derive(sqlx::FromRow)]
struct BarisPembayaran {
    pub(crate) id: i64,
    tagihan_id: i64,
    jumlah: String,
    tanggal_pembayaran: String,
    catatan: Option<String>,
    dicatat_pada: Option<String>,
    metode: Option<String>,
    referensi: Option<String>,
    diterima_oleh: Option<i64>,
    pembalik_id: Option<i64>,
    diterima_oleh_nama: Option<String>,
    verifikasi: Option<String>,
    sudah_dibalik: bool,
}

/// Kontrak aktif untuk terbit massal (kolom + dua subquery nama).
#[derive(sqlx::FromRow)]
struct BarisKontrakAktif {
    pub(crate) id: i64,
    tgl_masuk: String,
    tgl_keluar: Option<String>,
    penghuni_id: i64,
    pub(crate) kamar_nomor: Option<String>,
    pub(crate) penghuni_nama: Option<String>,
}

/// tanpa memandang tanggal (`kamar_id IS NULL ASC`).
/// `semuaBerlaku` versi satu tipe: baris khusus kamar menang atas global
/// tanpa memandang tanggal (`kamar_id IS NULL ASC`).
async fn kebijakan_berlaku(
    db: &sqlx::PgPool,
    tipe: &str,
    awal_periode: NaiveDate,
    kamar_id: Option<i64>,
) -> Result<Option<BarisKebijakan>, (StatusCode, Json<Value>)> {
    let syarat_kamar = match kamar_id {
        Some(k) => format!(" AND (k.kamar_id IS NULL OR k.kamar_id = {k})"),
        None => " AND k.kamar_id IS NULL".to_string(),
    };
    let sql = format!(
        "SELECT k.id, k.kamar_id, k.nilai, k.persen::text, k.plafon_persen::text, \
                k.masa_tenggang::int, k.nominal::bigint, k.tanggal::int, k.berlaku_dari::text \
         FROM kebijakan_kos k \
         WHERE k.tipe = '{tipe}' AND k.berlaku_dari <= '{awal}'{syarat_kamar} \
         ORDER BY k.kamar_id IS NULL ASC, k.berlaku_dari DESC, k.id DESC LIMIT 1",
        awal = awal_periode,
    );
    let row: Option<BarisKebijakan> = sqlx::query_as(crate::sql_aman(sql))
        .fetch_optional(db)
        .await
        .map_err(galat_server)?;
    Ok(row)
}

/// `PencariTarif::sewaUntuk` — baris berlaku_dari terbesar <= awal periode.
async fn tarif_sewa_untuk(
    db: &sqlx::PgPool,
    kamar_id: i64,
    awal_periode: NaiveDate,
) -> Result<Option<(i64, i64, String)>, (StatusCode, Json<Value>)> {
    let row: Option<(i64, i64, String)> = sqlx::query_as(
        "SELECT id, nilai::bigint, berlaku_dari::text FROM tarif_sewa \
         WHERE kamar_id = $1 AND berlaku_dari <= $2::date \
         ORDER BY berlaku_dari DESC, id DESC LIMIT 1",
    )
    .bind(kamar_id)
    .bind(awal_periode)
    .fetch_optional(db)
    .await
    .map_err(galat_server)?;
    Ok(row)
}

/// `PenyelesaiKebijakan::komponenBiaya` — per nama, khusus kamar menimpa
/// global. Baris 0 = dihentikan, tetap dikembalikan supaya pemanggil bisa
/// membedakannya dari "tidak pernah ada".
async fn komponen_untuk(
    db: &sqlx::PgPool,
    awal_periode: NaiveDate,
    kamar_id: i64,
) -> Result<Vec<(i64, String, i64, String, Option<i64>)>, (StatusCode, Json<Value>)> {
    let rows: Vec<(i64, String, i64, String, Option<i64>)> = sqlx::query_as(
        "SELECT DISTINCT ON (kb.nama) kb.id, kb.nama, kb.nilai::bigint, kb.berlaku_dari::text, kb.kamar_id \
         FROM komponen_biaya kb \
         WHERE kb.berlaku_dari <= $1::date AND (kb.kamar_id IS NULL OR kb.kamar_id = $2) \
         ORDER BY kb.nama, kb.kamar_id IS NULL ASC, kb.berlaku_dari DESC, kb.id DESC",
    )
    .bind(awal_periode)
    .bind(kamar_id)
    .fetch_all(db)
    .await
    .map_err(galat_server)?;
    Ok(rows)
}

/// `KebijakanBelumLengkap::dariTipe` — label "satuan sewa dan jatuh tempo".
fn pesan_kebijakan_kurang(kurang: &[&str]) -> String {
    let label: Vec<&str> = kurang
        .iter()
        .map(|t| match *t {
            TIPE_SATUAN_SEWA => "satuan sewa",
            TIPE_JATUH_TEMPO => "jatuh tempo",
            lain => lain,
        })
        .collect();
    format!(
        "Kebijakan kos belum lengkap: {} belum ditetapkan. Isi lewat menu Kebijakan sebelum menerbitkan tagihan.",
        label.join(" dan ")
    )
}

// --- Penerbitan (PenerbitTagihan parity) ----------------------------------

/// Tolakan penerbitan — pesan Indonesia persis Laravel.
enum Tolakan {
    Kebijakan(String),
    Duplikat,
}

/// Nama baris rincian untuk sewa — "prorata" hanya bila memang diprorata;
/// satuan non-bulanan selalu menyebut satuannya.
fn nama_baris_sewa(
    satuan: &str,
    awal_periode: NaiveDate,
    hari_ditagih: i64,
    hari_dalam_bulan: i64,
) -> String {
    let bulan = format!(
        "{} {}",
        nama_bulan(awal_periode.month()),
        awal_periode.year()
    );
    let penuh = hari_ditagih == hari_dalam_bulan;
    let satuan_label = match satuan {
        "mingguan" => Some("mingguan"),
        "harian" => Some("harian"),
        _ => None,
    };
    match satuan_label {
        Some(s) if penuh => format!("Sewa {bulan} ({s} {hari_ditagih} hari)"),
        Some(s) => format!("Sewa {bulan} ({s}, {hari_ditagih}/{hari_dalam_bulan} hari)"),
        None if penuh => format!("Sewa {bulan}"),
        None => format!("Sewa {bulan} (prorata {hari_ditagih}/{hari_dalam_bulan} hari)"),
    }
}

/// Terbitkan satu tagihan — satu transaksi per kontrak (massal mengandalkan
/// itu: kegagalan satu kamar tidak membatalkan kontrak lain).
async fn terbitkan_satu(
    state: &AppState,
    aktor: Option<&Pengguna>,
    kontrak_id: i64,
    periode: NaiveDate,
    pola_nilai: Option<&str>,
) -> Result<(i64, i64, String), Tolakan> {
    let (kamar_id, tgl_masuk_s, tgl_keluar_s, kamar_nomor): (
        i64,
        String,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT k.kamar_id, k.tgl_masuk::text, k.tgl_keluar::text, \
                    (SELECT nomor FROM kamar WHERE id = k.kamar_id) \
             FROM kontrak k WHERE k.id = $1",
    )
    .bind(kontrak_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?
    .ok_or(Tolakan::Kebijakan("Kontrak tidak ditemukan.".into()))?;
    let tgl_masuk = tanggal(&tgl_masuk_s);

    // Pola global (K-14d); jalur satu-kontrak menyelesaikannya di sini.
    let pola_nilai = match pola_nilai {
        Some(p) => p.to_string(),
        None => {
            let baris = kebijakan_berlaku(&state.db, TIPE_POLA_TAGIHAN, periode, None)
                .await
                .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;
            baris.map(|b| b.2).unwrap_or_else(|| "tanggal_1".into())
        }
    };
    let pola_tagihan = pola::dari(Some(&pola_nilai));

    let awal_periode = pola::awal_siklus(pola_tagihan, tgl_masuk, periode);

    // Periode yang tidak masuk akal: sebelum masuk, atau setelah kontrak
    // selesai (dibandingkan tanggal keluar, bukan awal bulannya).
    if awal_periode < pola::awal_bulan(tgl_masuk) {
        return Err(Tolakan::Kebijakan(format!(
            "Periode {awal_periode} sebelum tanggal masuk {tgl_masuk}. Tagihan tidak bisa diterbitkan untuk bulan yang belum dihuni."
        )));
    }
    if let Some(keluar) = tgl_keluar_s.as_deref().map(tanggal)
        && awal_periode > keluar
    {
        return Err(Tolakan::Kebijakan(format!(
            "Kontrak sudah selesai pada {keluar}, jadi periode {awal_periode} tidak bisa ditagihkan."
        )));
    }

    // Gerbang kebijakan (T16) SEBELUM tarif: pesan yang paling bisa
    // ditindaklanjuti dibaca lebih dulu.
    let satuan = kebijakan_berlaku(&state.db, TIPE_SATUAN_SEWA, awal_periode, Some(kamar_id))
        .await
        .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;
    let tempo = kebijakan_berlaku(&state.db, TIPE_JATUH_TEMPO, awal_periode, Some(kamar_id))
        .await
        .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;
    let denda = kebijakan_berlaku(&state.db, TIPE_DENDA, awal_periode, Some(kamar_id))
        .await
        .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;
    let mut kurang: Vec<&str> = Vec::new();
    if satuan.is_none() {
        kurang.push(TIPE_SATUAN_SEWA);
    }
    if tempo.is_none() {
        kurang.push(TIPE_JATUH_TEMPO);
    }
    if denda.is_none() {
        kurang.push(TIPE_DENDA);
    }
    if !kurang.is_empty() {
        return Err(Tolakan::Kebijakan(pesan_kebijakan_kurang(&kurang)));
    }
    let (satuan, tempo, denda) = (satuan.unwrap(), tempo.unwrap(), denda.unwrap());

    let tarif = tarif_sewa_untuk(&state.db, kamar_id, awal_periode)
        .await
        .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;
    let Some((tarif_id, tarif_nilai, tarif_dari)) = tarif else {
        return Err(Tolakan::Kebijakan(format!(
            "Kamar {} belum punya tarif yang berlaku untuk periode {awal_periode}.",
            kamar_nomor.unwrap_or_else(|| format!("id {kamar_id}"))
        )));
    };

    // R-01: prorata hanya pada bulan masuk; bulan berikutnya tarif penuh.
    let hari_dalam_bulan = pola::akhir_bulan(awal_periode).day() as i64;
    let bulan_masuk =
        awal_periode.month() == tgl_masuk.month() && awal_periode.year() == tgl_masuk.year();
    let hari_ditagih = if bulan_masuk {
        billing::hari_tinggal(tgl_masuk)
    } else {
        hari_dalam_bulan
    };
    let sewa = hitung_sewa(&satuan.2, tarif_nilai, hari_ditagih, hari_dalam_bulan);

    let mut baris_rincian: Vec<(String, i64)> = vec![(
        nama_baris_sewa(&satuan.2, awal_periode, hari_ditagih, hari_dalam_bulan),
        sewa,
    )];

    // Komponen selalu tarif penuh (tidak diprorata); bernilai 0 = dihentikan.
    let komponen = komponen_untuk(&state.db, awal_periode, kamar_id)
        .await
        .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;
    let mut komponen_terpakai: Vec<Value> = Vec::new();
    for (_, nama, nilai, berlaku_dari, kamar) in komponen {
        if nilai == 0 {
            continue;
        }
        baris_rincian.push((nama.clone(), nilai));
        komponen_terpakai.push(json!({
            "nama": nama, "nilai": nilai, "berlaku_dari": berlaku_dari, "kamar_id": kamar,
        }));
    }
    let pokok: i64 = baris_rincian.iter().map(|b| b.1).sum();

    let mut jatuh_tempo =
        tanggal_jatuh_tempo_menurut(&tempo.2, awal_periode, tgl_masuk, tempo.7.map(|t| t as i64));
    // Jatuh tempo tidak boleh mendahului awal siklus (pola anniversary).
    if jatuh_tempo < awal_periode {
        jatuh_tempo = awal_periode;
    }

    let denda_terpakai = DendaTerpilih::dari_nilai(
        &denda.2,
        denda.3.clone(),
        denda.4.clone(),
        denda.5.unwrap_or(0) as i64,
        denda.6.unwrap_or(0),
    );
    let denda_dokumen = json!({
        "tipe": tipe_dari(&denda_terpakai),
        "persen": persen_dari(&denda_terpakai),
        "plafon_persen": plafon_persen_dari(&denda_terpakai),
        "masa_tenggang": masa_tenggang_dari(&denda_terpakai),
        "nominal": match &denda_terpakai {
            DendaTerpilih::NominalTetap { nominal } => *nominal,
            _ => 0,
        },
        "id": denda.0, "nilai": denda.2, "berlaku_dari": denda.8, "kamar_id": denda.1,
    });

    let tarif_terpakai = json!({
        "tarif_sewa": { "id": tarif_id, "nilai": tarif_nilai, "berlaku_dari": tarif_dari },
        "komponen_biaya": komponen_terpakai,
        "kebijakan": {
            "satuan_sewa": { "id": satuan.0, "nilai": satuan.2, "berlaku_dari": satuan.8, "kamar_id": satuan.1 },
            "jatuh_tempo": { "id": tempo.0, "nilai": tempo.2, "tanggal": tempo.7, "berlaku_dari": tempo.8, "kamar_id": tempo.1 },
            "hari_ditagih": hari_ditagih, "hari_dalam_bulan": hari_dalam_bulan,
        },
        "prorata": bulan_masuk,
    });

    // Pre-check duplikat per BULAN (pola bisa berpindah tanggal dalam bulan).
    let sudah_ada: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM tagihan WHERE kontrak_id = $1 AND status <> 'dibatalkan' \
         AND periode BETWEEN $2::date AND $3::date LIMIT 1",
    )
    .bind(kontrak_id)
    .bind(pola::awal_bulan(awal_periode))
    .bind(pola::akhir_bulan(awal_periode))
    .fetch_optional(&state.db)
    .await
    .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;
    if sudah_ada.is_some() {
        return Err(Tolakan::Duplikat);
    }

    let mut tx = state
        .db
        .begin()
        .await
        .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;

    let (tagihan_id,): (i64,) = sqlx::query_as(
        "INSERT INTO tagihan (kontrak_id, periode, pokok, jatuh_tempo, status, \
                tarif_terpakai, kebijakan_terpakai, terbit_pada, denda_dimaafkan, created_at, updated_at) \
         VALUES ($1, $2::date, $3, $4::date, $5, $6, $7, now() AT TIME ZONE 'Asia/Jakarta', 0, \
                 now() AT TIME ZONE 'Asia/Jakarta', now() AT TIME ZONE 'Asia/Jakarta') RETURNING id",
    )
    .bind(kontrak_id)
    .bind(awal_periode.to_string())
    .bind(pokok)
    .bind(jatuh_tempo.to_string())
    .bind(STATUS_BELUM_BAYAR)
    .bind(tarif_terpakai)
    .bind(json!({ "denda": denda_dokumen }))
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        // Index unik parsial menangkap balapan dua klik; diterjemahkan 409.
        if e.to_string().contains("duplicate key") {
            Tolakan::Duplikat
        } else {
            tracing::error!("tagihan terbit: {e}");
            Tolakan::Kebijakan("Kesalahan server.".into())
        }
    })?;

    for (urutan, (nama, nilai)) in baris_rincian.iter().enumerate() {
        sqlx::query(
            "INSERT INTO tagihan_rincian (tagihan_id, nama, nilai, urutan, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, now(), now())",
        )
        .bind(tagihan_id)
        .bind(nama)
        .bind(nilai)
        .bind(urutan as i16)
        .execute(&mut *tx)
        .await
        .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;
    }

    catat_entitas_aktor(
        &mut tx,
        aktor.map(|p| (p.user.id, p.user.name.as_str())),
        "tagihan.terbit",
        "tagihan",
        tagihan_id,
        None,
        &json!({
            "kontrak_id": kontrak_id, "periode": awal_periode.to_string(),
            "pokok": pokok, "jatuh_tempo": jatuh_tempo.to_string(),
            "status": STATUS_BELUM_BAYAR,
            "tarif_terpakai": { "tarif_sewa_id": tarif_id, "nilai": tarif_nilai, "kebijakan_denda_id": denda.0 },
        }),
    )
    .await
    .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;
    tx.commit()
        .await
        .map_err(|_| Tolakan::Kebijakan("Kesalahan server.".into()))?;

    Ok((tagihan_id, pokok, jatuh_tempo.to_string()))
}

// --- Endpoint --------------------------------------------------------------

/// GET /api/tagihan — terlihatOleh + filter kontrak_id/periode (month-range),
/// per_page K-05 opsional (berhalaman HANYA bila diminta).
pub async fn index(
    State(state): State<AppState>,
    pengguna: Pengguna,
    RawQuery(q): RawQuery,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    // Paritas routes/api.php: /tagihan digembok pemilik+pengelola — daftar
    // milik penghuni ada di endpoint terpisah /penghuni/tagihan.
    peran(&pengguna, &["pemilik", "pengelola"])?;
    let params: Vec<(String, String)> = q.as_deref().map(urlencoded).unwrap_or_default();

    let mut syarat = String::new();
    // R-07: isolasi di query. Akun penghuni yatim (penghuni_id NULL) melihat
    // kosong — id 0 tidak pernah cocok.
    match pengguna.user.peran.as_str() {
        "pemilik" | "pengelola" => {}
        _ => syarat.push_str(&format!(
            " AND ko.penghuni_id = {}",
            pengguna.user.penghuni_id.unwrap_or(0)
        )),
    }
    for (k, v) in &params {
        match k.as_str() {
            "kontrak_id" if !v.is_empty() => {
                let id: i64 = v
                    .parse()
                    .map_err(|_| galat_bidang("Kontrak tidak ditemukan.", "kontrak_id"))?;
                syarat.push_str(&format!(" AND t.kontrak_id = {id}"));
            }
            // Satu bulan, bukan satu tanggal: pola anniversary menempatkan
            // periode di tanggal mana pun.
            "periode" if !v.is_empty() => {
                let d = NaiveDate::parse_from_str(v, "%Y-%m-%d")
                    .map_err(|_| galat_bidang("Format periode harus YYYY-MM-DD.", "periode"))?;
                let (awal, akhir) = (pola::awal_bulan(d), pola::akhir_bulan(d));
                syarat.push_str(&format!(
                    " AND t.periode >= '{awal}' AND t.periode <= '{akhir}'"
                ));
            }
            _ => {}
        }
    }
    let sql = format!("{SQL_TAGIHAN} WHERE 1=1{syarat} ORDER BY t.periode DESC, t.id DESC");
    let rows: Vec<BarisTagihan> = sqlx::query_as(crate::sql_aman(sql))
        .fetch_all(&state.db)
        .await
        .map_err(galat_server)?;

    let hari = hari_ini();
    let total = rows.len() as i64;

    let per_page = params
        .iter()
        .find(|(k, _)| k == "per_page")
        .filter(|(_, v)| !v.is_empty())
        .map(|(_, v)| v.parse::<i64>());
    if let Some(Err(_)) = per_page {
        return Err(galat_bidang(
            "per_page harus berupa bilangan bulat.",
            "per_page",
        ));
    }
    if let Some(Ok(per_page)) = per_page {
        if !(1..=200).contains(&per_page) {
            return Err(galat_bidang(
                "Jumlah per halaman harus di antara 1 dan 200.",
                "per_page",
            ));
        }
        let halaman: i64 = params
            .iter()
            .find(|(k, _)| k == "page")
            .and_then(|(_, v)| v.parse().ok())
            .unwrap_or(1)
            .max(1);
        let rows: Vec<BarisTagihan> = rows
            .into_iter()
            .skip(((halaman - 1) * per_page) as usize)
            .take(per_page as usize)
            .collect();
        let rincian = muat_rincian(&state.db, &rows).await?;
        let mut data = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            data.push(tagihan_json(&state.db, r, hari, &rincian[i], None, false, false).await);
        }
        return Ok((
            StatusCode::OK,
            Json(json!({
                "data": data,
                "meta": {
                    "tanggal_acuan": hari.to_string(), "simulasi": crate::simulasi::aktif(), "demo_mode": demo_mode(),
                    "per_page": per_page, "halaman": halaman,
                    "halaman_terakhir": (total + per_page - 1) / per_page, "total": total,
                }
            })),
        )
            .into_response());
    }

    let rincian = muat_rincian(&state.db, &rows).await?;
    let mut data = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        data.push(tagihan_json(&state.db, r, hari, &rincian[i], None, false, false).await);
    }
    Ok((
        StatusCode::OK,
        Json(json!({
            "data": data,
            "meta": { "tanggal_acuan": hari.to_string(), "simulasi": crate::simulasi::aktif(), "demo_mode": demo_mode() }
        })),
    )
        .into_response())
}

/// POST /api/tagihan — terbit satu kontrak (wewenang terbitkan_tagihan).
pub async fn simpan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "terbitkan_tagihan").await?;

    let kontrak_id = bodi["kontrak_id"]
        .as_i64()
        .ok_or_else(|| galat_bidang("Kontrak wajib dipilih.", "kontrak_id"))?;
    let periode_s = bodi["periode"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if periode_s.is_empty() {
        return Err(galat_bidang("Periode wajib diisi.", "periode"));
    }
    let periode = NaiveDate::parse_from_str(&periode_s, "%Y-%m-%d")
        .map_err(|_| galat_bidang("Format periode harus YYYY-MM-DD.", "periode"))?;
    let ada: Option<i64> = sqlx::query_scalar("SELECT id FROM kontrak WHERE id = $1")
        .bind(kontrak_id)
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    if ada.is_none() {
        return Err(galat_bidang("Kontrak tidak ditemukan.", "kontrak_id"));
    }

    let tagihan_id = match terbitkan_satu(&state, Some(&pengguna), kontrak_id, periode, None).await
    {
        Ok((id, _, _)) => id,
        Err(Tolakan::Kebijakan(pesan)) => {
            return Err(galat_bidang(&pesan, "periode"));
        }
        Err(Tolakan::Duplikat) => {
            return Err((
                StatusCode::CONFLICT,
                Json(json!({
                    "message": "Tagihan untuk kontrak ini pada periode tersebut sudah ada.",
                    "errors": { "periode": ["Tagihan periode ini sudah pernah diterbitkan."] }
                })),
            ));
        }
    };

    let row: BarisTagihan = sqlx::query_as(crate::sql_aman(format!(
        "{SQL_TAGIHAN} WHERE t.id = {tagihan_id}"
    )))
    .fetch_one(&state.db)
    .await
    .map_err(galat_server)?;
    let rincian = muat_rincian(&state.db, std::slice::from_ref(&row))
        .await?
        .into_iter()
        .next()
        .unwrap_or_default();
    let data = tagihan_json(&state.db, &row, hari_ini(), &rincian, None, false, false).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))).into_response())
}

/// Hasil penerbitan massal - dipakai endpoint manual dan cron harian.
pub(crate) struct HasilMassal {
    pub(crate) periode: String,
    pub(crate) terbit: i64,
    pub(crate) dilewati: i64,
    pub(crate) dilewati_duplikat: i64,
    pub(crate) gagal: i64,
    pub(crate) rincian: Vec<Value>,
}

/// `PenerbitanMassal::jalankan`. `hari_ini` diisi hanya oleh jalur terjadwal
/// (K-14): siklus/tanggal terbit yang belum tiba dilewati, sedangkan jalur
/// manual boleh menerbitkan lebih awal.
pub(crate) async fn terbitkan_massal(
    state: &AppState,
    aktor: Option<&Pengguna>,
    periode: NaiveDate,
    hari_ini: Option<NaiveDate>,
) -> Result<HasilMassal, (StatusCode, Json<Value>)> {
    let ada_kontrak: Option<i64> =
        sqlx::query_scalar("SELECT id FROM kontrak WHERE status = 'aktif' LIMIT 1")
            .fetch_optional(&state.db)
            .await
            .map_err(galat_server)?;
    if ada_kontrak.is_none() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "message": "Belum ada kontrak aktif. Tambahkan kontrak lebih dulu.",
                "errors": { "periode": ["Belum ada kontrak aktif."] }
            })),
        ));
    }

    // Gerbang kebijakan sekali untuk default kos, sebelum satu pun kontrak
    // diproses - batch tanpa kebijakan bukan 30 kegagalan, tapi satu.
    let pola_baris = kebijakan_berlaku(&state.db, TIPE_POLA_TAGIHAN, periode, None)
        .await?
        .map(|b| b.2)
        .unwrap_or_else(|| "tanggal_1".into());
    let mut kurang: Vec<&str> = Vec::new();
    for tipe in [TIPE_SATUAN_SEWA, TIPE_JATUH_TEMPO, TIPE_DENDA] {
        let ada = kebijakan_berlaku(&state.db, tipe, periode, None).await?;
        if ada.is_none() {
            kurang.push(tipe);
        }
    }
    if !kurang.is_empty() {
        let pesan = pesan_kebijakan_kurang(&kurang);
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "message": pesan,
                "errors": { "periode": [pesan] }
            })),
        ));
    }

    let tanggal_terbit = kebijakan_berlaku(&state.db, TIPE_TANGGAL_TERBIT, periode, None)
        .await?
        .and_then(|b| b.7)
        .map(i64::from);

    let kontrak: Vec<BarisKontrakAktif> = sqlx::query_as(
        "SELECT k.id, k.tgl_masuk::text AS tgl_masuk, k.tgl_keluar::text AS tgl_keluar, \
                    k.penghuni_id, \
                    (SELECT nomor FROM kamar WHERE id = k.kamar_id) AS kamar_nomor, \
                    (SELECT nama FROM penghuni WHERE id = k.penghuni_id) AS penghuni_nama \
             FROM kontrak k WHERE k.status = 'aktif' ORDER BY k.id",
    )
    .fetch_all(&state.db)
    .await
    .map_err(galat_server)?;

    let pola_tagihan = pola::dari(Some(&pola_baris));
    let mut terbit = 0;
    let mut dilewati = 0;
    let mut dilewati_duplikat = 0;
    let mut gagal = 0;
    let mut rincian: Vec<Value> = Vec::new();

    for k in kontrak {
        let id = k.id;
        let penghuni_id = k.penghuni_id;
        let kamar_nomor = k.kamar_nomor;
        let penghuni_nama = k.penghuni_nama;
        let tgl_masuk = tanggal(&k.tgl_masuk);
        let tgl_keluar_s = k.tgl_keluar;
        let awal = pola::awal_siklus(pola_tagihan, tgl_masuk, periode);

        // Siklus pertama belum tiba -> dilewati (bukan gagal).
        if awal < pola::siklus_pertama(pola_tagihan, tgl_masuk) {
            dilewati += 1;
            rincian.push(json!({
                "kontrak_id": id, "penghuni_id": penghuni_id,
                "penghuni": penghuni_nama, "kamar": kamar_nomor,
                "status": "dilewati", "sebab": "belum_mulai",
                "alasan": format!(
                    "Belum mulai: tanggal masuk {tgl_masuk} setelah periode {awal}."
                ),
            }));
            continue;
        }

        // Jalur terjadwal: jangan menagih siklus yang tanggal terbitnya belum
        // tiba (K-14). Jalur manual sengaja melewati penjagaan ini.
        if let Some(hari) = hari_ini {
            let terbit_pada = pola::tanggal_terbit(awal, tanggal_terbit);
            if terbit_pada > hari {
                dilewati += 1;
                rincian.push(json!({
                    "kontrak_id": id, "penghuni_id": penghuni_id,
                    "penghuni": penghuni_nama, "kamar": kamar_nomor,
                    "status": "dilewati", "sebab": "belum_waktunya",
                    "alasan": format!(
                        "Belum waktunya: tagihan siklus {awal} dijadwalkan terbit {terbit_pada}."
                    ),
                }));
                continue;
            }
        }

        // Duplikat per bulan (balapan ditangkap index parsial di dalam terbitkan_satu).
        let sudah_ada: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM tagihan WHERE kontrak_id = $1 AND status <> 'dibatalkan' \
             AND periode BETWEEN $2::date AND $3::date LIMIT 1",
        )
        .bind(id)
        .bind(pola::awal_bulan(awal))
        .bind(pola::akhir_bulan(awal))
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
        if sudah_ada.is_some() {
            dilewati += 1;
            dilewati_duplikat += 1;
            rincian.push(json!({
                "kontrak_id": id, "penghuni_id": penghuni_id,
                "penghuni": penghuni_nama, "kamar": kamar_nomor,
                "status": "dilewati", "sebab": "duplikat",
                "alasan": "Tagihan periode ini sudah pernah diterbitkan.",
            }));
            continue;
        }
        let _ = tgl_keluar_s; // guard selesai sudah di dalam terbitkan_satu

        match terbitkan_satu(state, aktor, id, periode, Some(&pola_baris)).await {
            Ok((tagihan_id, pokok, jatuh_tempo)) => {
                terbit += 1;
                rincian.push(json!({
                    "kontrak_id": id, "penghuni_id": penghuni_id,
                    "penghuni": penghuni_nama, "kamar": kamar_nomor,
                    "status": "terbit", "tagihan_id": tagihan_id,
                    "pokok": pokok, "jatuh_tempo": jatuh_tempo,
                }));
            }
            Err(Tolakan::Duplikat) => {
                dilewati += 1;
                dilewati_duplikat += 1;
                rincian.push(json!({
                    "kontrak_id": id, "penghuni_id": penghuni_id,
                    "penghuni": penghuni_nama, "kamar": kamar_nomor,
                    "status": "dilewati", "sebab": "duplikat",
                    "alasan": "Tagihan periode ini baru saja diterbitkan oleh proses lain.",
                }));
            }
            Err(Tolakan::Kebijakan(pesan)) => {
                gagal += 1;
                rincian.push(json!({
                    "kontrak_id": id, "penghuni_id": penghuni_id,
                    "penghuni": penghuni_nama, "kamar": kamar_nomor,
                    "status": "gagal", "sebab": "kebijakan", "alasan": pesan,
                }));
            }
        }
    }

    Ok(HasilMassal {
        periode: pola::awal_bulan(periode).to_string(),
        terbit,
        dilewati,
        dilewati_duplikat,
        gagal,
        rincian,
    })
}

/// POST /api/tagihan/terbitkan - massal semua kontrak aktif (R-02).
pub async fn terbitkan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "terbitkan_tagihan").await?;

    let periode_s = bodi["periode"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if periode_s.is_empty() {
        return Err(galat_bidang("Periode wajib diisi.", "periode"));
    }
    let periode = NaiveDate::parse_from_str(&periode_s, "%Y-%m-%d")
        .map_err(|_| galat_bidang("Format periode harus YYYY-MM-DD.", "periode"))?;

    let hasil = terbitkan_massal(&state, Some(&pengguna), periode, None).await?;

    let status = match true {
        _ if hasil.terbit > 0 => StatusCode::CREATED,
        _ if hasil.dilewati_duplikat > 0 => StatusCode::CONFLICT,
        _ => StatusCode::OK,
    };
    let label_periode = format!(
        "{} {}",
        nama_bulan(pola::awal_bulan(periode).month()),
        pola::awal_bulan(periode).year()
    );
    Ok((
        status,
        Json(json!({
            "data": {
                "periode": hasil.periode,
                "terbit": hasil.terbit, "dilewati": hasil.dilewati,
                "dilewati_duplikat": hasil.dilewati_duplikat, "gagal": hasil.gagal,
                "rincian": hasil.rincian, "label_periode": label_periode,
            },
            "meta": {
                "tanggal_acuan": hari_ini().to_string(), "simulasi": crate::simulasi::aktif(), "demo_mode": demo_mode()
            }
        })),
    )
        .into_response())
}

/// GET /api/tagihan/{id} — 404 bila tak terlihat (R-07; 403 membocorkan ada).
pub async fn tampilkan(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let row = ambil_terlihat(&state, &pengguna, id).await?;
    let rincian = muat_rincian(&state.db, std::slice::from_ref(&row))
        .await?
        .into_iter()
        .next()
        .unwrap_or_default();
    let pembayaran = muat_pembayaran(&state.db, std::slice::from_ref(&row), true)
        .await?
        .into_iter()
        .next()
        .unwrap_or_default();
    let data = tagihan_json(
        &state.db,
        &row,
        hari_ini(),
        &rincian,
        Some(&pembayaran),
        true,
        true,
    )
    .await;
    Ok((StatusCode::OK, Json(json!({ "data": data }))).into_response())
}

/// GET /api/tagihan/{id}/denda — HasilDenda::toArray(), 19 field.
///
/// Dipisah dari resource tagihan karena denda satu-satunya angka yang berubah
/// sendiri seiring waktu; keberadaan tagihan orang lain tetap 404 (R-07).
pub async fn denda(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    let row = ambil_terlihat(&state, &pengguna, id).await?;
    let hari = hari_ini();
    let h = hitung_denda_tagihan(&state.db, &row, hari).await;
    let bentuk = bentuk_denda(&row).bentuk();

    Ok((
        StatusCode::OK,
        Json(json!({
            "data": {
                "tipe": h.tipe,
                "bentuk": bentuk,
                "berjalan": bentuk == "persen",
                "pokok": row.pokok,
                "jatuh_tempo": row.jatuh_tempo,
                "tanggal_acuan": hari.to_string(),
                "hari_terlambat": h.hari_terlambat,
                "masa_tenggang": h.masa_tenggang,
                "hari_denda": h.hari_denda,
                "denda": h.denda,
                "denda_sebelum_maaf": h.denda_sebelum_maaf,
                "dimaafkan": h.dimaafkan,
                "ada_pemaafan": h.dimaafkan > 0,
                "plafon": h.plafon,
                "sisa_hari_ke_plafon": h.sisa_hari_ke_plafon,
                "total": row.pokok + h.denda,
                "status": row.status,
                "berhenti": h.berhenti,
                "alasan_berhenti": h.alasan_berhenti
            }
        })),
    ))
}

pub(crate) async fn ambil_terlihat(
    state: &AppState,
    pengguna: &Pengguna,
    id: i64,
) -> Result<BarisTagihan, (StatusCode, Json<Value>)> {
    let mut sql = String::from(SQL_TAGIHAN);
    match pengguna.user.peran.as_str() {
        "pemilik" | "pengelola" => sql.push_str(&format!(" WHERE t.id = {id}")),
        _ => sql.push_str(&format!(
            " WHERE t.id = {id} AND ko.penghuni_id = {}",
            pengguna.user.penghuni_id.unwrap_or(0)
        )),
    }
    let row: Option<BarisTagihan> = sqlx::query_as(crate::sql_aman(sql))
        .fetch_optional(&state.db)
        .await
        .map_err(galat_server)?;
    row.ok_or((
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "Tagihan tidak ditemukan." })),
    ))
}

/// Hasil `PencatatPembayaran::catat` — dipakai endpoint manual dan webhook
/// gateway, supaya aturan uang (kunci baris, sisa, total beku, status) hanya
/// punya satu salinan.
pub(crate) struct PembayaranDicatat {
    pub(crate) pembayaran_id: i64,
    pub(crate) status_sebelum: String,
    pub(crate) status_sesudah: String,
    pub(crate) total: i64,
    pub(crate) dibayar: i64,
    pub(crate) sisa: i64,
}

pub(crate) enum TolakanPembayaran {
    TidakDitemukan,
    Dibatalkan,
    Lunas(i64),
    MelebihiSisa { jumlah: i64, sisa: i64 },
    Audit((StatusCode, Json<Value>)),
    Gagal(sqlx::Error),
}

/// Baris `transaksi_gateway` yang harus commit bersama pembayarannya; tanpa
/// ini notifikasi yang crash di antaranya bisa tercatat dua kali.
pub(crate) struct PenutupTransaksi<'a> {
    pub(crate) id: i64,
    pub(crate) transaction_id: Option<&'a str>,
    pub(crate) transaction_status: &'a str,
    pub(crate) fraud_status: Option<&'a str>,
    pub(crate) dibayar_pada: &'a str,
}

pub(crate) struct CatatPembayaran<'a> {
    pub(crate) tagihan_id: i64,
    pub(crate) jumlah: i64,
    pub(crate) metode: &'a str,
    pub(crate) sumber: &'a str,
    pub(crate) referensi: Option<&'a str>,
    pub(crate) catatan: Option<&'a str>,
    pub(crate) diterima_oleh: Option<i64>,
    pub(crate) pencatat: Option<i64>,
    pub(crate) tanggal: &'a str,
    pub(crate) aktor: Option<(i64, &'a str)>,
    pub(crate) total_beku: Option<i64>,
    pub(crate) terima_pada_batal: bool,
    pub(crate) transaksi: Option<PenutupTransaksi<'a>>,
}

async fn simpan_pembayaran(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    p: &CatatPembayaran<'_>,
    penerima: Option<i64>,
    catatan: Option<&str>,
) -> Result<i64, sqlx::Error> {
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO pembayaran (tagihan_id, jumlah, metode, sumber, referensi, \
                dicatat_oleh, diterima_oleh, tanggal_pembayaran, catatan, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8::date, $9, now() AT TIME ZONE 'Asia/Jakarta') RETURNING id",
    )
    .bind(p.tagihan_id)
    .bind(p.jumlah)
    .bind(p.metode)
    .bind(p.sumber)
    .bind(p.referensi)
    .bind(p.pencatat)
    .bind(penerima)
    .bind(p.tanggal)
    .bind(catatan)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

async fn tutup_transaksi(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    t: &PenutupTransaksi<'_>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE transaksi_gateway SET status = 'dibayar', transaction_id = $1, \
                transaction_status = $2, fraud_status = $3, dibayar_pada = $4::timestamp, \
                updated_at = now() WHERE id = $5 AND status <> 'dibayar'",
    )
    .bind(t.transaction_id)
    .bind(t.transaction_status)
    .bind(t.fraud_status)
    .bind(t.dibayar_pada)
    .bind(t.id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn catat_pembayaran(
    state: &AppState,
    p: CatatPembayaran<'_>,
) -> Result<PembayaranDicatat, TolakanPembayaran> {
    let mut tx = state.db.begin().await.map_err(TolakanPembayaran::Gagal)?;
    // Webhook settlement dan expire harus antre pada baris gateway yang sama
    // dengan pencatatan uang. Tanpa ini expire dapat menyelip setelah cabang
    // "tagihan sudah lunas" rollback, tetapi sebelum fallback menandai gateway.
    if let Some(t) = &p.transaksi {
        sqlx::query("SELECT id FROM transaksi_gateway WHERE id = $1 FOR UPDATE")
            .bind(t.id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(TolakanPembayaran::Gagal)?
            .ok_or(TolakanPembayaran::TidakDitemukan)?;
    }
    // Baca ulang dengan kunci: dua pembayaran bersamaan sama-sama membaca
    // sisa lama tanpa ini. FOR UPDATE OF t hanya baris tagihan, bukan join.
    let terkunci: Option<(String, i64, Option<String>)> = sqlx::query_as(
        "SELECT t.status, t.pokok::bigint, t.total_final::text \
         FROM tagihan t WHERE t.id = $1 FOR UPDATE OF t",
    )
    .bind(p.tagihan_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(TolakanPembayaran::Gagal)?;
    let Some((status_sebelum, pokok, total_final)) = terkunci else {
        return Err(TolakanPembayaran::TidakDitemukan);
    };
    // Snapshot BARU setelah kunci didapat. Subquery SUM di SELECT yang sama
    // memakai snapshot sebelum lock menunggu, sehingga dua pembayaran serentak
    // sama-sama melihat nol dan keduanya diterima (uji-balapan-t5).
    let dibayar: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(jumlah), 0)::bigint FROM pembayaran WHERE tagihan_id = $1",
    )
    .bind(p.tagihan_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(TolakanPembayaran::Gagal)?;

    let penerima = p.diterima_oleh.or({
        if p.metode == "tunai" {
            p.pencatat
        } else {
            None
        }
    });

    // K-19: uang yang terlanjur masuk untuk tagihan batal tetap dicatat, dan
    // status tagihan tidak disentuh — batal tetap batal.
    if status_sebelum == STATUS_DIBATALKAN {
        if !p.terima_pada_batal {
            return Err(TolakanPembayaran::Dibatalkan);
        }
        let catatan = format!(
            "{} - perlu tindakan: tagihan sudah dibatalkan.",
            p.catatan.unwrap_or("")
        );
        let pembayaran_id = simpan_pembayaran(&mut tx, &p, penerima, Some(catatan.trim()))
            .await
            .map_err(TolakanPembayaran::Gagal)?;
        catat_entitas_aktor(
            &mut tx,
            p.aktor,
            "tagihan.bayar",
            "tagihan",
            p.tagihan_id,
            Some(json!({ "status": status_sebelum, "dibayar": dibayar })),
            &json!({
                "status": status_sebelum, "dibayar": dibayar + p.jumlah,
                "pembayaran_id": pembayaran_id, "jumlah": p.jumlah,
                "metode": p.metode, "diterima_oleh": penerima,
                "tanggal_pembayaran": p.tanggal, "perlu_tindakan": true,
            }),
        )
        .await
        .map_err(TolakanPembayaran::Audit)?;
        if let Some(t) = &p.transaksi {
            tutup_transaksi(&mut tx, t)
                .await
                .map_err(TolakanPembayaran::Gagal)?;
        }
        tx.commit().await.map_err(TolakanPembayaran::Gagal)?;
        return Ok(PembayaranDicatat {
            pembayaran_id,
            status_sebelum: status_sebelum.clone(),
            status_sesudah: status_sebelum,
            total: 0,
            dibayar: dibayar + p.jumlah,
            sisa: 0,
        });
    }

    // Total dibebankan: total beku (K-20) atau total_final tagihan, selain itu
    // pokok + denda hari ini (denda pada tanggal sistem, bukan tanggal bayar).
    let total = match p.total_beku {
        Some(t) => t,
        None => match total_final.as_deref().and_then(|t| t.parse::<i64>().ok()) {
            Some(t) => t,
            None => {
                let sql = format!("{SQL_TAGIHAN} WHERE t.id = $1");
                let row: BarisTagihan = sqlx::query_as(crate::sql_aman(sql))
                    .bind(p.tagihan_id)
                    .fetch_one(&state.db)
                    .await
                    .map_err(TolakanPembayaran::Gagal)?;
                pokok
                    + hitung_denda_tagihan(&state.db, &row, hari_ini())
                        .await
                        .denda
            }
        },
    };
    let sisa = total - dibayar;
    if sisa <= 0 {
        if let Some(t) = &p.transaksi {
            tutup_transaksi(&mut tx, t)
                .await
                .map_err(TolakanPembayaran::Gagal)?;
            tx.commit().await.map_err(TolakanPembayaran::Gagal)?;
        }
        return Err(TolakanPembayaran::Lunas(dibayar));
    }
    if p.jumlah > sisa {
        if let Some(t) = &p.transaksi {
            tutup_transaksi(&mut tx, t)
                .await
                .map_err(TolakanPembayaran::Gagal)?;
            tx.commit().await.map_err(TolakanPembayaran::Gagal)?;
        }
        return Err(TolakanPembayaran::MelebihiSisa {
            jumlah: p.jumlah,
            sisa,
        });
    }

    let pembayaran_id = simpan_pembayaran(&mut tx, &p, penerima, p.catatan)
        .await
        .map_err(TolakanPembayaran::Gagal)?;

    let dibayar_baru = dibayar + p.jumlah;
    let sisa_baru = total - dibayar_baru;
    let status_sesudah = if sisa_baru <= 0 {
        STATUS_LUNAS
    } else {
        STATUS_SEBAGIAN
    };
    // Dibekukan tepat sekali saat lunas: tanpa ini "total" turun menjadi pokok
    // saja sementara "dibayar" tetap pokok + denda.
    if status_sesudah == STATUS_LUNAS {
        sqlx::query(
            "UPDATE tagihan SET status = $1, total_final = $2, updated_at = now() WHERE id = $3",
        )
        .bind(status_sesudah)
        .bind(total)
        .bind(p.tagihan_id)
        .execute(&mut *tx)
        .await
        .map_err(TolakanPembayaran::Gagal)?;
    } else {
        sqlx::query("UPDATE tagihan SET status = $1, updated_at = now() WHERE id = $2")
            .bind(status_sesudah)
            .bind(p.tagihan_id)
            .execute(&mut *tx)
            .await
            .map_err(TolakanPembayaran::Gagal)?;
    }

    catat_entitas_aktor(
        &mut tx,
        p.aktor,
        "tagihan.bayar",
        "tagihan",
        p.tagihan_id,
        Some(json!({ "status": status_sebelum, "dibayar": dibayar, "sisa": sisa })),
        &json!({
            "status": status_sesudah, "dibayar": dibayar_baru, "sisa": sisa_baru,
            "pembayaran_id": pembayaran_id, "jumlah": p.jumlah,
            "metode": p.metode, "diterima_oleh": penerima, "tanggal_pembayaran": p.tanggal,
        }),
    )
    .await
    .map_err(TolakanPembayaran::Audit)?;
    if let Some(t) = &p.transaksi {
        tutup_transaksi(&mut tx, t)
            .await
            .map_err(TolakanPembayaran::Gagal)?;
    }
    tx.commit().await.map_err(TolakanPembayaran::Gagal)?;

    Ok(PembayaranDicatat {
        pembayaran_id,
        status_sebelum,
        status_sesudah: status_sesudah.to_string(),
        total,
        dibayar: dibayar_baru,
        sisa: sisa_baru,
    })
}

/// POST /api/tagihan/{id}/pembayaran — catat uang (wewenang catat_pembayaran).
pub async fn bayar(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "catat_pembayaran").await?;

    // Validasi tanpa data tagihan (aturan bersisa di dalam kunci baris).
    let jumlah = bodi["jumlah"]
        .as_i64()
        .ok_or_else(|| galat_bidang("Jumlah pembayaran wajib diisi.", "jumlah"))?;
    if bodi["jumlah"].as_f64().is_some() && bodi["jumlah"].as_i64().is_none() {
        return Err(galat_bidang(
            "Jumlah pembayaran harus bilangan bulat rupiah, tanpa desimal atau titik.",
            "jumlah",
        ));
    }
    if jumlah < 1 {
        return Err(galat_bidang(
            "Jumlah pembayaran harus lebih dari nol.",
            "jumlah",
        ));
    }
    let tanggal_s = bodi["tanggal_pembayaran"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if tanggal_s.is_empty() {
        return Err(galat_bidang(
            "Tanggal pembayaran wajib diisi.",
            "tanggal_pembayaran",
        ));
    }
    NaiveDate::parse_from_str(&tanggal_s, "%Y-%m-%d").map_err(|_| {
        galat_bidang(
            "Format tanggal pembayaran harus YYYY-MM-DD.",
            "tanggal_pembayaran",
        )
    })?;
    let hari = hari_ini().to_string();
    if tanggal_s > hari {
        return Err(galat_bidang(
            &format!("Tanggal pembayaran tidak boleh di masa depan. Hari ini {hari}."),
            "tanggal_pembayaran",
        ));
    }
    let metode = bodi["metode"]
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if metode.is_empty() {
        return Err(galat_bidang("Metode pembayaran wajib dipilih.", "metode"));
    }
    if !["tunai", "transfer", "qris", "gateway"].contains(&metode.as_str()) {
        return Err(galat_bidang(
            "Metode pembayaran harus salah satu dari: tunai, transfer, qris, gateway.",
            "metode",
        ));
    }
    let referensi = bodi["referensi"].as_str().map(|s| s.trim().to_string());
    if referensi.as_deref().is_some_and(|r| r.len() > 100) {
        return Err(galat_bidang(
            "Nomor referensi terlalu panjang (maksimal 100 karakter).",
            "referensi",
        ));
    }
    let catatan = bodi["catatan"].as_str().map(|s| s.trim().to_string());
    if catatan.as_deref().is_some_and(|c| c.len() > 255) {
        return Err(galat_bidang(
            "Catatan terlalu panjang (maksimal 255 karakter).",
            "catatan",
        ));
    }
    let diterima_oleh = match bodi["diterima_oleh"].as_i64() {
        Some(u) => {
            let ada: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE id = $1")
                .bind(u)
                .fetch_optional(&state.db)
                .await
                .map_err(galat_server)?;
            if ada.is_none() {
                return Err(galat_bidang(
                    "Akun penerima uang tidak ditemukan.",
                    "diterima_oleh",
                ));
            }
            Some(u)
        }
        None => None,
    };
    // Tunai: orang yang mencatat uangnya sendiri adalah kasus paling umum —
    // diisi otomatis, bukan ditolak.
    let penerima = diterima_oleh.or({
        if metode == "tunai" {
            Some(pengguna.user.id)
        } else {
            None
        }
    });
    if metode == "tunai" && penerima.is_none() {
        return Err(galat_bidang(
            "Pembayaran tunai harus menyebut siapa yang menerima uangnya, supaya setoran yang masih di tangan pengelola bisa dilacak.",
            "diterima_oleh",
        ));
    }

    let hasil = catat_pembayaran(
        &state,
        CatatPembayaran {
            tagihan_id: id,
            jumlah,
            metode: &metode,
            sumber: "dicatat_pemilik",
            referensi: referensi.as_deref(),
            catatan: catatan.as_deref(),
            diterima_oleh: penerima,
            pencatat: Some(pengguna.user.id),
            tanggal: &tanggal_s,
            aktor: Some((pengguna.user.id, pengguna.user.name.as_str())),
            total_beku: None,
            terima_pada_batal: false,
            transaksi: None,
        },
    )
    .await
    .map_err(|tolak| match tolak {
        TolakanPembayaran::TidakDitemukan => (
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Tagihan tidak ditemukan." })),
        ),
        TolakanPembayaran::Dibatalkan => galat_bidang(
            "Tagihan ini dibatalkan. Pembayaran tidak dapat dicatat untuk tagihan yang dibatalkan.",
            "jumlah",
        ),
        TolakanPembayaran::Lunas(dibayar) => galat_bidang(
            &format!(
                "Tagihan ini sudah lunas (dibayar {}). Tidak ada sisa yang bisa dibayar.",
                format_rp(dibayar)
            ),
            "jumlah",
        ),
        TolakanPembayaran::MelebihiSisa { jumlah, sisa } => galat_bidang(
            &format!(
                "Pembayaran {} melebihi sisa tagihan {}. Kelebihan bayar tidak disimpan sebagai saldo.",
                format_rp(jumlah),
                format_rp(sisa)
            ),
            "jumlah",
        ),
        TolakanPembayaran::Audit(e) => e,
        TolakanPembayaran::Gagal(e) => galat_server(e),
    })?;

    let pembayaran_id = hasil.pembayaran_id;
    let status_sebelum = hasil.status_sebelum;
    let status_sesudah = hasil.status_sesudah;
    let total = hasil.total;
    let dibayar_baru = hasil.dibayar;
    let sisa_baru = hasil.sisa;

    // Respons: pembayaran + ringkasan status + tagihan segar.
    let row = ambil_terlihat(&state, &pengguna, id).await?;
    let pembayaran = muat_pembayaran(&state.db, std::slice::from_ref(&row), true)
        .await?
        .into_iter()
        .next()
        .unwrap_or_default();
    let baris_pembayaran = pembayaran
        .iter()
        .find(|p| p["id"].as_i64() == Some(pembayaran_id))
        .cloned()
        .unwrap_or(Value::Null);
    let rincian = muat_rincian(&state.db, std::slice::from_ref(&row))
        .await?
        .into_iter()
        .next()
        .unwrap_or_default();
    let tagihan = tagihan_json(
        &state.db,
        &row,
        hari_ini(),
        &rincian,
        Some(&pembayaran),
        true,
        true,
    )
    .await;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": {
                "pembayaran": baris_pembayaran,
                "status_sebelum": status_sebelum,
                "status_sesudah": status_sesudah,
                "total": total, "dibayar": dibayar_baru, "sisa": sisa_baru,
                "tagihan": tagihan,
            },
            "meta": {
                "tanggal_acuan": hari_ini().to_string(), "simulasi": crate::simulasi::aktif(), "demo_mode": demo_mode()
            }
        })),
    )
        .into_response())
}

/// POST /api/tagihan/{id}/batal — batalkan yang salah terbit (REV-FIN-02).
pub async fn batal(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    wewenang(&state, &pengguna, "terbitkan_tagihan").await?;

    let alasan = bodi["alasan"].as_str().map(|s| s.to_string());
    let Some(alasan) = alasan else {
        return Err(galat_bidang(
            "Sebutkan alasan pembatalan tagihan ini.",
            "alasan",
        ));
    };
    if alasan.len() < 5 {
        return Err(galat_bidang(
            "Alasan pembatalan terlalu pendek. Jelaskan sedikitnya lima karakter.",
            "alasan",
        ));
    }
    if alasan.len() > 500 {
        return Err(galat_bidang(
            "Alasan pembatalan terlalu panjang (maksimal 500 karakter).",
            "alasan",
        ));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let terkunci: Option<(String,)> =
        sqlx::query_as("SELECT status FROM tagihan WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(galat_server)?;
    let Some((status,)) = terkunci else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Tagihan tidak ditemukan." })),
        ));
    };
    // SUM dibaca SETELAH lock didapat, di statement terpisah: snapshot di
    // dalam SELECT ... FOR UPDATE diambil sebelum lock menunggu (sama dengan
    // catat_pembayaran di atas).
    let dibayar: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(jumlah), 0)::bigint FROM pembayaran WHERE tagihan_id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(galat_server)?;

    if status == STATUS_DIBATALKAN {
        return Err(galat_bidang(
            "Tagihan ini sudah dibatalkan. Periode itu sudah bebas dan bisa diterbitkan ulang.",
            "alasan",
        ));
    }
    // Uang yang sudah masuk tidak boleh menggantung tanpa tagihan.
    if dibayar != 0 {
        return Err(galat_bidang(
            &format!(
                "Tagihan ini sudah menerima pembayaran {}, jadi tidak bisa dibatalkan. Tarik dulu pembayarannya lewat tombol pembalik, baru batalkan tagihannya.",
                format_rp(dibayar)
            ),
            "alasan",
        ));
    }

    sqlx::query(
        "UPDATE tagihan SET status = 'dibatalkan', alasan_batal = $1, dibatalkan_oleh = $2, \
                dibatalkan_pada = now(), total_final = NULL, updated_at = now() WHERE id = $3",
    )
    .bind(&alasan)
    .bind(pengguna.user.id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    catat_entitas(
        &mut tx,
        &pengguna,
        "tagihan.batal",
        "tagihan",
        id,
        Some(json!({ "status": status, "pokok": 0, "jatuh_tempo": null })),
        &json!({ "status": STATUS_DIBATALKAN, "alasan": alasan }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    let row = ambil_terlihat(&state, &pengguna, id).await?;
    let rincian = muat_rincian(&state.db, std::slice::from_ref(&row))
        .await?
        .into_iter()
        .next()
        .unwrap_or_default();
    let data = tagihan_json(&state.db, &row, hari_ini(), &rincian, None, true, false).await;
    Ok((StatusCode::OK, Json(json!({ "data": data }))).into_response())
}

/// POST /api/tagihan/{id}/maaf-denda — pemaafan denda (REV-FIN-07), pemilik.
pub async fn maaf_denda(
    State(state): State<AppState>,
    pengguna: Pengguna,
    Path(id): Path<i64>,
    Json(bodi): Json<Value>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    peran(&pengguna, &["pemilik"])?;

    let jumlah = bodi["jumlah"].as_i64().ok_or_else(|| {
        galat_bidang(
            "Sebutkan berapa rupiah denda yang dimaafkan. Isi 0 untuk membatalkan pemaafan.",
            "jumlah",
        )
    })?;
    if jumlah < 0 {
        return Err(galat_bidang(
            "Jumlah yang dimaafkan tidak boleh negatif.",
            "jumlah",
        ));
    }
    let alasan = bodi["alasan"].as_str().map(|s| s.trim().to_string());
    if jumlah > 0 && alasan.as_deref().unwrap_or("").is_empty() {
        return Err(galat_bidang("Sebutkan alasan pemaafan dendanya.", "alasan"));
    }
    if alasan.as_deref().is_some_and(|a| a.len() > 500) {
        return Err(galat_bidang(
            "Alasan pemaafan terlalu panjang (maksimal 500 karakter).",
            "alasan",
        ));
    }

    let mut tx = state.db.begin().await.map_err(galat_server)?;
    let terkunci: Option<(String, i64)> = sqlx::query_as(
        "SELECT t.status, t.denda_dimaafkan::bigint FROM tagihan t WHERE t.id = $1 FOR UPDATE OF t",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(galat_server)?;
    let Some((status, sebelum)) = terkunci else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Tagihan tidak ditemukan." })),
        ));
    };
    if status == STATUS_DIBATALKAN {
        return Err(galat_bidang(
            "Tagihan ini dibatalkan dan tidak menagih denda apa pun, jadi tidak ada denda yang bisa dimaafkan. Terbitkan tagihan baru bila memang perlu.",
            "jumlah",
        ));
    }

    sqlx::query(
        "UPDATE tagihan SET denda_dimaafkan = $1, alasan_maaf_denda = $2, \
                denda_dimaafkan_oleh = $3, \
                denda_dimaafkan_pada = CASE WHEN $1 > 0 THEN now() ELSE NULL END, \
                updated_at = now() WHERE id = $4",
    )
    .bind(jumlah)
    .bind(if jumlah > 0 { alasan.clone() } else { None })
    .bind(if jumlah > 0 {
        Some(pengguna.user.id)
    } else {
        None
    })
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(galat_server)?;

    catat_entitas(
        &mut tx,
        &pengguna,
        if jumlah > 0 {
            "denda.maafkan"
        } else {
            "denda.maaf-batal"
        },
        "tagihan",
        id,
        Some(json!({ "denda_dimaafkan": sebelum, "denda": 0 })),
        &json!({ "denda_dimaafkan": jumlah, "alasan": if jumlah > 0 { alasan.clone() } else { None } }),
    )
    .await?;
    tx.commit().await.map_err(galat_server)?;

    let row = ambil_terlihat(&state, &pengguna, id).await?;
    let rincian = muat_rincian(&state.db, std::slice::from_ref(&row))
        .await?
        .into_iter()
        .next()
        .unwrap_or_default();
    let pembayaran = muat_pembayaran(&state.db, std::slice::from_ref(&row), true)
        .await?
        .into_iter()
        .next()
        .unwrap_or_default();
    let data = tagihan_json(
        &state.db,
        &row,
        hari_ini(),
        &rincian,
        Some(&pembayaran),
        false,
        true,
    )
    .await;
    Ok((StatusCode::OK, Json(json!({ "data": data }))).into_response())
}

fn urlencoded(s: &str) -> Vec<(String, String)> {
    s.split('&')
        .filter(|bagian| !bagian.is_empty())
        .map(|bagian| {
            let (k, v) = bagian.split_once('=').unwrap_or((bagian, ""));
            (decode(k), decode(v))
        })
        .collect()
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
