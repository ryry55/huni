# PR #11 — Log audit baca, status penyiapan, denda tagihan (R-07, T9)

## Endpoint (4)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/audit-log` | `wewenang:baca_audit` | 5 filter query; order `dibuat_pada` DESC, `id` DESC; `limit` batas; meta jumlah/batas/dipotong |
| 2 | `GET /api/penyiapan` | `peran:pemilik,pengelola` (tanpa wewenang) | Hitung dari data, bukan penanda — bentuk `StatusPenyiapan::susun()` |
| 3 | `GET /api/pemilik/saja` | `peran:pemilik` | `{"data":{"pesan":"Hanya pemilik yang bisa membaca ini."}}` 200 |
| 4 | `GET /api/tagihan/{id}/denda` | auth (pintu bersama pemilik+pengelola+penghuni, scope `terlihatOleh`) | 19 field `HasilDenda::toArray()`; tagihan orang lain → 404 |

## Bentuk respons

### audit-log index

```json
{
  "data": [{
    "id": 1,
    "aktor_id": 1,
    "aktor_nama": "Pemilik",
    "aksi": "kamar.tambah",
    "entitas": "kamar",
    "entitas_id": 3,
    "waktu": "2026-11-01T00:00:00+07:00",
    "nilai_lama": null,
    "nilai_baru": {"id": 3, "nomor": "101", "…": "…"}
  }],
  "meta": {"jumlah": 1, "batas": 200, "dipotong": false}
}
```

`waktu` = `dibuat_pada->toIso8601String()` — dengan offset +07:00 (kolom timestamptz). `nilai_lama`/`nilai_baru` = jsonb apa adanya (objek/null).

### penyiapan index

```json
{"data": {
  "selesai": false,
  "jumlah_selesai": 1,
  "jumlah_wajib": 4,
  "langkah": [
    {
      "kunci": "kebijakan",
      "judul": "Tetapkan kebijakan kos",
      "keterangan": "Satuan sewa, cara jatuh tempo, dan aturan denda. Tanpa ketiganya tagihan tidak bisa terbit - sistem tidak menebak kebijakan kos.",
      "selesai": false,
      "wajib": true,
      "rincian": "Belum ditetapkan: satuan sewa.",
      "tautan": "/pemilik/kebijakan",
      "aksi": "Isi kebijakan"
    },
    { "kunci": "kamar", "judul": "Tambahkan kamar", "…": "…" },
    { "kunci": "tarif", "…": "…" },
    { "kunci": "rekening", "…": "…" },
    { "kunci": "penghuni", "wajib": false, "rincian": null, "…": "…" }
  ]
}}
```

Bentuk langkah: `kunci`, `judul`, `keterangan`, `selesai`, `wajib`, `rincian` (nullable), `tautan`, `aksi`.

**String verbatim (rincian/judul/keterangan/aksi/tautan)** — semua dari StatusPenyiapan.php:
- kebijakan: judul "Tetapkan kebijakan kos"; keterangan "Satuan sewa, cara jatuh tempo, dan aturan denda. Tanpa ketiganya tagihan tidak bisa terbit - sistem tidak menebak kebijakan kos."; rincian belum-selesai: "Belum ditetapkan: {satuan sewa, cara jatuh tempo, aturan denda — gabungan `sebutTipe` join ', '}."; tautan "/pemilik/kebijakan"; aksi "Isi kebijakan"
- kamar: judul "Tambahkan kamar"; keterangan "Satu baris per kamar yang disewakan. Nomor kamar inilah yang muncul di tagihan penghuni."; rincian kosong: "Belum ada kamar sama sekali."; ada: "{n} kamar terdaftar."; tautan "/pemilik/kamar"; aksi "Tambah kamar"
- tarif: judul "Tetapkan tarif tiap kamar"; keterangan "Tarif per bulan untuk setiap kamar. Tagihan dihitung dari sini, dan mengubahnya menambah baris baru - riwayat lama tetap tersimpan."; rincian: "Tambahkan kamar lebih dulu." (kamar kosong) / "Semua kamar sudah punya tarif." / "Belum bertarif: {≤5 nomor join ', '}{, dan n lainnya}."; tautan "/pemilik/kamar"; aksi "Atur tarif"
- rekening: judul "Tambahkan rekening tujuan pembayaran"; keterangan "Ke mana penghuni mentransfer. Tanpa ini portal penghuni tidak bisa memberi tahu cara membayar, dan setiap penghuni akan bertanya lewat WhatsApp."; rincian: "{n} rekening aktif." / "Belum ada rekening aktif."; tautan "/pemilik/rekening"; aksi "Tambah rekening"
- penghuni: judul "Catat penghuni pertama"; keterangan "Tidak wajib untuk mulai. Kos yang baru dibuka boleh belum punya penghuni; langkah ini baru perlu saat kamar benar-benar ditempati."; rincian `null` selalu; tautan "/pemilik/penghuni"; aksi "Tambah penghuni"

**Aturan hitung**:
- `kebijakan.selesai` = `tipeYangKurang(awal bulan ini) === []` (diperiksa terhadap **awal bulan ini**, bukan hari ini — PenyelesaiKebijakan menyelesaikannya begitu saat tagihan terbit).
- `kamar.selesai` = ada ≥1 kamar.
- `tarif.selesai` = ada kamar AND semua kamar punya tarifTerakhir.
- `rekening.selesai` = ≥1 rekening aktif.
- `penghuni.selesai` = `Penghuni::exists()` (penghuni TIDAK wajib — WAJIB = [kebijakan, kamar, tarif, rekening]).
- `selesai` = keempat wajib selesai; `jumlah_selesai` = hitungan wajib yang selesai; `jumlah_wajib` = 4.

### denda tagihan (`GET /tagihan/{id}/denda`)

Bentuk `HasilDenda::toArray()` — 19 field urutan persis:
```json
{"data": {
  "tipe": "persen_harian", "bentuk": "persen", "berjalan": true,
  "pokok": 1500000, "jatuh_tempo": "2026-10-15", "tanggal_acuan": "2026-11-21",
  "hari_terlambat": 37, "masa_tenggang": 7, "hari_denda": 30,
  "denda": 450000, "denda_sebelum_maaf": 450000, "dimaafkan": 0, "ada_pemaafan": false,
  "plafon": 450000, "sisa_hari_ke_plafon": 0, "total": 1950000,
  "status": "belum_bayar", "berhenti": false, "alasan_berhenti": ""
}}
```

- Akses: pemilik+pengelola semua; penghuni hanya miliknya (scope `terlihatOleh`); orang lain → 404 `{"message":"No query results for model [App\\Models\\Tagihan] <id>."}`.
- Hitung: `PenghitungDenda` yang SAMA dengan PR tagihan #7 huni (satu fungsi, jangan salin): pokok penuh; lunas/dibatalkan → denda 0 + `berhenti` + alasan "Tagihan sudah lunas."/"Tagihan dibatalkan."; pokok lunas di masa lalu → denda dibekukan pada tanggal itu (`alasan_berhenti` "Pokok tagihan sudah dibayar penuh pada {Y-m-d}, jadi denda berhenti bertambah."); `denda = max(0, denda_sebelum_maaf - dimaafkan)`; `total = pokok + denda`.
- `plafon`/`sisa_hari_ke_plafon` null untuk nominal_tetap/tanpa_denda/persen plafon 0.
- Rumus Kalkulator lengkap (half-up int tanpa float, persenKeRatusan, bulanTerlambat ceil, hariDenda dipatok hariHinggaPlafon) — lihat notes/denda-endpoint.md L148-158; pastikan implementasi huni PR #7 sudah sama (jika ada penyimpangan, PR ini memperbaikinya).
- Rincian tiap field + contoh angka (tenggang, plafon tepat, nominal per bulan) di notes/denda-endpoint.md L78-106.

## Validasi audit-log (inline, pesan standar Laravel)

- `entitas`: nullable string max:40
- `entitas_id`: nullable integer min:1
- `aksi`: nullable string max:60
- `aktor_id`: nullable integer min:1
- `batas`: nullable integer min:1 max:500

(default 200; `dipotong` = `count >= batas` — diumumkan supaya UI bisa bilang "menampilkan 200 terakhir" alih-alih berpura-pura itu seluruhnya)

## Kolom DB (log_audit)

id bigint PK; aktor_id bigint NULL; aktor_nama varchar(255) NULL; aksi varchar(255) NOT NULL; entitas varchar(255) NOT NULL; entitas_id bigint NULL; nilai_lama jsonb NULL; nilai_baru jsonb NULL; dibuat_pada timestamptz(0) NOT NULL DEFAULT CURRENT_TIMESTAMP.

## Langkah

1. `api/src/audit.rs` — endpoint audit-log (5 filter + meta) + penyiapan + pemilik/saja.
2. Rute di `lib.rs`: `/api/audit-log` (wewenang baca_audit), `/api/penyiapan` (peran:pemilik,pengelola), `/api/pemilik/saja` (peran:pemilik), `/api/tagihan/{id}/denda` (auth saja; scope terlihatOleh — penghuni hanya miliknya, 404).
3. Penyiapan memakai kueri: kamar+tarifTerakhir (order nomor), rekening aktif count, penghuni exists, kebijakan `tipeYangKurang(awal bulan ini)` — gunakan helper penyelesai kebijakan huni yang sudah ada (PR tarif-kebijakan).
4. Denda: panggil penghitung denda `tagihan.rs` yang sudah ada; bentuk respons 19 field.
5. `tests/audit_penyiapan.rs` — filter kombinasi; batas & dipotong; penyiapan bentuk lengkap 5 langkah verbatim; penghuni tidak wajib; pemilik/saja; denda bentuk 19 field + 404 penghuni + angka contoh notes (tenggang/plafon/nominal).

## Acceptance

- `GET /audit-log` meta jumlah/batas/dipotong benar; `batas=500` max.
- `waktu` format ISO8601 dengan +07:00 (timestamptz).
- Penyiapan: 5 langkah, string verbatim di atas, `selesai` hanya menghitung 4 wajib.
- Kos baru (tanpa apa pun): semua rincian "belum" persis + `selesai: false`, `jumlah_selesai: 0`.
- Kebijakan dicek terhadap awal bulan ini, bukan hari ini.
- Denda: 19 field; angka contoh notes persis (1.500.000, 1%/hari, 30% plafon, tenggang 7: acuan 2026-10-23 → denda 15000; 2026-11-21 → 450000 = plafon).
- Penghuni membuka denda tagihan orang lain → 404.
- CI hijau.
