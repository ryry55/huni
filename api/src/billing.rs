//! Kalkulator port — Laravel `Domain\Billing\Kalkulator` parity.
//!
//! Tidak menyentuh basis data/HTTP: semua masukan primitif, keluaran rupiah
//! bulat. Inilah satu-satunya tempat pembulatan dan penjepitan tanggal
//! terjadi (seam 1). Aturan uang: hitung eksak → bulatkan half-up → simpan
//! hasil bulat → jumlahkan baris yang sudah bulat.

/// Pembagian bulat half-up tanpa float: sisa dibandingkan setengah penyebut.
/// `round(a/b)` menyentuh float dan bisa meleset satu rupiah pada pokok besar.
fn bagi_bulat_half_up(pembilang: i64, penyebut: i64) -> i64 {
    let hasil = pembilang / penyebut;
    let sisa = pembilang % penyebut;
    if sisa * 2 >= penyebut {
        hasil + 1
    } else {
        hasil
    }
}

/// "1.00" → 100, "30" → 3000, "1.5" → 150 — persentase diurai sebagai teks,
/// bukan float (1,15% → 1.1499999… meleset satu rupiah pada pokok besar).
fn persen_ke_ratusan(teks: &str) -> i64 {
    let (bulat, desimal) = teks.split_once('.').unwrap_or((teks, ""));
    let bulat: i64 = bulat.parse().unwrap_or(0);
    // Dua digit desimal diambil apa adanya; "1.5" → 50, "1.05" → 5.
    let desimal: String = desimal.chars().take(2).collect();
    let puluhan: i64 = if desimal.is_empty() {
        0
    } else {
        desimal.parse().unwrap_or(0) * 10i64.pow(2 - desimal.len() as u32)
    };
    bulat * 100 + puluhan
}

/// Sewa bulan pertama dengan prorata (R-01). Hari masuk ikut dihitung:
/// masuk tanggal 31 di bulan 31 hari = hari_tinggal 1, bukan 0.
/// Titik batas: hari_tinggal = hari_dalam_bulan → **persis** tarif penuh.
pub fn hitung_sewa_bulan_pertama(tarif: i64, hari_tinggal: i64, hari_dalam_bulan: i64) -> i64 {
    assert!(hari_dalam_bulan > 0, "hari_dalam_bulan harus > 0");
    assert!(
        (1..=hari_dalam_bulan).contains(&hari_tinggal),
        "hari_tinggal harus 1..={hari_dalam_bulan}, diterima {hari_tinggal}"
    );
    if hari_tinggal == hari_dalam_bulan {
        return tarif;
    }
    bagi_bulat_half_up(tarif * hari_tinggal, hari_dalam_bulan)
}

/// Sewa satu periode menurut satuan (T16) — dispatcher, bukan rumus baru.
/// `bulanan` = prorata R-01; `mingguan` = tarif × hari / 7 half-up;
/// `harian` = tarif × hari.
pub fn hitung_sewa(satuan: &str, tarif: i64, hari_ditagih: i64, hari_dalam_bulan: i64) -> i64 {
    assert!(hari_dalam_bulan > 0);
    assert!((1..=hari_dalam_bulan).contains(&hari_ditagih));
    assert!(tarif >= 0);
    match satuan {
        "bulanan" => hitung_sewa_bulan_pertama(tarif, hari_ditagih, hari_dalam_bulan),
        "mingguan" => bagi_bulat_half_up(tarif * hari_ditagih, 7),
        "harian" => tarif * hari_ditagih,
        lain => panic!("Satuan sewa \"{lain}\" tidak dikenal."),
    }
}

/// Parameter denda persen (R-03) — primitif, bukan model, supaya bisa diuji
/// tanpa basis data dan dipakai snapshot tagihan mau pun kebijakan terkini.
pub struct ParameterDenda {
    pub tarif_persen: String,
    pub plafon_persen: String,
    pub masa_tenggang: i64,
}

/// Denda keterlambatan (R-03) — dijalankan SEKALI JALAN, bukan diakumulasi
/// per hari (selisih pembulatan menumpuk). Persen dalam seperseratus:
/// pembagi 100 × 100 = 10.000.
pub fn hitung_denda(pokok: i64, hari_terlambat: i64, p: &ParameterDenda) -> i64 {
    assert!(pokok >= 0);
    let tenggang = p.masa_tenggang;
    assert!(tenggang >= 0);
    if hari_terlambat <= tenggang {
        return 0;
    }
    let tarif_ratusan = persen_ke_ratusan(&p.tarif_persen);
    let plafon_ratusan = persen_ke_ratusan(&p.plafon_persen);
    let mut hari_denda = hari_terlambat - tenggang;
    // Denda tak mungkin melebihi plafon: potong hari di titik plafon — juga
    // mencegah perkalian meluap pada pokok besar bertahun-tahun.
    if tarif_ratusan > 0 {
        let hari_sampai_plafon = (plafon_ratusan + tarif_ratusan - 1) / tarif_ratusan;
        hari_denda = hari_denda.min(hari_sampai_plafon);
    }
    let denda = bagi_bulat_half_up(pokok * hari_denda * tarif_ratusan, 10_000);
    let plafon = bagi_bulat_half_up(pokok * plafon_ratusan, 10_000);
    denda.min(plafon)
}

/// Batas atas denda — angka plafon yang tak terlihat membuat penghuni mengira
/// denda bisa naik tanpa batas.
pub fn plafon_denda(pokok: i64, p: &ParameterDenda) -> i64 {
    assert!(pokok >= 0);
    bagi_bulat_half_up(pokok * persen_ke_ratusan(&p.plafon_persen), 10_000)
}

/// Jumlah bulan keterlambatan, dibulatkan ke atas — 1 hari = "telat sebulan"
/// (cara pikir pemilik kos). 30 = panjang bulan rata-rata, didokumentasikan
/// sebagai keputusan.
pub fn bulan_terlambat(hari_denda: i64) -> i64 {
    if hari_denda <= 0 {
        return 0;
    }
    (hari_denda + 29) / 30
}

/// Bentuk denda yang dipilih pemilik (T17) — satu tempat arti tiap bentuk.
#[derive(Clone)]
pub enum DendaTerpilih {
    PersenHarian {
        persen: String,
        plafon_persen: String,
        masa_tenggang: i64,
    },
    PersenBulanan {
        persen: String,
        plafon_persen: String,
        masa_tenggang: i64,
    },
    NominalTetap {
        nominal: i64,
    },
    TanpaDenda,
}

impl DendaTerpilih {
    /// `DendaTerpilih::dariNilai` parity — dari baris kebijakan kos.
    pub fn dari_nilai(
        nilai: &str,
        persen: Option<String>,
        plafon_persen: Option<String>,
        masa_tenggang: i64,
        nominal: i64,
    ) -> Self {
        let persen = persen.unwrap_or_default();
        let plafon_persen = plafon_persen.unwrap_or_default();
        match nilai {
            "tanpa_denda" => Self::TanpaDenda,
            "nominal_tetap" => Self::NominalTetap { nominal },
            "persen_bulanan" => Self::PersenBulanan {
                persen,
                plafon_persen,
                masa_tenggang,
            },
            "persen_harian" => Self::PersenHarian {
                persen,
                plafon_persen,
                masa_tenggang,
            },
            lain => panic!("Bentuk denda tidak dikenal: {lain}"),
        }
    }

    pub fn bentuk(&self) -> &'static str {
        match self {
            Self::PersenHarian { .. } | Self::PersenBulanan { .. } => "persen",
            Self::NominalTetap { .. } => "nominal",
            Self::TanpaDenda => "tanpa",
        }
    }

    pub fn berplafon(&self) -> bool {
        matches!(self, Self::PersenHarian { .. } | Self::PersenBulanan { .. })
    }

    fn parameter(&self) -> ParameterDenda {
        match self {
            Self::PersenHarian {
                persen,
                plafon_persen,
                masa_tenggang,
            }
            | Self::PersenBulanan {
                persen,
                plafon_persen,
                masa_tenggang,
            } => ParameterDenda {
                tarif_persen: persen.clone(),
                plafon_persen: plafon_persen.clone(),
                masa_tenggang: *masa_tenggang,
            },
            _ => ParameterDenda {
                tarif_persen: "0".into(),
                plafon_persen: "0".into(),
                masa_tenggang: 0,
            },
        }
    }
}

/// Denda menurut bentuk (T17) — dispatcher; cabang persen_harian memanggil
/// `hitung_denda` apa adanya.
pub fn hitung_denda_menurut(denda: &DendaTerpilih, pokok: i64, hari_terlambat: i64) -> i64 {
    assert!(pokok >= 0);
    let tenggang = match denda {
        DendaTerpilih::PersenHarian { masa_tenggang, .. }
        | DendaTerpilih::PersenBulanan { masa_tenggang, .. } => *masa_tenggang,
        DendaTerpilih::NominalTetap { .. } | DendaTerpilih::TanpaDenda => 0,
    };
    if hari_terlambat <= tenggang {
        return 0;
    }
    match denda {
        DendaTerpilih::TanpaDenda => 0,
        DendaTerpilih::NominalTetap { nominal } => {
            nominal * bulan_terlambat(hari_terlambat - tenggang)
        }
        DendaTerpilih::PersenBulanan {
            persen,
            plafon_persen,
            ..
        } => {
            let bulan = bulan_terlambat(hari_terlambat - tenggang);
            let tarif_ratusan = persen_ke_ratusan(persen);
            let plafon_ratusan = persen_ke_ratusan(plafon_persen);
            let denda = bagi_bulat_half_up(pokok * bulan * tarif_ratusan, 10_000);
            let plafon = bagi_bulat_half_up(pokok * plafon_ratusan, 10_000);
            denda.min(plafon)
        }
        DendaTerpilih::PersenHarian { .. } => {
            hitung_denda(pokok, hari_terlambat, &denda.parameter())
        }
    }
}

/// Plafon menurut bentuk: `None` = tak berplafon (nominal tetap), bukan nol.
pub fn plafon_denda_menurut(denda: &DendaTerpilih, pokok: i64) -> Option<i64> {
    if !denda.berplafon() {
        return None;
    }
    Some(plafon_denda(pokok, &denda.parameter()))
}

/// Hari denda yang sudah berjalan, tanpa memandang plafon.
pub fn hari_denda(hari_terlambat: i64, masa_tenggang: i64) -> i64 {
    (hari_terlambat - masa_tenggang).max(0)
}

/// Hari hingga plafon tercapai: 1%/hari plafon 30% → 30 (hari denda ke-30
/// sudah kena plafon penuh). 0 bila tarif 0 (tak pernah tercapai).
pub fn hari_hingga_plafon(p: &ParameterDenda) -> i64 {
    let tarif_ratusan = persen_ke_ratusan(&p.tarif_persen);
    let plafon_ratusan = persen_ke_ratusan(&p.plafon_persen);
    if tarif_ratusan <= 0 {
        return 0;
    }
    (plafon_ratusan + tarif_ratusan - 1) / tarif_ratusan
}

/// Pada hari denda ke berapa plafon tercapai (1%/hari plafon 30% → 30):
/// dipakai menghitung sisa hari dan menjelaskan kapan denda berhenti.
pub fn selisih_hari(awal: chrono::NaiveDate, sampai: chrono::NaiveDate) -> i64 {
    // Eksak tanpa DST (Asia/Jakarta tak mengenal musim panas) — padanan
    // WaktuSistem::selisihHari intdiv(detik, 86_400).
    (sampai - awal).num_days()
}

/// Pola tagihan (K-14): `tanggal_1` (bawaan) atau `anniversary` —
/// yang tersimpan di `tagihan.periode` adalah AWAL SIKLUS, bukan selalu
/// tanggal 1. Masuk 31 Januari berarti siklus Februari mulai 28 Februari.
pub mod pola {
    use chrono::{Datelike, Duration, NaiveDate};

    pub const TANGGAL_1: &str = "tanggal_1";
    pub const ANNIVERSARY: &str = "anniversary";

    /// Pola dari baris kebijakan `pola_tagihan`; nilai kosong/tak dikenal
    /// berarti `tanggal_1` — kos yang belum menyentuh layar Kebijakan harus
    /// tetap menagih seperti sebelum fitur ini ada.
    pub fn dari(nilai: Option<&str>) -> &'static str {
        match nilai {
            Some(ANNIVERSARY) => ANNIVERSARY,
            _ => TANGGAL_1,
        }
    }

    fn hari_dalam_bulan(t: NaiveDate) -> i64 {
        let (tahun, bulan) = (t.year(), t.month());
        let (tahun_depan, bulan_depan) = if bulan == 12 {
            (tahun + 1, 1)
        } else {
            (tahun, bulan + 1)
        };
        let awal_lusa =
            NaiveDate::from_ymd_opt(tahun_depan, bulan_depan, 1).expect("tanggal valid");
        (awal_lusa - NaiveDate::from_ymd_opt(tahun, bulan, 1).expect("tanggal valid")).num_days()
    }

    /// Awal bulan yang memuat `acuan`.
    pub fn awal_bulan(acuan: NaiveDate) -> NaiveDate {
        NaiveDate::from_ymd_opt(acuan.year(), acuan.month(), 1).expect("tanggal valid")
    }

    /// Akhir bulan yang memuat `acuan`.
    pub fn akhir_bulan(acuan: NaiveDate) -> NaiveDate {
        awal_bulan(acuan) + Duration::days(hari_dalam_bulan(acuan) - 1)
    }

    /// Awal siklus untuk bulan yang memuat `acuan`. Anniversary: tanggal
    /// masuk dijepit ke hari-dalam-bulan (tanpa penjepitan, "tanggal 31" di
    /// Februari menggelinding ke 3 Maret).
    pub fn awal_siklus(pola: &str, tgl_masuk: NaiveDate, acuan: NaiveDate) -> NaiveDate {
        let bulan = awal_bulan(acuan);
        if pola != ANNIVERSARY {
            return bulan;
        }
        let hari = (tgl_masuk.day() as i64).min(hari_dalam_bulan(bulan));
        bulan + Duration::days(hari - 1)
    }

    /// Siklus paling awal yang boleh ditagih: tanggal masuk (anniversary)
    /// atau tanggal 1 bulan masuk (tanggal_1).
    pub fn siklus_pertama(pola: &str, tgl_masuk: NaiveDate) -> NaiveDate {
        if pola == ANNIVERSARY {
            tgl_masuk
        } else {
            awal_bulan(tgl_masuk)
        }
    }

    /// Tanggal terbit hanya boleh MENUNDA, tidak pernah memajukan: siklus
    /// yang mulai setelah tanggal terbit tetap terbit pada hari siklusnya —
    /// menerbitkan lebih awal berarti menagih sebelum penghuni menempati.
    pub fn tanggal_terbit(awal_siklus: NaiveDate, tanggal: Option<i64>) -> NaiveDate {
        let Some(tanggal) = tanggal else {
            return awal_siklus;
        };
        let hari = tanggal.min(hari_dalam_bulan(awal_siklus));
        let calon = awal_bulan(awal_siklus) + Duration::days(hari - 1);
        if calon < awal_siklus {
            awal_siklus
        } else {
            calon
        }
    }
}

/// Hari tinggal pada bulan masuk, termasuk hari masuk: masuk tanggal 31 di
/// bulan 31 hari = 1, bukan 0.
pub fn hari_tinggal(tgl_masuk: chrono::NaiveDate) -> i64 {
    let akhir = pola::akhir_bulan(tgl_masuk);
    (akhir - tgl_masuk).num_days() + 1
}

/// Jatuh tempo menurut cara (T16): `tanggal_masuk` dijepit ke akhir bulan
/// periode; `tanggal_tetap` dijepit hari-dalam-bulan; `akhir_bulan`.
/// Pada bulan masuk, jatuh tempo tidak boleh mendahului tanggal masuk —
/// tagihan "tanggal tetap 15" untuk penghuni yang masuk tanggal 16 akan
/// lahir sudah terlambat, dan denda berjalan sebelum ia berutang.
pub fn tanggal_jatuh_tempo_menurut(
    cara: &str,
    periode: chrono::NaiveDate,
    tgl_masuk: chrono::NaiveDate,
    tanggal_tetap: Option<i64>,
) -> chrono::NaiveDate {
    use chrono::{Datelike, Duration};
    let awal_bulan = pola::awal_bulan(periode);
    let mut jatuh_tempo = match cara {
        "tanggal_masuk" => {
            let hari = (tgl_masuk.day() as i64).min(pola::akhir_bulan(awal_bulan).day() as i64);
            awal_bulan + Duration::days(hari - 1)
        }
        "tanggal_tetap" => {
            let hari = (tanggal_tetap.unwrap_or(1)).min(pola::akhir_bulan(awal_bulan).day() as i64);
            awal_bulan + Duration::days(hari - 1)
        }
        "akhir_bulan" => pola::akhir_bulan(awal_bulan),
        lain => panic!("Cara jatuh tempo \"{lain}\" tidak dikenal."),
    };
    if awal_bulan.month() == tgl_masuk.month()
        && awal_bulan.year() == tgl_masuk.year()
        && jatuh_tempo < tgl_masuk
    {
        jatuh_tempo = tgl_masuk;
    }
    jatuh_tempo
}

/// Nama bulan Indonesia untuk label rincian (Laravel translatedFormat('F Y')).
pub fn nama_bulan(bulan: u32) -> &'static str {
    const NAMA: [&str; 12] = [
        "Januari",
        "Februari",
        "Maret",
        "April",
        "Mei",
        "Juni",
        "Juli",
        "Agustus",
        "September",
        "Oktober",
        "November",
        "Desember",
    ];
    NAMA[(bulan as usize - 1).min(11)]
}

/// Kelompok umur tunggakan (R-04) — batas inklusif kedua ujung: hari ke-30
/// masih 0-30, ke-31 sudah 31-60. Negatif = belum jatuh tempo (kelompok
/// tersendiri — orang yang belum waktunya bayar bukan penunggak).
pub fn kelompok_umur(hari_terlambat: i64) -> &'static str {
    if hari_terlambat < 0 {
        return "belum_jatuh_tempo";
    }
    if hari_terlambat <= 30 {
        return "0_30";
    }
    if hari_terlambat <= 60 {
        return "31_60";
    }
    "lebih_60"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Titik batas R-01: hari_tinggal = hari_dalam_bulan → tarif penuh persis.
    #[test]
    fn sewa_bulan_penuh_persis_tarif() {
        assert_eq!(hitung_sewa_bulan_pertama(1_000_000, 31, 31), 1_000_000);
        assert_eq!(hitung_sewa_bulan_pertama(1_000_000, 30, 30), 1_000_000);
    }

    /// Prorata 15/30 dan 17/31 (batas yang sudah diuji di Laravel).
    #[test]
    fn sewa_prorata() {
        assert_eq!(hitung_sewa_bulan_pertama(1_000_000, 15, 30), 500_000);
        // 1.000.000 × 17 / 31 = 548.387,09… → half-up 548.387
        assert_eq!(hitung_sewa_bulan_pertama(1_000_000, 17, 31), 548_387);
    }

    #[test]
    fn sewa_satuan_lain() {
        // mingguan: 350.000 × 31 / 7 = 1.550.000
        assert_eq!(hitung_sewa("mingguan", 350_000, 31, 31), 1_550_000);
        assert_eq!(hitung_sewa("harian", 50_000, 17, 31), 850_000);
    }

    #[test]
    fn hari_tinggal_bulan_masuk() {
        use chrono::NaiveDate;
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        // Masuk 31 Jan → 1 hari; masuk 28 Feb (2027, bukan kabisat) → 1 hari.
        assert_eq!(hari_tinggal(d("2027-01-31")), 1);
        assert_eq!(hari_tinggal(d("2027-02-28")), 1);
        assert_eq!(hari_tinggal(d("2027-03-15")), 17);
        assert_eq!(hari_tinggal(d("2027-03-01")), 31);
    }

    #[test]
    fn jatuh_tempo_bulan_masuk_dinaikkan() {
        use chrono::NaiveDate;
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        // Bulan masuk: tetap 15 < masuk 16 → dinaikkan ke 16 (bukan lahir telat).
        let jt = tanggal_jatuh_tempo_menurut(
            "tanggal_tetap",
            d("2027-09-01"),
            d("2027-09-16"),
            Some(15),
        );
        assert_eq!(jt, d("2027-09-16"));
        // Bulan berikutnya tetap tanggal 15.
        let jt = tanggal_jatuh_tempo_menurut(
            "tanggal_tetap",
            d("2027-10-01"),
            d("2027-09-16"),
            Some(15),
        );
        assert_eq!(jt, d("2027-10-15"));
        // tanggal_masuk: 31 dijepit ke 28 Februari.
        let jt =
            tanggal_jatuh_tempo_menurut("tanggal_masuk", d("2027-02-01"), d("2026-12-31"), None);
        assert_eq!(jt, d("2027-02-28"));
        // akhir_bulan.
        let jt = tanggal_jatuh_tempo_menurut("akhir_bulan", d("2027-02-10"), d("2027-01-05"), None);
        assert_eq!(jt, d("2027-02-28"));
    }

    #[test]
    fn pola_anniversary_dijepit() {
        use chrono::NaiveDate;
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        // Masuk 31 Jan → siklus Februari mulai 28 Feb.
        assert_eq!(
            pola::awal_siklus(pola::ANNIVERSARY, d("2027-01-31"), d("2027-02-10")),
            d("2027-02-28")
        );
        assert_eq!(
            pola::awal_siklus(pola::TANGGAL_1, d("2027-01-31"), d("2027-02-10")),
            d("2027-02-01")
        );
        // siklus pertama.
        assert_eq!(
            pola::siklus_pertama(pola::ANNIVERSARY, d("2027-03-15")),
            d("2027-03-15")
        );
        assert_eq!(
            pola::siklus_pertama(pola::TANGGAL_1, d("2027-03-15")),
            d("2027-03-01")
        );
        // tanggal terbit hanya menunda.
        assert_eq!(
            pola::tanggal_terbit(d("2027-03-15"), Some(5)),
            d("2027-03-15")
        );
        assert_eq!(
            pola::tanggal_terbit(d("2027-03-15"), Some(20)),
            d("2027-03-20")
        );
        // selisih hari eksak.
        assert_eq!(selisih_hari(d("2027-03-15"), d("2027-04-01")), 17);
        assert_eq!(selisih_hari(d("2027-03-15"), d("2027-03-14")), -1);
    }

    /// R-03: 1%/hari, plafon 30%, tenggang 7 — batas hari 7/8/30/37.
    #[test]
    fn denda_persen_harian_batas() {
        let p = ParameterDenda {
            tarif_persen: "1.00".into(),
            plafon_persen: "30".into(),
            masa_tenggang: 7,
        };
        assert_eq!(hitung_denda(1_000_000, 7, &p), 0); // belum lewat tenggang
        assert_eq!(hitung_denda(1_000_000, 8, &p), 10_000); // hari denda ke-1
        assert_eq!(hitung_denda(1_000_000, 30, &p), 230_000); // 23 hari
        assert_eq!(hitung_denda(1_000_000, 37, &p), 300_000); // plafon tercapai
        assert_eq!(hitung_denda(1_000_000, 100, &p), 300_000); // tak melebihi plafon
        assert_eq!(plafon_denda(1_000_000, &p), 300_000);
    }

    /// Persen diurai sebagai teks: "1.15" harus tepat 115 ratusan, bukan
    /// 114.99… dari float.
    #[test]
    fn persen_teks_bukan_float() {
        let p = ParameterDenda {
            tarif_persen: "1.15".into(),
            plafon_persen: "100".into(),
            masa_tenggang: 0,
        };
        // 1.000.000 × 1 × 115 / 10.000 = 11.500 — float 1.1499999 meleset.
        assert_eq!(hitung_denda(1_000_000, 1, &p), 11_500);
    }

    #[test]
    fn denda_persen_bulanan_dan_nominal() {
        let d = DendaTerpilih::PersenBulanan {
            persen: "5".into(),
            plafon_persen: "25".into(),
            masa_tenggang: 0,
        };
        // 1 hari = 1 bulan → 5% → 50.000
        assert_eq!(hitung_denda_menurut(&d, 1_000_000, 1), 50_000);
        // 61 hari = 3 bulan → 15%
        assert_eq!(hitung_denda_menurut(&d, 1_000_000, 61), 150_000);
        assert_eq!(plafon_denda_menurut(&d, 1_000_000), Some(250_000));

        let n = DendaTerpilih::NominalTetap { nominal: 50_000 };
        assert_eq!(hitung_denda_menurut(&n, 1_000_000, 1), 50_000);
        assert_eq!(hitung_denda_menurut(&n, 1_000_000, 45), 100_000); // 2 bulan
        assert_eq!(plafon_denda_menurut(&n, 1_000_000), None);
    }

    /// R-04 batas inklusif.
    #[test]
    fn kelompok_umur_batas() {
        assert_eq!(kelompok_umur(-1), "belum_jatuh_tempo");
        assert_eq!(kelompok_umur(0), "0_30");
        assert_eq!(kelompok_umur(30), "0_30");
        assert_eq!(kelompok_umur(31), "31_60");
        assert_eq!(kelompok_umur(60), "31_60");
        assert_eq!(kelompok_umur(61), "lebih_60");
    }

    /// Half-up murni: 0.5 ke atas.
    #[test]
    fn half_up() {
        assert_eq!(bagi_bulat_half_up(5, 10), 1);
        assert_eq!(bagi_bulat_half_up(4, 10), 0);
        assert_eq!(bagi_bulat_half_up(15, 10), 2);
    }
}
