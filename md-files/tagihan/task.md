# Task: Tagihan — PR #7, #11 (denda)

Satu fitur = satu task.md. Status: **PR #7 sudah diimplementasi**; **PR #11-bagian denda (`GET /tagihan/{id}/denda`) sudah diimplementasi** (`api/src/tagihan.rs`, tes `api/tests/audit_penyiapan.rs`). (Bagian audit-log & penyiapan dari PR #11 asli ada di fitur `audit-penyiapan`.)

## Endpoint (7)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/tagihan` | auth, terlihatOleh (R-07) | Daftar; filter kontrak_id/periode (month-range); `per_page` K-05 |
| 2 | `POST /api/tagihan` | `terbitkan_tagihan` | Terbit satu kontrak; 422 TagihanTidakDapatDiterbitkan; 409 duplikat (23505) |
| 3 | `POST /api/tagihan/terbitkan` | `terbitkan_tagihan` | Terbit massal; 201/409/200/422 sesuai hasil |
| 4 | `GET /api/tagihan/{id}` | auth, terlihatOleh | Detail + relasi + total_dibayar; 404 bila tak terlihat |
| 5 | `POST /api/tagihan/{id}/pembayaran` | `catat_pembayaran` | Catat uang; 422 PembayaranDitolak (field sesuai pesan) |
| 6 | `POST /api/tagihan/{id}/batal` | `terbitkan_tagihan` | Batalkan (alasan 5-500); 422 bila sudah menerima uang |
| 7 | `POST /api/tagihan/{id}/maaf-denda` | `peran:pemilik` | Pemaafan denda; jumlah 0 = tarik pemaafan |

`GET /tagihan/{id}/denda` (DendaController) ada di bagian **PR #11-bagian denda** di bawah — resource bentuknya mirip `denda_ringkas` TagihanResource dan layar Tagihan memakai field tagihan, bukan endpoint itu (lihat keputusan D6).

## Keputusan

| ID | Keputusan |
|----|-----------|
| D1 | Prorata pakai `billing.rs` yang ada (`hitung_sewa`, `hari_tinggal` baru) — Kalkulator port 1:1, termasuk half-up integer. |
| D2 | `tarif_terpakai` (json) + `kebijakan_terpakai` (jsonb) dibekukan saat terbit (R-06 lapis 2). Kolom lama `tarif_denda_persen/plafon_persen/masa_tenggang` TIDAK ditulis (NULL) — penghitung fallback Laravel hanya untuk data lama; baris baru selalu punya dokumen. |
| D3 | `hari_terlambat` = selisih hari start-of-day Asia/Jakarta (WaktuSistem::selisihHari). Rust: chrono `NaiveDate::signed_duration_since` — eksak tanpa DST di Jakarta. |
| D4 | `terbit_pada` = now() DB. Demo mode/simulasi tanggal (X-Simulasi-Tanggal) TIDAK diimplementasikan di PR ini — meta.simulasi selalu `false`, `demo_mode` dari env `DEMO_MODE` (default false). shortcut: tanggal simulasi tak bisa diuji, upgrade saat PR notifikasi/demo. |
| D5 | Audit aksi: `tagihan.terbit`, `tagihan.bayar`, `tagihan.batal`, `denda.maafkan`, `denda.maaf_batal` — bentuk nilai_lama/nilai_baru mengikuti PencatatAudit Laravel (field sama). |
| D6 | Endpoint `/denda` (DendaController) tidak ikut PR ini: TagihanResource sudah mengirim `denda_ringkas` lengkap (HasilDenda::toArray minus pokok/jatuh_tempo/tanggal_acuan/total/status). Layar memakai itu. |
| D7 | Notifikasi (pemberitahu->tagihanTerbit/pembayaranDicatat/tagihanMassal) di-skip; jejak email D9-style. Endpoint tetap menulis tagihan dulu lalu kembalikan respons. |
| D8 | For UPDATE di `tagihan` untuk bayar/batal/maaf (PencatatPembayaran/PembatalTagihan/PemaafDenda: "instance dari pemanggil bisa sudah basi"). |
| D9 | `total_final` dibekukan saat lunas; resource: `total` = total_final ?? pokok+denda, `denda` = total_final ?? denda hitung (lihat TagihanResource). |
| D10 | `tanggalPokokLunas` dihitung dengan window SUM berurutan tanggal pembayaran (kumulatif >= pokok → tanggal baris itu); jalur cepat bila total_dibayar < pokok. |
| D11 | Pola tagihan `tanggal_1` (default) vs `anniversary` (kebijakan pola_tagihan). `awal_siklus` = tanggal masuk dijepit ke hari-dalam-bulan. PR ini mendukung keduanya via kebijakan `pola_tagihan` global. |
| D12 | Index meta: `tanggal_acuan` (hari ini), `simulasi: false`, `demo_mode` env. K-05 per_page bila diminta (min 1 max 200, `halaman`, `halaman_terakhir`, `total`). |
| D13 | Bayar/Batal/Maaf: bidang galat ditentukan isi pesan (bidangGalat Laravel): 'Metode pembayaran' → metode; 'tunai harus menyebut' → diterima_oleh; selain itu → jumlah. Batal: errors.alasan. Maaf: errors.jumlah. |
| D14 | `bayar` validasi tanggal masa depan: "Tanggal pembayaran tidak boleh di masa depan. Hari ini {yyyy-mm-dd}." (pakai hari ini sistem). |
| D15 | Terbitkan massal: satu kontrak satu tx; 23505 → dilewati_duplikat; TagihanTidakDiterbitkan → gagal sebab kebijakan. Status kode 201/409/200; 422 bila belum ada kontrak aktif ("Belum ada kontrak aktif. Tambahkan kontrak lebih dulu."). |
| D16 | Resource `kontrak.kamar.penghuni` juga mengirim `no_hp` (REV-UI-03). |
| D17 | 404 untuk tagihan tak terlihat (R-07) — penghuni hanya melihat tagihannya sendiri. |
| D18 | `bidangGalat`-style: batal alasan required/min:5/max:500 pesan Laravel. |

## Struktur respons (dari TagihanResource.php)

```
data: {
  id, kontrak_id, periode, pokok, jatuh_tempo, status, terbit_pada,
  denda, total, denda_dimaafkan, alasan_maaf_denda, denda_dimaafkan_pada,
  denda_dimaafkan_oleh_nama, dibayar, sisa, lunas_pada_total,
  alasan_batal, dibatalkan_pada, dibatalkan_oleh_nama,
  denda_ringkas: { tipe, bentuk, berjalan, hari_terlambat, masa_tenggang, hari_denda, plafon, sisa_hari_ke_plafon, berhenti, alasan_berhenti, denda_sebelum_maaf, dimaafkan, ada_pemaafan },
  rincian: [{ id, nama, nilai, urutan }],
  pembayaran: [{ id, jumlah, tanggal_pembayaran, catatan, dicatat_pada, pembalik_id, adalah_pembalik, sudah_dibalik, metode, metode_label, referensi, diterima_oleh, diterima_oleh_nama, verifikasi_terakhir }],
  kontrak: { id, kamar: { id, nomor }, penghuni: { id, nama, no_hp } },
  tarif_terpakai, kebijakan_terpakai
}
```

Index tidak memuat `pembayaran` (whenLoaded) — hanya rincian + kontrak. Store mengembalikan rincian+kontrak. `bayar` mengembalikan data { pembayaran, status_sebelum, status_sesudah, total, dibayar, sisa, tagihan } + meta tanggal_acuan/simulasi/demo_mode (201).

## Bentuk validasi Laravel (harus persis)

- Terbit: kontrak_id required/exists ("Kontrak wajib dipilih." / "Kontrak tidak ditemukan."), periode required/date_format ("Periode wajib diisi." / "Format periode harus YYYY-MM-DD.")
- Terbit massal: periode required/date_format (pesan sama).
- Bayar: jumlah required/integer/min:1 ("Jumlah pembayaran wajib diisi." / "Jumlah pembayaran harus bilangan bulat rupiah, tanpa desimal atau titik." / "Jumlah pembayaran harus lebih dari nol."), tanggal_pembayaran required/date_format + after-system-today, metode required/in: tunai,transfer,qris,gateway ("Metode pembayaran wajib dipilih." / "Metode pembayaran harus salah satu dari: tunai, transfer, qris, gateway."), referensi nullable max:100 ("Nomor referensi terlalu panjang (maksimal 100 karakter)."), diterima_oleh nullable exists:users,id ("Akun penerima uang tidak ditemukan."), catatan nullable max:255 ("Catatan terlalu panjang (maksimal 255 karakter).")
- Batal: alasan required/string/min:5/max:500 ("Sebutkan alasan pembatalan tagihan ini." / "Alasan pembatalan terlalu pendek. Jelaskan sedikitnya lima karakter." / "Alasan pembatalan terlalu panjang (maksimal 500 karakter).")
- Maaf: jumlah required/integer/min:0 ("Sebutkan berapa rupiah denda yang dimaafkan. Isi 0 untuk membatalkan pemaafan." / "Jumlah yang dimaafkan tidak boleh negatif."), alasan required_if jumlah>0 (max 500) ("Sebutkan alasan pemaafan dendanya." / "Alasan pemaafan terlalu panjang (maksimal 500 karakter).")

## Uji (tests/tagihan.rs)

1. Terbit periode bulan masuk → prorata: kontrak tgl_masuk 2027-03-15, periode 2027-03-01, satuan bulanan, tarif 1.500.000 → sewa = 1.500.000 × 17 / 31 (half-up) + label "Sewa Maret 2027 (prorata 17/31 hari)"; pokok = sewa (tanpa komponen).
2. Terbit ulang periode sama → 409; terbit periode sebelum masuk → 422; kontrak tanpa tarif → 422 ("Kamar A1 belum punya tarif yang berlaku untuk periode …").

Bulan F Y bahasa Indonesia (March → "Maret"): label rincian memakai nama bulan Indonesia — butuh peta bulan.

3. Bayar sebagian → 201, status sebagian, status_sebelum/sesudah, sisa; bayar melebihi sisa → 422 pesan melebihiSisa; bayar pada tagihan lunas → 422 sudahLunas.
4. Denda: tagihan jatuh tempo lampau (bukan bulan ini) → bayar → status lunas & total_final terbekukan; denda dihitung pada hari ini (penghuni terlambat > tenggang).

Nama bulan label: Januari…Desember (Laravel translatedFormat('F Y')).

5. Batal tanpa pembayaran → 200, status dibatalkan, alasan_batal terisi; batal ulang → 422 sudahDibatalkan; batal setelah bayar → 422 batalSetelahDibayar.
6. Maafkan denda > 0 → 200, denda_dimaafkan; maaf 0 → tarik pemaafan (denda_dimaafkan 0, alasan null); maaf tanpa alasan (jumlah>0) → 422.
7. Penghuni (akun penghuni@kos.test) GET /tagihan → hanya tagihannya sendiri; GET /tagihan/{id} milik lain → 404.

## Deliverable

- `api/src/tagihan.rs` — 7 handlers + penghitung denda port (PenghitungDenda → fungsi hitung_denda_tagihan)
- `api/src/billing.rs` — tambah `hari_tinggal`, `tanggal_jatuh_tempo_menurut`, `hari_hingga_plafon`, `hari_denda` (ada), PolaTagihan (awal_siklus/siklus_pertama/tanggal_terbit)
- `api/tests/tagihan.rs` — tes 1–7
- Smoke block 12 (+20 pemeriksaan)

Bertumpuk di `fitur/penghuni-kontrak` (PR #6).

## PR #11-bagian denda - `GET /api/tagihan/{id}/denda` - sudah diimplementasi

Dipindahkan dari task audit-penyiapan (denda = domain tagihan, bukan audit).

### Endpoint (1)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/tagihan/{id}/denda` | auth (pintu bersama pemilik+pengelola+penghuni, scope `terlihatOleh`) | 19 field `HasilDenda::toArray()`; tagihan orang lain → 404 |

### Bentuk respons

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

- Akses: pemilik+pengelola semua; penghuni hanya miliknya (scope `terlihatOleh`); orang lain → 404 `{"message":"Tagihan tidak ditemukan."}` (konvensi 404 domain huni, menggantikan `No query results for model …`).
- Hitung: `PenghitungDenda` yang SAMA dengan PR tagihan #7 huni (satu fungsi, jangan salin): pokok penuh; lunas/dibatalkan → denda 0 + `berhenti` + alasan "Tagihan sudah lunas."/"Tagihan dibatalkan."; pokok lunas di masa lalu → denda dibekukan pada tanggal itu (`alasan_berhenti` "Pokok tagihan sudah dibayar penuh pada {Y-m-d}, jadi denda berhenti bertambah."); `denda = max(0, denda_sebelum_maaf - dimaafkan)`; `total = pokok + denda`.
- `plafon`/`sisa_hari_ke_plafon` null untuk nominal_tetap/tanpa_denda/persen plafon 0.
- Rumus Kalkulator lengkap (half-up int tanpa float, persenKeRatusan, bulanTerlambat ceil, hariDenda dipatok hariHinggaPlafon) — lihat notes/denda-endpoint.md L148-158; pastikan implementasi huni PR #7 sudah sama (jika ada penyimpangan, PR ini memperbaikinya).
- Rincian tiap field + contoh angka (tenggang, plafon tepat, nominal per bulan) di notes/denda-endpoint.md L78-106.

### Langkah & acceptance (PR #11-bagian denda)

1. Rute di `lib.rs`: `/api/tagihan/{id}/denda` (auth saja; scope terlihatOleh - penghuni hanya miliknya, 404).
2. Denda: panggil penghitung denda `tagihan.rs` yang sudah ada; bentuk respons 19 field.
3. Uji di `tests/audit_penyiapan.rs` (satu berkas dengan audit/penyiapan): 19 field, plafon, pemaafan, nominal/tanpa denda, 404 penghuni lain; sekaligus index/show tagihan karena memakai `SQL_TAGIHAN` yang sama.

- Denda: 19 field; angka contoh notes persis (1.500.000, 1%/hari, 30% plafon, tenggang 7: acuan 2026-10-23 → denda 15000; 2026-11-21 → 450000 = plafon).
- Penghuni membuka denda tagihan orang lain → 404.
- CI hijau.
