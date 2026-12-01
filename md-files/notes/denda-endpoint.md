# Notes paritas: DendaController (GET /tagihan/{tagihan}/denda) + pratinjau-denda

Sumber utama:
- `api/app/Http/Controllers/Api/DendaController.php` (1–36)
- `api/app/Http/Controllers/Api/KebijakanController.php` (148–192 pratinjauDenda)
- `api/app/Domain/Billing/PenghitungDenda.php` (1–248)
- `api/app/Domain/Billing/HasilDenda.php` (1–127)
- `api/app/Domain/Billing/DendaTerpilih.php` (1–201)
- `api/app/Domain/Billing/Kalkulator.php` (denda: 198–235, 244–255, 267–301, 341–429; persenKeRatusan 491–505)
- `api/app/Domain/Kebijakan/PilihanKebijakan.php` (DENDA_* 89–95)
- `api/app/Domain/Kebijakan/PenyelesaiKebijakan.php` (kebijakan)
- `api/app/Models/Tagihan.php` (scopeTerlihatOleh, tanggalPokokLunas, totalDibayar)
- `api/app/Support/WaktuSistem.php` (1–137)
- `api/routes/api.php` (576–582: tagihan.show/tagihan.denda; 362–367: kebijakan.pratinjau-denda)
- `api/app/Http/Middleware/SimulasiTanggal.php` (1–54)
- `api/lang/id/validation.php`
- `api/tests/Feature/DendaHttpTest.php` (angka contoh)

Konvensi global (prefix /api, {data}, middleware api stack) — sama dengan notes `pembayaran-verifikasi.md`.

## Endpoint
| Method+Path | Middleware | Controller method | Status codes |
|---|---|---|---|
| GET /api/tagihan/{tagihan}/denda | auth:sanctum, WajibGantiSandi (tanpa grup peran — pintu bersama) | `DendaController::show` | 200; 404 (id tak ada ATAU tagihan milik penghuni lain — scope terlihatOleh); 401; 403 (wajib_ganti_sandi) |
| GET /api/kebijakan/pratinjau-denda | auth:sanctum, WajibGantiSandi, peran:pemilik,pengelola | `KebijakanController::pratinjauDenda` | 200; 422 (validasi); 401; 403 |

Route names: `tagihan.denda`, `kebijakan.pratinjau-denda`.

**Akses denda** (routes/api.php 573–582): terbuka untuk pemilik, pengelola, DAN penghuni pemilik tagihan. Isi disaring scope `Tagihan::terlihatOleh($user)`: pengurus (pemilik+pengelola) lolos seluruhnya; penghuni hanya `milikPenghuni(user->penghuni_id ?? 0)` — id 0 tak pernah cocok (akun yatim tak melihat apa pun). Tagihan orang lain → **404, bukan 403** (403 membocorkan keberadaan tagihan itu — R-07).

## Request

### GET /api/tagihan/{tagihan}/denda
Tanpa parameter body/query. Header opsional `X-Simulasi-Tanggal: YYYY-MM-DD` (hanya berlaku `APP_DEMO_MODE=true`; format ketat `!Y-m-d`; tidak sah → diabaikan, bukan error; middleware reset tiap permintaan).

### GET /api/kebijakan/pratinjau-denda
Query/body (validasi inline):
- `pokok` — required, integer, min:0, max:1000000000000
- `hari_terlambat` — required, integer, min:0, max:3650
- `berlaku_pada` — nullable, date_format:Y-m-d

Pesan validasi (lang/id + attributes; `pokok`/`hari_terlambat`/`berlaku_pada` TIDAK ada di peta attributes → nama kolom apa adanya):
- `pokok wajib diisi.` / `pokok harus berupa bilangan bulat.` / `pokok harus setidaknya 0.` / `pokok tidak boleh lebih besar dari 1000000000000.`
- `hari_terlambat wajib diisi.` / `hari_terlambat harus berupa bilangan bulat.` / `hari_terlambat harus setidaknya 0.` / `hari_terlambat tidak boleh lebih besar dari 3650.`
- `berlaku_pada harus berformat :format.`

`berlaku_pada` kosong → pakai `hariIni()` WaktuSistem. Kebijakan yang dipakai = kebijakan **berlaku** (PenyelesaiKebijakan TIPE_DENDA pada periode itu), bukan nilai yang sedang diketik di layar.

Contoh valid: `GET /api/kebijakan/pratinjau-denda?pokok=1500000&hari_terlambat=37&berlaku_pada=2026-11-01`.

## Response (per status)

### GET /api/tagihan/{tagihan}/denda — 200
Bentuk `HasilDenda::toArray()` (19 field, persis urutan toArray):
```json
{ "data": {
  "tipe": "persen_harian",
  "bentuk": "persen",
  "berjalan": true,
  "pokok": 1500000,
  "jatuh_tempo": "2026-10-15",
  "tanggal_acuan": "2026-11-21",
  "hari_terlambat": 37,
  "masa_tenggang": 7,
  "hari_denda": 30,
  "denda": 450000,
  "denda_sebelum_maaf": 450000,
  "dimaafkan": 0,
  "ada_pemaafan": false,
  "plafon": 450000,
  "sisa_hari_ke_plafon": 0,
  "total": 1950000,
  "status": "belum_bayar",
  "berhenti": false,
  "alasan_berhenti": ""
} }
```
Sumber tiap field:
- `tipe` — salah satu `PilihanKebijakan::DENDA_*`: `persen_harian` / `persen_bulanan` / `nominal_tetap` / `tanpa_denda` (dibaca dari `tagihan.kebijakan_terpakai['denda']['tipe']`, fallback kolom lama).
- `bentuk` — `DendaTerpilih::bentukDari(tipe)` → `"persen"` | `"nominal"` | `"tanpa"`.
- `berjalan` — `bentuk === 'persen'` (bool). `berjalan:false` mencakup DUA bentuk berbeda (nominal_tetap & tanpa_denda) — layar harus baca `bentuk` untuk memilih kalimat.
- `pokok` — `(int) tagihan.pokok` (pokok beku penuh; sebagian bayar TIDAK menurunkan dasar denda).
- `jatuh_tempo` — `Y-m-d` dari tagihan.jatuh_tempo.
- `tanggal_acuan` — `WaktuSistem::hariIni()` `Y-m-d`.
- `hari_terlambat` — `WaktuSistem::selisihHari(jatuhTempo, acuan)` (bertanda; negatif = belum jatuh tempo; epoch-days intdiv 86400).
- `masa_tenggang` — dari bentuk denda.
- `hari_denda` — `max(0, hariTerlambatDenda - masa_tenggang)`.
- `denda` — setelah pemaafan: `max(0, dendaSebelumMaaf - dimaafkan)`.
- `denda_sebelum_maaf` — sebelum pemaafan dikurangkan (REV-FIN-07).
- `dimaafkan` — `(int) tagihan.denda_dimaafkan`.
- `ada_pemaafan` — `dimaafkan > 0`.
- `plafon` — `null` bila bentuk tidak berplafon (nominal/tanpa; atau persen dengan plafon_persen '0.00'); else int `bagiBulatHalfUp(pokok * plafonRatusan, 10000)`.
- `sisa_hari_ke_plafon` — `null` bila tidak berplafon; else `max(0, hariHinggaPlafon - hariDenda)` (0 bila sudah di plafon).
- `total` — `pokok + denda` (method `total()`; yang harus dibayar penghuni).
- `status` — `(string) tagihan.status`.
- `berhenti` — true bila status lunas/dibatalkan, ATAU denda dibekukan karena pokok lunas (acuanDenda < acuan).
- `alasan_berhenti` — `'Tagihan sudah lunas.'` | `'Tagihan dibatalkan.'` | `"Pokok tagihan sudah dibayar penuh pada <tanggal>, jadi denda berhenti bertambah."` | `''`.

Contoh nyata dari tes (pokok 1.500.000, 1%/hari, plafon 30%, tenggang 7, jatuh tempo 2026-10-15):
- acuan 2026-10-22 → `hari_terlambat 7, denda 0` (hari terakhir tenggang)
- acuan 2026-10-23 → `hari_terlambat 8, hari_denda 1, denda 15000, total 1515000, sisa_hari_ke_plafon 29`
- acuan 2026-11-21 → `hari_terlambat 37, hari_denda 30, denda 450000 = plafon, sisa_hari_ke_plafon 0`
- acuan 2026-10-10 → `hari_terlambat -5, denda 0`
- nominal 100.000: acuan 2026-11-14 → denda 100.000 (1 bulan); 2026-11-15 → 200.000 (2 bulan); `plafon: null`
- persen_bulanan 2%/30% tenggang 7, acuan 2026-10-23 → `denda 30000, plafon 450000`
- tagihan lunas → `denda 0, berhenti true, alasan_berhenti "Tagihan sudah lunas."` (dimaafkan tetap dilaporkan)

### GET /api/kebijakan/pratinjau-denda — 200
```json
{ "data": {
  "denda": <int>,
  "plafon": <int|null>,
  "hari_denda": <int>,
  "bentuk": "persen|nominal|tanpa",
  "nilai": "<nilai kebijakan denda berlaku>"
} }
```
`denda` = `Kalkulator::hitungDendaMenurut(dendaTerpilih, pokok, hari_terlambat)`; `plafon` = `plafonDendaMenurut` (null bila tak berplafon); `hari_denda` = `hariDenda(hari_terlambat, masaTenggang)`; `nilai` = nilai baris `kebijakan_kos` (tipe denda) yang berlaku pada `berlaku_pada`/hariIni.

Bila kebijakan denda BELUM ditetapkan → 200 dengan:
```json
{ "data": null, "meta": { "alasan": "Kebijakan denda belum ditetapkan." } }
```

### Error
- 404: tagihan tidak ada / milik penghuni lain → JSON `{"message":"No query results for model [App\\Models\\Tagihan] <id>."}`.
- 422 pratinjau (validasi biasa).
- 401/403 middleware.
- `UnexpectedValueException` (tipe denda tak dikenal di arsip `kebijakan_terpakai`) — lewat HTTP menjadi 500; pesan: `Bentuk denda "<tipe>" pada dokumen kebijakan tagihan tidak dikenal.`

## Aturan domain (paritas perilaku)

### DendaController::show
1. Query ulang: `Tagihan::query()->terlihatOleh($request->user())->findOrFail($tagihan->getKey())` — penghuni hanya tagihan miliknya (via `whereHas kontrak penghuni_id`), pengurus semua.
2. `PenghitungDenda::hitung($tagihan)`:
   1. `$acuan = WaktuSistem::hariIni()`; `$jatuhTempo = parse(tagihan->jatuh_tempo)->startOfDay()`.
   2. `$denda = bentukDenda(tagihan)`: baca `kebijakan_terpakai['denda']` bila array dengan `tipe` (dokumen beku — menang atas kolom lama); else fallback kolom lama `tarif_denda_persen` (`null` → `tanpaDenda()`; else `persenHarian(tarif, plafon_persen, masa_tenggang)`). Tipe tak dikenal → `UnexpectedValueException`.
   3. `$pokok`, `$plafon = Kalkulator::plafonDendaMenurut`, `$dimaafkan = tagihan->denda_dimaafkan`.
   4. Status `lunas` / `dibatalkan` → HasilDenda berhenti: denda 0, `hariDenda 0`, `sisaHariKePlafon null`, `alasanBerhenti` VERBATIM `'Tagihan sudah lunas.'` / `'Tagihan dibatalkan.'`, `berhenti true`; `hariTerlambat` tetap dihitung dari acuan nyata; `dimaafkan` tetap dilaporkan.
   5. REV-FIN-07: `$tanggalPokokLunas = tagihan->tanggalPokokLunas()` — telusuri baris `pembayaran` urut tanggal (kumulatif termasuk pembalik negatif; `>= pokok` → tanggal baris itu). Bila `< acuan` → `$acuanDenda = tanggalPokokLunas` (**denda dibekukan, bukan dinolkan**); else `$acuanDenda = acuan`.
   6. `$hariTerlambat = selisihHari(jatuhTempo, acuan)`; `$hariTerlambatDenda = selisihHari(jatuhTempo, acuanDenda)`.
   7. `$dendaSebelumMaaf = Kalkulator::hitungDendaMenurut(denda, pokok, hariTerlambatDenda)`; `$hariDenda = hariDenda(hariTerlambatDenda, masaTenggang)`.
   8. `$dendaRupiah = max(0, dendaSebelumMaaf - dimaafkan)` (pemaafan lebih besar → 0, bukan negatif).
   9. `sisaHari`: bila berplafon → `hariHinggaPlafon(tarif_persen, plafon_persen, masa_tenggang)`; `> 0 ? max(0, itu - hariDenda) : 0`; else null.
   10. `$dibekukan = acuanDenda < acuan` → `berhenti: true`, `alasanBerhenti: "Pokok tagihan sudah dibayar penuh pada <acuanDenda Y-m-d>, jadi denda berhenti bertambah."` else `''`.
3. Respons `{data: hasil->toArray()}`. Baca murni — tanpa transaksi/audit/notifikasi.

### Rumus Kalkulator (paritas angka, semua int, half-up tanpa float)
- `persenKeRatusan`: regex `^(\d+)(?:\.(\d{1,2}))?$` → `bulat*100 + pecahan2digit` ("1.00"→100, "30"→3000); teks tak valid → `InvalidArgumentException "Persentase harus berbentuk angka dengan paling banyak 2 desimal, diterima \"<teks>."`.
- `bagiBulatHalfUp(a, b)`: `intdiv` + `sisa*2 >= b → +1`.
- `hitungDendaMenurut(denda, pokok, hariTerlambat)`: `hariTerlambat <= masa_tenggang` → 0. Else per tipe:
  - `tanpa_denda` → 0
  - `nominal_tetap` → `nominal * bulanTerlambat(hariDenda)`; `bulanTerlambat = intdiv(hariDenda+29, 30)` (ceil ke bulan; 1 hari = 1 bulan)
  - `persen_bulanan` → `min(bagiBulatHalfUp(pokok*bulan*tarifRatusan, 10000), bagiBulatHalfUp(pokok*plafonRatusan, 10000))`
  - `persen_harian` → `hitungDenda(pokok, hariTerlambat, param)`: hariDenda dipatok `min(hariDenda, intdiv(plafonRatusan+tarifRatusan-1, tarifRatusan))` bila tarif>0; `denda = bagiBulatHalfUp(pokok*hariDenda*tarifRatusan, 10000)`; `plafon = bagiBulatHalfUp(pokok*plafonRatusan, 10000)`; hasil `min(denda, plafon)`.
- `plafonDendaMenurut`: null bila tak berplafon; else `bagiBulatHalfUp(pokok*plafonRatusan, 10000)`.
- `hariHinggaPlafon`: tarif<=0 → 0; else `intdiv(plafonRatusan+tarifRatusan-1, tarifRatusan)` (1%/30% → 30).
- Dihitung SEKALI JALAN dari hari terlambat (bukan akumulasi harian — pembulatan tak menumpuk).

### KebijakanController::pratinjauDenda
1. Validasi pokok/hari_terlambat/berlaku_pada.
2. `$periode` = `berlaku_pada` (Carbon::parse) atau `hariIni()->toDateString()`.
3. `$baris = PenyelesaiKebijakan->kebijakan(TIPE_DENDA, periode)` — baris `kebijakan_kos` berlaku; null → `{data: null, meta: {alasan: "Kebijakan denda belum ditetapkan."}}` (masih 200).
4. `DendaTerpilih::dariNilai(nilai, persen, plafon_persen, masa_tenggang, nominal)` — nilai tak dikenal → `UnexpectedValueException "Nilai kebijakan denda \"<nilai>\" tidak dikenal."`.
5. Respons `{data: {denda, plafon, hari_denda, bentuk, nilai}}` (Kalkulator yang sama dengan tagihan sungguhan — pratinjau tak menjanjikan angka yang belum disimpan).

## Edge case
- Penghuni membuka denda tagihan ORANG LAIN → 404 (bukan 403; scope terlihatOleh — angka denda tidak sensitif tapi keberadaan tagihan orang lain tidak boleh bocor).
- Penghuni membuka denda TAGIHANNYA SENDIRI → 200 (berhak tahu angka yang harus ia bayar — T9).
- Sebelum jatuh tempo: `hari_terlambat` NEGATIF, `denda 0`.
- Dalam masa tenggang hari terakhir: `hari_terlambat == masa_tenggang` → denda 0 (inklusif `<=`).
- Plafon tercapai: 1%/hari plafon 30% → hari terlambat 37 (hari denda 30) tepat `denda == plafon`, `sisa_hari_ke_plafon 0`; setahun kemudian tetap `denda == plafon` (hariDenda dipatok).
- Nominal tetap: `plafon null`, `berjalan false`, `bentuk "nominal"`; nominal naik per BULAN terlambat (ceil 30-hari); tenggang nominal selalu 0.
- Tanpa denda: `bentuk "tanpa"`, `berjalan false`, denda 0 selamanya.
- Pokok lunas sebagian: dasar denda tetap POKOK PENUH (bukan sisa) — `status sebagian` tetap `pokok 1500000`; `berhenti false` bila pokok belum penuh.
- Pokok lunas penuh + tanggal simulasi SETELAH tanggal pokok lunas: denda dibekukan pada tanggal lunas (`berhenti true`, alasan `"Pokok tagihan sudah dibayar penuh pada <tgl>, jadi denda berhenti bertambah."`); tanggal pokok lunas di MASA DEPAN relatif simulasi → pakai acuan nyata (`min` implisit lewat lessThan).
- Tagihan lunas/dibatalkan: denda 0 + `berhenti true` + alasan VERBATIM, TIDAK memedulikan tanggal; `dimaafkan` tetap dilaporkan.
- Tagihan lama tanpa `kebijakan_terpakai` (pre-T17): fallback `tarif_denda_persen` kolom lama (juga null → tanpaDenda → denda 0). Kebijakan denda diubah HARI INI tidak mengubah tagihan lama (dokumen beku menang).
- `X-Simulasi-Tanggal`: `besok` / `2026-13-45` → diabaikan (`X-Simulasi-Dipakai: false`, 200); tidak bocor ke permintaan berikutnya (reset middleware); header dikirim tapi demo mode mati → `X-Simulasi-Dipakai: false`, `tanggal_acuan` = hari nyata.
- Pratinjau tanpa kebijakan denda tersimpan → `{data: null, meta.alasan: "Kebijakan denda belum ditetapkan."}` status 200.

## Kolom DB yang disentuh
- `tagihan` (baca): id, kontrak_id, pokok, jatuh_tempo, status, kebijakan_terpakai (JSON dokumen beku `{denda: {tipe, persen, plafon_persen, masa_tenggang, nominal}}`), tarif_denda_persen, plafon_persen, masa_tenggang (kolom lama nullable), denda_dimaafkan.
- `pembayaran` (baca, via tanggalPokokLunas & totalDibayar): jumlah (kumulatif bertanda, pembalik negatif ikut), tanggal_pembayaran.
- `kebijakan_kos` (baca, pratinjau): tipe (TIPE_DENDA), nilai, persen, plafon_persen, masa_tenggang, nominal, berlaku_dari.
- `kontrak` (baca, scope): penghuni_id. `users` (baca): peran, penghuni_id.
- Tidak ada INSERT/UPDATE/DELETE (baca murni; tanpa audit/notifikasi).
