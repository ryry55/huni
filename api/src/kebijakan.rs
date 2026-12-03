//! PilihanKebijakan port — satu sumber daftar nilai sah, label, dan matriks
//! kolom angka wajib (dipakai validasi, CHECK constraint, dan layar).

use serde_json::{Value, json};

pub const TIPE_SATUAN_SEWA: &str = "satuan_sewa";
pub const TIPE_JATUH_TEMPO: &str = "jatuh_tempo";
pub const TIPE_DENDA: &str = "denda";
pub const TIPE_POLA_TAGIHAN: &str = "pola_tagihan";
pub const TIPE_TANGGAL_TERBIT: &str = "tanggal_terbit";
pub const TIPE_NAMA_KOS: &str = "nama_kos";

pub const SATUAN_BULANAN: &str = "bulanan";
pub const SATUAN_MINGGUAN: &str = "mingguan";
pub const SATUAN_HARIAN: &str = "harian";

pub const JATUH_TEMPO_TANGGAL_MASUK: &str = "tanggal_masuk";
pub const JATUH_TEMPO_TANGGAL_TETAP: &str = "tanggal_tetap";
pub const JATUH_TEMPO_AKHIR_BULAN: &str = "akhir_bulan";

pub const DENDA_PERSEN_HARIAN: &str = "persen_harian";
pub const DENDA_PERSEN_BULANAN: &str = "persen_bulanan";
pub const DENDA_NOMINAL_TETAP: &str = "nominal_tetap";
pub const DENDA_TANPA_DENDA: &str = "tanpa_denda";

pub const POLA_TANGGAL_1: &str = "tanggal_1";
pub const POLA_ANNIVERSARY: &str = "anniversary";

pub const TERBIT_TANGGAL_TETAP: &str = "tanggal_tetap";

pub const MAKS_NAMA_KOS: usize = 60;

/// Pilihan sah per tipe, beserta label yang dibaca pemilik.
pub fn menu() -> Value {
    json!({
        TIPE_SATUAN_SEWA: {
            SATUAN_BULANAN: "Bulanan",
            SATUAN_MINGGUAN: "Mingguan",
            SATUAN_HARIAN: "Harian",
        },
        TIPE_JATUH_TEMPO: {
            JATUH_TEMPO_TANGGAL_MASUK: "Tanggal masuk",
            JATUH_TEMPO_TANGGAL_TETAP: "Tanggal tetap",
            JATUH_TEMPO_AKHIR_BULAN: "Akhir bulan",
        },
        TIPE_DENDA: {
            DENDA_PERSEN_HARIAN: "Persen per hari",
            DENDA_PERSEN_BULANAN: "Persen per bulan",
            DENDA_NOMINAL_TETAP: "Nominal tetap",
            DENDA_TANPA_DENDA: "Tanpa denda",
        },
        TIPE_POLA_TAGIHAN: {
            POLA_TANGGAL_1: "Tanggal 1",
            POLA_ANNIVERSARY: "Tanggal masuk (anniversary)",
        },
        TIPE_TANGGAL_TERBIT: {
            TERBIT_TANGGAL_TETAP: "Tanggal tetap",
        },
    })
}

pub fn tipe_tersedia() -> Vec<&'static str> {
    vec![
        TIPE_SATUAN_SEWA,
        TIPE_JATUH_TEMPO,
        TIPE_DENDA,
        TIPE_POLA_TAGIHAN,
        TIPE_TANGGAL_TERBIT,
        TIPE_NAMA_KOS,
    ]
}

pub fn label_tipe(tipe: &str) -> &'static str {
    match tipe {
        TIPE_SATUAN_SEWA => "Satuan sewa",
        TIPE_JATUH_TEMPO => "Tanggal jatuh tempo",
        TIPE_DENDA => "Denda keterlambatan",
        TIPE_POLA_TAGIHAN => "Pola tagihan",
        TIPE_TANGGAL_TERBIT => "Tanggal terbit",
        TIPE_NAMA_KOS => "Nama kos",
        _ => "",
    }
}

/// Tipe yang hanya boleh satu untuk seluruh kos (layar tak boleh mengirim
/// `kamar_id` untuk tipe ini — permintaannya ditolak 422).
pub fn tipe_global() -> Vec<&'static str> {
    vec![TIPE_POLA_TAGIHAN, TIPE_TANGGAL_TERBIT, TIPE_NAMA_KOS]
}

/// Tipe yang nilainya teks bebas (nama kos) — batas panjang, bukan `in`.
pub fn tipe_teks() -> Vec<&'static str> {
    vec![TIPE_NAMA_KOS]
}

pub fn maks_teks(tipe: &str) -> usize {
    if tipe == TIPE_NAMA_KOS {
        MAKS_NAMA_KOS
    } else {
        0
    }
}

/// Matriks "kolom angka mana yang wajib" per tipe+nilai — satu sumber yang
/// sama dengan CHECK constraint: salinan ketiga di JavaScript adalah salinan
/// yang paling sering tertinggal.
pub fn kolom_wajib(tipe: &str, nilai: &str) -> Vec<&'static str> {
    match (tipe, nilai) {
        (TIPE_TANGGAL_TERBIT, _) | (TIPE_JATUH_TEMPO, JATUH_TEMPO_TANGGAL_TETAP) => vec!["tanggal"],
        // Denda persen butuh tarif, plafon, dan tenggang sekaligus: tarif tanpa
        // plafon = denda tumbuh tanpa batas; plafon tanpa tarif = angka nol.
        (TIPE_DENDA, DENDA_PERSEN_HARIAN) | (TIPE_DENDA, DENDA_PERSEN_BULANAN) => {
            vec!["persen", "plafon_persen", "masa_tenggang"]
        }
        (TIPE_DENDA, DENDA_NOMINAL_TETAP) => vec!["nominal"],
        _ => Vec::new(),
    }
}

/// `kolomAngka` parity: wajib + terlarang + batas/teks kolom tanggal.
pub fn kolom_angka(tipe: &str, nilai: &str) -> Value {
    let semua = [
        "persen",
        "plafon_persen",
        "masa_tenggang",
        "nominal",
        "tanggal",
    ];
    let wajib = kolom_wajib(tipe, nilai);
    let terlarang: Vec<&str> = semua
        .iter()
        .copied()
        .filter(|k| !wajib.contains(k))
        .collect();
    json!({
        "wajib": wajib,
        "terlarang": terlarang,
        "maks_tanggal": maks_tanggal(tipe),
        "label_tanggal": if tipe == TIPE_TANGGAL_TERBIT { "Tanggal terbit" } else { "Tanggal jatuh tempo" },
        "bantuan_tanggal": if tipe == TIPE_TANGGAL_TERBIT {
            "Tagihan tidak pernah terbit sebelum siklusnya mulai; tanggal ini hanya bisa menunda. Pilih tanggal yang tidak melewati jatuh tempo."
        } else {
            "Tanggal 29–31 dijepit ke akhir bulan yang lebih pendek."
        },
    })
}

/// Tanggal terbit dibatasi 28; jatuh tempo boleh 31 (dijepit ke akhir bulan).
pub fn maks_tanggal(tipe: &str) -> i64 {
    if tipe == TIPE_TANGGAL_TERBIT { 28 } else { 31 }
}

/// Nilai sah untuk sebuah tipe (untuk validasi `in`).
pub fn nilai_sah(tipe: &str) -> Option<Vec<String>> {
    let menu = menu();
    menu.get(tipe)
        .and_then(|m| m.as_object())
        .map(|o| o.keys().cloned().collect())
}
