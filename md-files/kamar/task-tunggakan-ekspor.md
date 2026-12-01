# PR #15 — Tunggakan & ekspor CSV (R-04, REV-SEC-06)

## Endpoint (4)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/tunggakan` | `peran:pemilik,pengelola` | 4 kelompok umur selalu lengkap; ringkasan; tanpa parameter |
| 2 | `GET /api/ekspor/rekap` | `peran:pemilik` SAJA | CSV dua bagian; dari/sampai opsional (default bulan ini) |
| 3 | `GET /api/ekspor/tunggakan` | `peran:pemilik,pengelola` | CSV 10 kolom; tanpa parameter |
| 4 | `GET /api/ekspor/pembayaran` | `peran:pemilik,pengelola` | CSV 13 kolom; dari/sampai WAJIB |

Semua dalam auth + wajib_ganti_sandi. Semua baca murni (tanpa tx/audit/notifikasi). Tanggal acuan hanya via header `X-Simulasi-Tanggal` (demo mode) — TIDAK via query string.

## Validasi — pesan verbatim

- ekspor/rekap: `dari`/`sampai` nullable date_format Y-m-d; `sampai.after_or_equal` — "sampai harus tanggal setelah atau sama dengan :date." (dari/sampai tampil apa adanya, tanpa terjemahan attributes)
- ekspor/pembayaran: `dari`/`sampai` **required** date_format — "dari wajib diisi." / "sampai wajib diisi." / format + after_or_equal seperti atas. Rentang wajib: ekspor yang memilih rentangnya sendiri adalah ekspor yang menipu.
- tunggakan + ekspor/tunggakan: tanpa parameter.

## Bentuk respons

### 1. tunggakan

```json
{"data": {
  "tanggal_acuan": "2026-11-21",
  "simulasi": false,
  "demo_mode": true,
  "kelompok": [/* 4 kelompok, selalu lengkap, urutan tetap */],
  "ringkasan": {"jumlah": 1, "total_pokok": 1500000, "total_denda": 450000, "total": 1950000}
}}
```

Kelompok (kunci/label/keterangan verbatim):
1. `belum_jatuh_tempo` / "Belum jatuh tempo" / "Belum waktunya bayar"
2. `0_30` / "0-30 hari" / "Baru terlambat, cukup diingatkan"
3. `31_60` / "31-60 hari" / "Perlu ditagih langsung"
4. `lebih_60` / "Lebih dari 60 hari" / "Perlu keputusan: tegur atau akhiri kontrak"

Tiap kelompok: `{kunci, label, keterangan, jumlah, total_pokok, total_denda, total, tagihan: [...]}`. Tiap tagihan:
```json
{"id": 5, "penghuni": "Budi", "kamar": "A1", "periode": "2026-10-01", "jatuh_tempo": "2026-10-15", "pokok": 1500000, "denda": 450000, "total": 1950000, "hari_terlambat": 37, "hari_denda": 30, "status": "belum_bayar"}
```

- Tagihan dihitung: status NOT IN (lunas, dibatalkan) — filter di SQL; eager kontrak.kamar/penghuni + `withSum total_dibayar`; order `jatuh_tempo, id`.
- `denda` = PenghitungDenda huni (PR tagihan #7 — jangan disalin).
- Kelompok umur dari `hari_terlambat`: `< 0` → belum_jatuh_tempo; `<= 30` → 0_30; `<= 60` → 31_60; else lebih_60 (30 masih 0_30, 31 sudah 31_60).
- Denda dihitung TANPA baris pembayaran (jalur kalender REV-DFD-05).

### 2–4. ekspor CSV

Headers:
```
Content-Type: text/csv; charset=UTF-8
Content-Disposition: attachment; filename="<nama>"
Cache-Control: no-store, max-age=0
```

Nama berkas: `rekap-{dari}-sampai-{sampai}.csv` / `tunggakan-{tanggal_acuan}.csv` / `pembayaran-{dari}-sampai-{sampai}.csv` (dari/sampai = rentang efektif setelah default).

Format byte (paritas):
- BOM UTF-8 `\xEF\xBB\xBF` di awal.
- Pemisah `;`, kutip `"`, escape `\`, baris `\n`.
- `sel()`: null → `''`; int → mentah; string numerik `^-?\d+(\.\d+)?$` → tanpa kutip; teks berawalan `=`,`+`,`-`,`@`,`\t`,`\r` → diawali `'` (netralisasi rumus Excel; angka negatif sah tidak dikutip).
- Uang selalu mentah (`1500000`), bukan "Rp 1.500.000".

#### ekspor/rekap — dua bagian

Bagian 1 (ringkasan, sel demi sel):
```
Rekap pendapatan
Dari;<dari>
Sampai;<sampai>
Total diterima (Rp);<int>
Jumlah transaksi;<int>
Ditarik kembali (Rp);<int negatif>
Denda belum dibayar - piutang, bukan pendapatan (Rp);<int>
<kosong>
Per metode;Jumlah (Rp);Transaksi
<Tunai|Transfer bank|QRIS|Payment gateway>;<jumlah>;<transaksi>   ×4, nol tetap
[Tanpa metode;<jumlah>;<transaksi>]  ← hanya bila transaksi > 0
<kosong>
[Uang tunai di tangan;Jumlah (Rp);Transaksi
<nama>;<jumlah>;<transaksi> …]  ← hanya bila tunai_di_tangan ≠ []
<kosong>
```

Bagian 2 — judul 12 kolom:
```
Tanggal;Penghuni;Kamar;Periode;Metode;Sumber;Jumlah (Rp);Diterima oleh;Dicatat oleh;Referensi;Ditarik kembali;Catatan
```
Per transaksi (order `tanggal_pembayaran, id` ASC — beda dari index yang DESC): tanggal Y-m-d; penghuni nama; kamar nomor; periode; metode label atau "Tanpa metode"; sumber mentah; jumlah int (negatif tetap); penerima nama; pencatat nama; referensi; pembalik "ya"/"tidak"; catatan.

#### ekspor/tunggakan — judul 10 kolom baris PERTAMA (tanpa blok ringkasan)

```
Kelompok;Penghuni;Kamar;Periode;Jatuh tempo;Pokok (Rp);Denda (Rp);Total (Rp);Hari terlambat;Status
```
Per tagihan per kelompok (urutan kelompok tetap): label kelompok; penghuni; kamar; periode; jatuh_tempo; pokok; denda; total; hari_terlambat; status.

#### ekspor/pembayaran — judul 13 kolom

```
Tanggal;Penghuni;Kamar;Periode;Metode;Sumber;Jumlah (Rp);Diterima oleh;Dicatat oleh;Pemeriksaan;Ditarik kembali;Referensi;Catatan
```
Seperti rekap bagian 2 + kolom ke-10 `Pemeriksaan` = keputusan verifikasi terakhir ("terima"/"tolak") atau "belum diperiksa".

## Aturan domain

1. `DaftarTunggakan::susun()` dipakai bersama layar + ekspor (satu instance logika, bukan salinan).
2. Ekspor rekap: `RekapPendapatan::susun` (logika sama dengan GET /api/rekap PR #14) + query transaksi rentang.
3. Ekspor pembayaran: eager `verifikasi` (keputusan terakhir per pembayaran) + `pembalik`.
4. Semua angka int; nama null → `''` (CSV).

## Edge case

- Hari terlambat 30 → 0_30; 31 → 31_60; 61 → lebih_60; negatif → belum_jatuh_tempo.
- Pengelola ekspor/rekap → 403; penghuni semua ekspor + tunggakan → 403.
- Ekspor rekap tanpa param → nama berkas memakai rentang efektif.
- Nama penghuni `=HYPERLINK(...)` → `'` di depan di CSV.
- "Tanpa metode" hanya bila ada; "Uang tunai di tangan" hanya bila ada tunai.
- Ekspor tunggakan/pembayaran: baris pertama WAJIB judul kolom (tanpa blok ringkasan).

## Langkah

1. `api/src/tunggakan.rs` — endpoint tunggakan + `ekspor` modul CSV (EksporCsv: BOM + `;` + fputcsv-parity + sel() escaping). Gunakan `csv` crate? TIDAK — paritas byte fputcsv PHP (escape `\`, kutip `"`) lebih mudah ditulis manual; tulis writer kecil di modul.
2. Kelompok umur + PenghitungDenda dari tagihan.rs (sudah ada).
3. Rute: `/api/tunggakan` (pemilik,pengelola), `/api/ekspor/*` (rekap pemilik; tunggakan/pembayaran pemilik,pengelola).
4. `tests/tunggakan_ekspor.rs` — bentuk 4 kelompok; batas 30/31/61; paritas byte CSV (bandingkan string persis); formula-injection escaping; 403 pengelola rekap.

## Acceptance

- Tunggakan: 4 kelompok selalu lengkap + ringkasan; denda = PenghitungDenda sama dengan PR #7.
- CSV: BOM + `;` + byte-identik dengan contoh (tulis expected string literal di test).
- Kolom Pemeriksaan "belum diperiksa" bila tanpa verifikasi.
- Nama berkas persis pola di atas.
- Pesan 422 verbatim; 403 peran verbatim.
- CI hijau.
