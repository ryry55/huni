# Notes paritas: TunggakanController + EksporController

Sumber utama:
- `api/app/Http/Controllers/Api/TunggakanController.php` (1–25)
- `api/app/Http/Controllers/Api/EksporController.php` (1–279)
- `api/app/Domain/Billing/DaftarTunggakan.php` (1–125)
- `api/app/Domain/Billing/UmurTunggakan.php` (1–68)
- `api/app/Domain/Billing/Kalkulator.php` (445–462 kelompokUmur)
- `api/app/Domain/Laporan/EksporCsv.php` (1–150)
- `api/app/Domain/Pembayaran/RekapPendapatan.php` (susun, untuk ekspor rekap)
- `api/routes/api.php` (277–288, 387, 415–418)
- `api/lang/id/validation.php`
- Migrasi seperti di notes pembayaran-verifikasi.md.

Konvensi global (prefix /api, {data}/{message,errors}, middleware api stack, wewenang/peran, simulasi) — sama dengan notes `pembayaran-verifikasi.md`.

## Endpoint
| Method+Path | Middleware | Controller method | Status codes |
|---|---|---|---|
| GET /api/tunggakan | auth:sanctum, WajibGantiSandi, peran:pemilik,pengelola | `TunggakanController::index` | 200; 401; 403 (penghuni / wajib_ganti_sandi) |
| GET /api/ekspor/rekap | auth:sanctum, WajibGantiSandi, **peran:pemilik** | `EksporController::rekap` | 200 (CSV stream); 422 (validasi); 401; 403 (pengelola & penghuni) |
| GET /api/ekspor/tunggakan | auth:sanctum, WajibGantiSandi, peran:pemilik,pengelola | `EksporController::tunggakan` | 200 (CSV stream); 401; 403 (penghuni) |
| GET /api/ekspor/pembayaran | auth:sanctum, WajibGantiSandi, peran:pemilik,pengelola | `EksporController::pembayaran` | 200 (CSV stream); 422 (dari/sampai wajib); 401; 403 |

Route names: `tunggakan.index`, `ekspor.rekap`, `ekspor.tunggakan`, `ekspor.pembayaran`.
Tiga endpoint ekspor sengaja terpisah (bukan `/ekspor?jenis=`) karena **siapa boleh membaca apa** berbeda: rekap hanya pemilik (REV-SEC-06), tunggakan & pembayaran boleh pengelola. Yang diekspor keadaan saat tombol ditekan (tanpa token unduhan tahan lama).

## Request

### GET /api/tunggakan
Tanpa parameter. Tanggal acuan TIDAK bisa digeser lewat query string — hanya lewat header `X-Simulasi-Tanggal` (mode demo). Dua jalur penggeseran akan membuat dua tanggal acuan berbeda untuk tagihan yang sama.

### GET /api/ekspor/rekap
- `dari` — nullable, `date_format:Y-m-d`
- `sampai` — nullable, `date_format:Y-m-d`, `after_or_equal:dari`
- Default: `dari` = awal bulan hariIni(), `sampai` = hariIni().
- Pesan validasi: `dari harus berformat :format.`, `sampai harus tanggal setelah atau sama dengan :date.` (field `dari`/`sampai` tidak ada di peta attributes → tampil nama kolom apa adanya).

### GET /api/ekspor/tunggakan
Tanpa parameter. Memakai `DaftarTunggakan::susun()` (tanggal acuan = hariIni WaktuSistem).

### GET /api/ekspor/pembayaran
- `dari` — **required**, `date_format:Y-m-d` → `dari wajib diisi.`
- `sampai` — **required**, `date_format:Y-m-d`, `after_or_equal:dari` → `sampai wajib diisi.` / `sampai harus tanggal setelah atau sama dengan :date.`
- Rentang wajib (bukan default): ekspor yang diam-diam memilih rentangnya sendiri adalah ekspor yang menipu. Tanpa rentang → 422.

Contoh valid: `GET /api/ekspor/pembayaran?dari=2026-01-01&sampai=2026-01-31`.

## Response (per status)

### GET /api/tunggakan — 200
```json
{ "data": {
  "tanggal_acuan": "2026-11-21",
  "simulasi": true,
  "demo_mode": true,
  "kelompok": [ ... ],
  "ringkasan": { "jumlah": 1, "total_pokok": 1500000, "total_denda": 450000, "total": 1950000 }
} }
```
`kelompok` = 4 kelompok SELALU lengkap (kosong tetap dikirim) dalam urutan tetap:
1. `kunci: "belum_jatuh_tempo"`, `label: "Belum jatuh tempo"`, `keterangan: "Belum waktunya bayar"`
2. `kunci: "0_30"`, `label: "0-30 hari"`, `keterangan: "Baru terlambat, cukup diingatkan"`
3. `kunci: "31_60"`, `label: "31-60 hari"`, `keterangan: "Perlu ditagih langsung"`
4. `kunci: "lebih_60"`, `label: "Lebih dari 60 hari"`, `keterangan: "Perlu keputusan: tegur atau akhiri kontrak"`

Tiap kelompok: `{ kunci, label, keterangan, jumlah: int, total_pokok: int, total_denda: int, total: int, tagihan: [ ... ] }`.
Tiap tagihan (field persis):
```json
{ "id": 5, "penghuni": "Budi", "kamar": "A1", "periode": "2026-10-01",
  "jatuh_tempo": "2026-10-15", "pokok": 1500000, "denda": 450000, "total": 1950000,
  "hari_terlambat": 37, "hari_denda": 30, "status": "belum_bayar" }
```
- `total = pokok + denda` (int). `denda` = hasil `PenghitungDenda::hitung(tagihan)` (lihat notes denda-endpoint.md).
- `ringkasan` = penjumlahan keempat kelompok.
- Tagihan yang dihitung: `whereNotIn('status', [lunas, dibatalkan])`, eager `kontrak.kamar`, `kontrak.penghuni`, `withSum('pembayaran as total_dibayar','jumlah')`, `orderBy('jatuh_tempo')`, `orderBy('id')`.
- Kelompok umur via `Kalkulator::kelompokUmur(hariTerlambat)`: `hariTerlambat < 0` → belum_jatuh_tempo; `<= 30` → 0_30; `<= 60` → 31_60; else lebih_60 (batas inklusif: 30 masih 0_30, 31 sudah 31_60).
- Dihitung TANPA satu pun baris pembayaran (jalur kalender REV-DFD-05); endpoint hanya membaca.

### GET /api/ekspor/* — 200 (CSV, StreamedResponse)
Bukan XLSX. Headers (EksporCsv::unduh):
```
Content-Type: text/csv; charset=UTF-8
Content-Disposition: attachment; filename="<nama berkas>"
Cache-Control: no-store, max-age=0
```
Nama berkas:
- rekap: `rekap-<dari>-sampai-<sampai>.csv` (mis. `rekap-2026-01-01-sampai-2026-01-31.csv`) — dari/sampai dari ringkasan (setelah default diterapkan)
- tunggakan: `tunggakan-<tanggal_acuan>.csv` (mis. `tunggakan-2026-11-21.csv`)
- pembayaran: `pembayaran-<dari>-sampai-<sampai>.csv`

Format berkas (paritas byte):
- **BOM UTF-8 `\xEF\xBB\xBF` di awal**.
- Pemisah **titik koma `;`**, kutip `"` (fputcsv dengan escape `\\`), baris `\n` (default PHP).
- `EksporCsv::sel()`: null → `'`; int/float → string mentah; string numerik regex `^-?\d+(\.\d+)?$` lolos tanpa kutip; teks berawalan salah satu `=`, `+`, `-`, `@`, `\t`, `\r` → diawali **kutip tunggal** `'` (netralisasi rumus Excel; angka negatif sah TIDAK dikutip karena sudah int).
- `judul` konstruktor `[]` — judul kolom ditulis controller sendiri sebagai baris pertama daftar.

#### Isi /api/ekspor/rekap (dua tabel dalam satu berkas)
Bagian 1 — ringkasan (baris satu-dua sel):
```
Rekap pendapatan
Dari;<dari>
Sampai;<sampai>
Total diterima (Rp);<int mentah>
Jumlah transaksi;<int>
Ditarik kembali (Rp);<int negatif>
Denda belum dibayar - piutang, bukan pendapatan (Rp);<int>
<baris kosong>
Per metode;Jumlah (Rp);Transaksi
<tunai/transfer/qris/gateway: label>;<jumlah>;<transaksi>   (4 baris, nol tetap ditulis)
[Tanpa metode;<jumlah>;<transaksi>]  ← HANYA bila transaksi > 0
<baris kosong>
[Uang tunai di tangan;Jumlah (Rp);Transaksi
<nama>;<jumlah>;<transaksi> ...]  ← HANYA bila tunai_di_tangan ≠ []
<baris kosong>
```
Bagian 2 — daftar transaksi. Judul 12 kolom:
```
Tanggal;Penghuni;Kamar;Periode;Metode;Sumber;Jumlah (Rp);Diterima oleh;Dicatat oleh;Referensi;Ditarik kembali;Catatan
```
Per transaksi (urut `orderBy tanggal_pembayaran`, `orderBy id` ASC — berbeda dari index yang DESC): `tanggal_pembayaran (Y-m-d)`, `kontrak?->penghuni?->nama`, `kontrak?->kamar?->nomor`, `tagihan?->periode (Y-m-d)`, metode label atau `'Tanpa metode'`, `sumber` (nilai kolom mentah), `(int) jumlah` (negatif tetap negatif), `penerima?->name`, `pencatat?->name`, `referensi`, `adalahPembalik() ? 'ya' : 'tidak'`, `catatan`.

#### Isi /api/ekspor/tunggakan (tabel bersih)
Judul 10 kolom di baris PERTAMA (tanpa blok ringkasan — berkas untuk digabung ke pembukuan; tanggal acuan ada di nama berkas):
```
Kelompok;Penghuni;Kamar;Periode;Jatuh tempo;Pokok (Rp);Denda (Rp);Total (Rp);Hari terlambat;Status
```
Per tagihan per kelompok (urutan kelompok tetap, urutan tagihan = susun): `kelompok label`, `penghuni`, `kamar`, `periode`, `jatuh_tempo`, `pokok`, `denda`, `total`, `hari_terlambat`, `status` — persis field `DaftarTunggakan` di atas.

#### Isi /api/ekspor/pembayaran (tabel bersih)
Judul 13 kolom:
```
Tanggal;Penghuni;Kamar;Periode;Metode;Sumber;Jumlah (Rp);Diterima oleh;Dicatat oleh;Pemeriksaan;Ditarik kembali;Referensi;Catatan
```
Per baris: seperti rekap bagian 2 PLUS kolom ke-10 `Pemeriksaan` = `statusVerifikasi() ?? 'belum diperiksa'` (status pemeriksaan terakhir: `'terima'` / `'tolak'` / `'belum diperiksa'`). Query: `whereBetween tanggal_pembayaran`, eager `tagihan.kontrak.penghuni`, `tagihan.kontrak.kamar`, `penerima`, `pencatat`, `pembalik`, `verifikasi`, `orderBy tanggal_pembayaran`, `orderBy id`.

### Error
- 422 validasi (JSON biasa `{message, errors}`) — mis. `/api/ekspor/pembayaran` tanpa param → `dari wajib diisi.`
- 401/403 middleware (pengelola ekspor rekap → 403; penghuni semua ekspor → 403; tamu → 401).

## Aturan domain (paritas perilaku)

### TunggakanController::index
1. `DaftarTunggakan::susun()` — tanpa argumen; tanggal acuan dari `WaktuSistem::hariIni()` (mengikuti `X-Simulasi-Tanggal` saat demo).
2. Query tagihan `whereNotIn status [lunas, dibatalkan]` (filter di SQL, bukan PHP — R-04; lunas/dibatalkan tidak pernah masuk tunggakan).
3. Eager `kontrak.kamar`, `kontrak.penghuni` + `withSum('pembayaran as total_dibayar','jumlah')` (temuan #5: hindari N×SUM).
4. Urut `jatuh_tempo`, lalu `id`.
5. Wadah 4 kelompok disiapkan lengkap dulu (kelompok kosong tetap muncul, urutan tetap).
6. Per tagihan: `denda = PenghitungDenda->hitung(tagihan)` (rumus sama dengan endpoint denda — tidak disalin), `kunci = Kalkulator::kelompokUmur(denda->hariTerlambat)`.
7. Baris JSON dirakit; agregat kelompok dan ringkasan ditambah.
8. Return `{data: ...}`. Tidak ada transaksi/audit/notifikasi (endpoint baca murni).

### EksporController::rekap
1. Validasi nullable dari/sampai; default bulan berjalan (hariIni WaktuSistem).
2. `$ringkasan = RekapPendapatan->susun(dari, sampai)` (persis logika GET /api/rekap — lihat notes pembayaran-verifikasi.md).
3. Query transaksi `whereBetween tanggal_pembayaran` [dari, sampai] eager `tagihan.kontrak.penghuni/kamar`, `penerima`, `pencatat`, urut ASC tanggal lalu id.
4. Susun `$baris` array-of-arrays (lihat Response): bagian ringkasan lalu daftar; kelompok "Tanpa metode" hanya bila transaksi > 0; blok "Uang tunai di tangan" hanya bila ada.
5. `(new EksporCsv([], namaBerkas))->unduh($baris)` → StreamedResponse: tulis BOM, tulis judul `[]` (no-op), tulis tiap baris via `fputcsv($out, $sel, ';', '"', '\\')`, header CSV/attachment/no-store.

### EksporController::tunggakan
1. `$data = DaftarTunggakan->susun()` (instance sama dengan layar — tidak ada query salinan).
2. Baris pertama = judul 10 kolom; per kelompok per tagihan tulis 10 kolom.
3. Nama berkas memuat tanggal_acuan; unduh via EksporCsv.

### EksporController::pembayaran
1. Validasi dari/sampai required.
2. Query + eager (termasuk `verifikasi` dan `pembalik` untuk kolom Pemeriksaan/Ditarik kembali).
3. Judul 13 kolom; per baris tulis kolom (Pemeriksaan dari `statusVerifikasi()`).
4. Nama berkas memuat rentang; unduh via EksporCsv.

## Edge case
- Penghuni memanggil `/api/tunggakan` → 403 (`Peran Anda tidak berhak mengakses sumber daya ini.`); tamu → 401.
- `/api/tunggakan` di labu tanggal batas: hari terlambat 30 → kelompok 0_30; 31 → 31_60; 61 → lebih_60; negatif → belum_jatuh_tempo (orang belum waktunya bayar bukan penunggak).
- `X-Simulasi-Tanggal` menggeser seluruh daftar (tanggal_acuan di data + header X-Tanggal-Sistem); tanpa demo mode → header diabaikan, `simulasi: false`, `demo_mode: false`.
- Ekspor rekap dengan rentang default (tanpa param) → nama berkas memakai rentang efektif (awal bulan ini–hari ini), bukan kosong.
- Teks penghuni berawalan `=`, `+`, `-`, `@` (mis. nama `=HYPERLINK(...)`) → dikutip `'` di depan, TIDAK dievaluasi Excel. Angka `-500000` pembalik tetap mentah tanpa kutip.
- Angka uang SELALU mentah (`1500000`), bukan `Rp 1.500.000` — supaya bisa di-SUM di Excel.
- Ekspor tunggakan/pembayaran: TIDAK boleh ada baris satu-sel (blok ringkasan) — baris pertama harus judul kolom.
- Kelompok "Tanpa metode" di ekspor rekap hanya muncul bila `transaksi > 0`; blok "Uang tunai di tangan" hanya bila ada tunai di rentang.
- Pengelola boleh `ekspor/tunggakan` & `ekspor/pembayaran`, TIDAK boleh `ekspor/rekap` (403).

## Kolom DB yang disentuh
- `tagihan` (baca): id, kontrak_id, periode, pokok, jatuh_tempo, status, kebijakan_terpakai, tarif_denda_persen, plafon_persen, masa_tenggang, denda_dimaafkan.
- `pembayaran` (baca): id, tagihan_id, pembalik_id, jumlah, tanggal_pembayaran, metode, sumber, referensi, dicatat_oleh, diterima_oleh, catatan; `verifikasi_pembayaran` (baca, untuk kolom Pemeriksaan): keputusan terakhir per pembayaran.
- `kontrak` (baca): kamar_id, penghuni_id, tgl_masuk, tgl_keluar (untuk hunian via rekap). `penghuni`: nama. `kamar`: nomor, status_huni. `users` (baca): id, name.
- Tidak ada INSERT/UPDATE/DELETE pada endpoint ini (baca murni; tanpa audit/notifikasi).
