# Notes paritas: PembayaranController — index, penerima, tunaiSaya, verifikasi, balik, rekap

Sumber utama:
- `api/app/Http/Controllers/Api/PembayaranController.php` (1–315)
- `api/app/Http/Requests/Api/VerifikasiPembayaranRequest.php` (1–58)
- `api/app/Http/Resources/PembayaranResource.php` (1–112)
- `api/app/Domain/Pembayaran/PencatatVerifikasi.php` (1–94)
- `api/app/Domain/Pembayaran/PembalikPembayaran.php` (1–182)
- `api/app/Domain/Pembayaran/RekapPendapatan.php` (1–363)
- `api/app/Domain/Pembayaran/MetodePembayaran.php` (1–117)
- `api/app/Domain/Pembayaran/VerifikasiDitolak.php` (1–22)
- `api/app/Domain/Billing/PembayaranDitolak.php` (1–212)
- `api/app/Domain/Notifikasi/Pemberitahu.php` (344–383), `Peristiwa.php` (60–63, 89–103, 121–131), `Penerima.php` (32–39), `PengaturanKanal.php` (23–42)
- `api/app/Notifications/NotifikasiKos.php` (46–55)
- `api/app/Models/Pembayaran.php`, `VerifikasiPembayaran.php`, `Tagihan.php`, `User.php`
- `api/routes/api.php` (128, 159, 277–278, 394–405, 550–563)
- `api/bootstrap/app.php` (83–111) + middleware `PaksaJson`, `SimulasiTanggal`, `TanpaCache`, `WajibGantiSandi`, `PastikanPeran`, `PastikanWewenang`
- `api/lang/id/validation.php` (attributes: 185–226)
- Migrasi: `2026_10_22_160100_create_pembayaran_table.php`, `2026_10_29_090100_create_verifikasi_pembayaran_table.php`, `2026_11_05_090000_add_pembalik_to_pembayaran.php`, `2026_10_29_090000_add_metode_to_pembayaran.php`

Konvensi global (berlaku semua endpoint /api/*):
- Prefix semua rute: `/api` (routes/api.php di dalam grup `Route::middleware('auth:sanctum')`, api prefix bawaan Laravel).
- Semua respons sukses `{ "data": ... }`, error `{ "message": "...", "errors": {...} }` (routes/api.php header comment 42–44, SPEC A7).
- Stack middleware grup `api` (bootstrap/app.php 91–111): `PaksaJson` (JSON selalu), `SimulasiTanggal` (reset + baca header `X-Simulasi-Tanggal`; hanya berlaku saat `APP_DEMO_MODE=true`; setiap respons diberi header `X-Simulasi-Dipakai: true|false`, dan `X-Tanggal-Sistem: YYYY-MM-DD` bila dipakai), `CatatPermintaanGagal` (log respons >=400), `TanpaCache` (JSON → `Cache-Control: no-store, private`).
- Grup `auth:sanctum` menahan akun yang wajib ganti sandi (`WajibGantiSandi`, route-name whitelist) → 403 body `{"message":"Kata sandi akun ini harus diganti sebelum aplikasi bisa dipakai.","kode":"wajib_ganti_sandi"}`.
- `peran:...` salah peran → 403 `{"message":"Peran Anda tidak berhak mengakses sumber daya ini."}`; tanpa login → 401 `{"message":"Belum terautentikasi."}` (bentuk JSON paksaJson).
- `wewenang:x` → pemilik selalu lolos; pengelola lolos bila punya wewenang; lainnya 403 `{"message":"Akun Anda tidak memiliki wewenang untuk tindakan ini."}`.
- APP_LOCALE=id, timezone Asia/Jakarta.

## Endpoint
| Method+Path | Middleware | Controller method | Status codes |
|---|---|---|---|
| GET /api/pembayaran | auth:sanctum, WajibGantiSandi, peran:pemilik,pengelola | `index` | 200; 422 (validasi rentang / per_page); 401; 403 (penghuni / wajib_ganti_sandi) |
| GET /api/pembayaran/penerima | auth:sanctum, WajibGantiSandi, peran:pemilik,pengelola | `penerima` | 200; 401; 403 |
| GET /api/pembayaran/tunai-saya | auth:sanctum, WajibGantiSandi, peran:pemilik,pengelola | `tunaiSaya` | 200; 422 (dari/sampai invalid); 401; 403 |
| GET /api/rekap | auth:sanctum, WajibGantiSandi, **peran:pemilik** | `rekap` | 200; 422; 401; 403 (pengelola & penghuni — REV-SEC-06) |
| POST /api/pembayaran/{pembayaran}/verifikasi | auth:sanctum, WajibGantiSandi, wewenang:verifikasi_pembayaran | `verifikasi` | 201; 403 (REV-FIN-03 catatan sendiri); 422 (validasi / VerifikasiDitolak); 404 (id tidak ada); 401 |
| POST /api/pembayaran/{pembayaran}/pembalik | auth:sanctum, WajibGantiSandi, wewenang:verifikasi_pembayaran | `balik` | 201; 422 (validasi / PembayaranDitolak); 404; 401; 403 |

Route names: `pembayaran.index`, `pembayaran.penerima`, `pembayaran.tunai-saya`, `rekap.index`, `pembayaran.verifikasi`, `pembayaran.pembalik`.

## Request

### GET /api/pembayaran (index)
Query string (validasi inline `$request->validate`):
- `dari` — required, `date_format:Y-m-d`
- `sampai` — required, `date_format:Y-m-d`, `after_or_equal:dari`
- `per_page` — opsional; bila **filled** divalidasi `integer`, `min:1`, `max:200`

Pesan validasi (lang/id/validation.php + attributes):
- `dari.required` → `dari wajib diisi.` — catatan: `dari` TIDAK ada di peta attributes, jadi ditampilkan apa adanya ("dari", bukan kata berbahasa Indonesia)
- `dari.date_format` → `dari harus berformat :format.` (mis. `dari harus berformat Y-m-d.`)
- `sampai.after_or_equal` → `sampai harus tanggal setelah atau sama dengan :date.` (:date = nilai `dari`)
- `per_page.integer` → `per_page harus berupa bilangan bulat.`
- `per_page.min` → `per_page harus setidaknya :min.` → `per_page harus setidaknya 1.`
- `per_page.max` → `per_page tidak boleh lebih besar dari :max.` → `per_page tidak boleh lebih besar dari 200.`

Bentuk `message` 422 Laravel: pesan error PERTAMA + ` (and N more errors)` bila ada beberapa (ValidationException::summarize).

Contoh valid: `GET /api/pembayaran?dari=2026-11-01&sampai=2026-11-30` atau `...&per_page=50`.

### GET /api/rekap & GET /api/pembayaran/tunai-saya
- `dari` — nullable, `date_format:Y-m-d`
- `sampai` — nullable, `date_format:Y-m-d`, `after_or_equal:dari`
Default: `dari` = awal bulan `hariIni()` (WaktuSistem), `sampai` = `hariIni()`. Parsing `CarbonImmutable::createFromFormat('!Y-m-d', ...)`.

### POST /api/pembayaran/{pembayaran}/verifikasi (FormRequest VerifikasiPembayaranRequest)
Body JSON:
- `keputusan` — required, string, `Rule::in(['terima','tolak'])`
- `catatan` — nullable, `required_if:keputusan,tolak`, string, max:255

Pesan VERBATIM (dari `messages()`):
- `keputusan.required` → `Keputusan verifikasi wajib dipilih.`
- `keputusan.in` → `Keputusan verifikasi harus "terima" atau "tolak".`
- `catatan.required_if` → `Penolakan harus menyebutkan alasannya.`
- `catatan.max` → `Catatan terlalu panjang (maksimal 255 karakter).`

Contoh valid: `{"keputusan":"tolak","catatan":"Bukti transfer buram, tidak terbaca."}`

### POST /api/pembayaran/{pembayaran}/pembalik (balik)
Body JSON:
- `alasan` — required, string, max:255 (validasi inline controller)

Pesan validasi:
- `alasan.required` → `alasan wajib diisi.` (`alasan` ADA di peta attributes → "alasan")
- `alasan.max` → `alasan tidak boleh lebih dari :max karakter.` → `alasan tidak boleh lebih dari 255 karakter.`

Contoh valid: `{"alasan":"Salah ketik, seharusnya 300.000"}`

## Response (per status)

### GET /api/pembayaran — 200 (tanpa per_page)
```json
{
  "data": [ <PembayaranResource>, ... ],
  "meta": { "dari": "2026-11-01", "sampai": "2026-11-30", "metode": { "tunai": "Tunai", "transfer": "Transfer bank", "qris": "QRIS", "gateway": "Payment gateway" } }
}
```
Dengan `per_page` → meta tambah `per_page`, `halaman`, `halaman_terakhir`, `total`; `data` hanya item halaman berjalan.

Query: `whereBetween('tanggal_pembayaran', [dari, sampai])`, eager `verifikasi`, `pencatat`, `penerima`, `pembalik`, `tagihan.kontrak.penghuni`, `tagihan.kontrak.kamar`, `orderByDesc('tanggal_pembayaran')`, `orderByDesc('id')`.

### PembayaranResource — field-by-field (urutan sesuai toArray)
| Field | Sumber |
|---|---|
| `id` | pembayaran.id |
| `tagihan_id` | kolom |
| `pembalik_id` | kolom (null bila bukan pembalik) |
| `adalah_pembalik` | computed `pembalik_id !== null` |
| `sudah_dibalik` | `whenLoaded('pembalik', fn => pembalik !== null)` — **kunci HILANG sama sekali bila relasi pembalik tidak dimuat; false ≠ null** |
| `jumlah` | `(int) jumlah` — int rupiah (cast decimal:0) |
| `tanggal_pembayaran` | `Y-m-d` (toDateString) |
| `metode` | kolom, null untuk baris lama pre-T20 |
| `metode_label` | null→`"Tidak tercatat"`; else label map / nilai mentah |
| `sumber` | kolom |
| `sumber_label` | `labelSumber()[sumber] ?? sumber` → "Dicatat manual" / "Webhook gateway" |
| `referensi` | kolom (nullable) |
| `dicatat_oleh` | kolom user id |
| `dicatat_oleh_nama` | `whenLoaded('pencatat')` → `pencatat?->name` |
| `diterima_oleh` | kolom |
| `diterima_oleh_nama` | `whenLoaded('penerima')` → `penerima?->name` |
| `penghuni_nama` | `relationLoaded('tagihan')` ? `tagihan?->kontrak?->penghuni?->nama` : null |
| `kamar_nomor` | `relationLoaded('tagihan')` ? `tagihan?->kontrak?->kamar?->nomor` : null |
| `tagihan_periode` | `relationLoaded('tagihan')` ? `tagihan?->periode?->toDateString()` : null |
| `verifikasi_terakhir` | null ATAU objek `{id, keputusan, catatan, diverifikasi_oleh, diverifikasi_pada (ISO8601 created_at)}` — baris TERAKHIR (order by id asc → `->last()`) |
| `catatan` | kolom (nullable) |
| `dicatat_pada` | `created_at?->toIso8601String()` |

`verifikasi_terakhir` baca dari relasi termuat bila ada (`verifikasi->last()`), else query `verifikasi()->latest('id')->first()`.

### GET /api/pembayaran/penerima — 200
```json
{ "data": [ { "id": 2, "nama": "Sari Pengelola", "peran": "pengelola" }, ... ] }
```
Query: `User whereIn peran [pemilik, pengelola]`, `orderBy('name')`, kolom `id,name,peran`.

### GET /api/pembayaran/tunai-saya — 200
```json
{
  "data": {
    "dari": "2026-11-01", "sampai": "2026-11-30",
    "jumlah": 500000, "transaksi": 1,
    "pembalik": { "jumlah": -500000, "transaksi": 1 },
    "catatan": "Uang tunai yang tercatat Anda terima pada rentang ini. Sistem belum mencatat setoran, jadi angka ini belum dikurangi setoran apa pun."
  },
  "meta": { "penerima_id": 2, "penerima_nama": "Sari Pengelola", "simulasi": false, "demo_mode": true }
}
```
Filter SQL: `metode = 'tunai' AND diterima_oleh = <user id> AND whereBetween tanggal_pembayaran`; agregat COUNT FILTER pembalik/non-pembalik.

### GET /api/rekap — 200 (hanya pemilik)
`data` = hasil `RekapPendapatan::susun(dari, sampai)`:
- `dari`, `sampai` — string Y-m-d
- `total` — int `SUM(jumlah)` rentang (net, pembalik negatif ikut)
- `jumlah_transaksi` — int, hanya baris non-pembalik
- `pembalik` — `{ jumlah: <int negatif>, transaksi: <int> }`
- `per_metode` — list lengkap untuk 4 metode (wadah disiapkan lengkap, nol bila kosong): `{ metode, label, jumlah, transaksi }`
- `per_sumber` — list 2 sumber: `{ sumber, label, jumlah, transaksi }`
- `tanpa_metode` — `{ jumlah, transaksi }` (baris metode null)
- `tunai_di_tangan` — `[]` bila tidak ada tunai; else list per pemegang `{diterima_oleh, nama, jumlah, transaksi}` diurutkan `sortByDesc('jumlah')`; nama `'Tidak tercatat'` bila null, `'Akun terhapus'` bila user hilang
- `piutang` — `{ tagihan_terbuka: int, denda_belum_dibayar: int }` (dihitung PenghitungDenda atas tagihan status bukan lunas/dibatalkan; TIDAK masuk total)
- `hunian` — `{ jumlah_kamar, hari, hari_tersedia, hari_terisi, occupancy_rate (float 1 desimal; null bila 0 kamar) }` — hari-kamar, kedua ujung inklusif
- `simulasi` — bool `WaktuSistem::sedangSimulasi()`
- `demo_mode` — bool `config('app.demo_mode')`

Contoh nyata (tes): `total: 0`, `jumlah_transaksi: 1`, `pembalik: {transaksi: 1, jumlah: -500000}`.

### POST verifikasi — 201
```json
{
  "data": {
    "verifikasi": { "id": 1, "keputusan": "terima", "catatan": null, "diverifikasi_pada": "2026-12-01T00:00:00+07:00" },
    "pembayaran": { ...PembayaranResource... }
  }
}
```
`diverifikasi_pada` = `created_at->toIso8601String()`. Pembayaran di-refresh lalu `load(['verifikasi','pencatat','penerima'])` — **`tagihan` TIDAK dimuat**, jadi `penghuni_nama/kamar_nomor/tagihan_periode` = null dan `sudah_dibalik` hilang (whenLoaded pembalik tidak dimuat). Verifikasi tidak mengubah angka / status tagihan.

### POST pembalik — 201
```json
{
  "data": {
    "pembalik": { ...PembayaranResource baris negatif... },
    "pembayaran": { ...PembayaranResource baris asal (sudah_dibalik: true)... },
    "status_tagihan": "belum_bayar"
  }
}
```
Setelah `balik`: `$pembayaran->refresh()->load(['verifikasi','pencatat','penerima','tagihan','pembalik'])` — `tagihan` dimuat supaya `penghuni_nama/kamar_nomor/tagihan_periode` terisi; `pembalik` dimuat supaya `sudah_dibalik: true` benar-benar dikirim.

### Error
- 403 REV-FIN-03 (verifikasi catatan sendiri):
```json
{ "message": "Anda tidak bisa memeriksa pembayaran yang Anda catat sendiri. Minta pemilik atau pengelola lain yang memeriksanya.", "kode": "verifikasi_catatan_sendiri" }
```
- 422 domain verifikasi (`VerifikasiDitolak::tanpaAlasan()` — catatan tolak whitespace-only):
```json
{ "message": "Penolakan pembayaran harus menyebutkan alasannya, supaya yang mencatatnya tahu apa yang perlu diperbaiki dan tidak mencatat ulang baris yang sama.", "errors": { "catatan": [ "<pesan yang sama>" ] } }
```
- 422 domain pembalikan (`PembayaranDitolak`):
  - alasan kosong/whitespace: `Pembalikan pembayaran harus menyebutkan alasannya, supaya angka yang berkurang di rekap bisa dijelaskan.` (errors.alasan)
  - baris pembalik: `Baris ini adalah pembalik, bukan pembayaran. Pembalik tidak bisa dibalik lagi; catat pembayaran baru bila uangnya memang diterima.` (errors.alasan)
  - sudah dibalik: `Pembayaran Rp 500.000 sudah dibalik sebelumnya. Satu pembayaran hanya bisa dibalik sekali.` — nominal `number_format(jumlah, 0, ',', '.')` (errors.alasan)
- 404 ModelNotFound → JSON `{"message":"No query results for model [App\\Models\\Pembayaran] 999999."}` (debug off: masih pesan itu karena HttpException).
- 401/403 middleware seperti tabel endpoint.

## Aturan domain (paritas perilaku)

### verifikasi (PencatatVerifikasi::catat)
1. Controller cek REV-FIN-03 lebih dulu: `user->isPengelola() && (int) pembayaran->dicatat_oleh === (int) user->getKey()` → 403 kode `verifikasi_catatan_sendiri`. **Pemilik dikecualikan** (kos kecil sering satu-satunya pemegang uang).
2. `keputusan` dari request string; `catatan` = `filled('catatan')` ? string : null.
3. Domain: `catatan` di-trim; kosong → null. `keputusan === 'tolak' && catatan === null` → throw `VerifikasiDitolak::tanpaAlasan()` → controller 422 errors.catatan.
4. `DB::transaction`: re-read pembayaran `with('tagihan')->whereKey()->lockForUpdate()->firstOrFail()` (FOR UPDATE — dua pemeriksa bersamaan tidak bisa sama-sama "terakhir").
5. `$sebelum = verifikasi()->latest('id')->first()?->keputusan` (keputusan terakhir sebelum ini).
6. INSERT `VerifikasiPembayaran::create([pembayaran_id, diverifikasi_oleh: auth()->id(), keputusan, catatan])`. Tabel append-only (trigger tolak UPDATE/DELETE). Yang berlaku = baris TERAKHIR, bukan "pernah terima".
7. Audit dalam transaksi sama: `PencatatAudit::catat(aksi: 'pembayaran.verifikasi', entitas: 'pembayaran', entitasId: pembayaran.id, nilaiLama: {verifikasi: $sebelum|null}, nilaiBaru: {verifikasi: keputusan, catatan, jumlah: (int) jumlah, metode})`. `log_audit` row: aktor_id/aktor_nama dari sesi.
8. Commit. Controller refresh + load verifikasi/pencatat/penerima.
9. Notifikasi `Pemberitahu::pembayaranDiverifikasi(pelaku, pencatat, ringkasan, diterima)`:
   - ringkasan = `sprintf('pembayaran Rp %s%s', number_format(jumlah,0,',','.'), tagihan ? ' untuk tagihan ' + periode translatedFormat('F Y') : '')` → contoh `pembayaran Rp 500.000 untuk tagihan November 2026`
   - penerima = `Penerima::pengurus(kecuali pelaku)` + pencatat (bila ≠ pelaku, unique by id)
   - peristiwa `pembayaran.diverifikasi`, judul `'Pembayaran diterima'` / `'Pembayaran ditolak saat pemeriksaan'`, pesan `sprintf('%s memeriksa %s: %s.', pelaku->name, ringkasan, diterima ? 'diterima' : 'ditolak')`, tautan `/pemilik/rekap`
   - kanal: in_app default ON (peristiwa ini kanalBawaan = hanya in_app); baris `notifications` per user aktif dengan data `{peristiwa, label_peristiwa: 'Pembayaran diperiksa', judul, pesan, tautan}`
10. Respons 201 (tidak mengubah `pembayaran.jumlah` maupun `tagihan.status`).

### balik (PembalikPembayaran::balik)
1. Validasi `alasan` required/max 255. `trim(alasan)`; kosong → `PembayaranDitolak::pembalikTanpaAlasan()` → 422 errors.alasan.
2. `DB::transaction`:
   1. Re-read asal `whereKey()->lockForUpdate()->firstOrFail()` (FOR UPDATE).
   2. `asal->adalahPembalik()` → throw `pembalikTidakBisaDibalik()` (422).
   3. `Pembayaran::where('pembalik_id', asal->id)->exists()` → throw `sudahDibalik((int) asal->jumlah)` (422; nominal ter-format).
   4. Kunci tagihan: `Tagihan::whereKey(asal->tagihan_id)->lockForUpdate()->firstOrFail()`.
   5. `$sebelum = (string) tagihan->status`; `$dibayarSebelum = tagihan->totalDibayar()` (SUM pembayaran.jumlah; pakai `total_dibayar` bila withSum).
   6. INSERT baris pembalik: `tagihan_id = asal->tagihan_id`, `pembalik_id = asal->id`, `jumlah = -1 * (int) asal->jumlah`, `metode = asal->metode`, `sumber = 'dicatat_pemilik'`, `referensi = asal->referensi`, `dicatat_oleh = request user id`, `diterima_oleh = asal->diterima_oleh` (disalin, pemegang tunai sama), `tanggal_pembayaran = waktu->hariIni()->toDateString()` (hari ini WaktuSistem, bukan tanggal asal), `catatan = alasan`.
   7. `$dibayarSesudah = tagihan->totalDibayar()`.
   8. Status baru `match`: sebelum `dibatalkan` → tetap `dibatalkan`; `$dibayarSesudah <= 0` → `belum_bayar`; default → `sebagian` (tidak mungkin kembali `lunas` dari pembalik).
   9. UPDATE tagihan: `status`, dan `total_final` = null kecuali status baru `lunas` (total beku dilepas — denda berjalan lagi).
   10. Audit: aksi `'pembayaran.balik'`, entitas `'pembayaran'`, **entitasId = id baris PEMBALIK**, `nilai_lama = {pembayaran_id: asal->id, jumlah: (int) asal->jumlah, status_tagihan: sebelum, dibayar: dibayarSebelum}`, `nilai_baru = {status_tagihan: sesudah, dibayar: dibayarSesudah, pembalik_id: asal->id, jumlah: (int) pembalik->jumlah, alasan: alasan}`.
3. Controller refresh + load (lihat Response). TIDAK ada notifikasi untuk pembalikan (hanya audit).
4. Respons 201 `{pembalik, pembayaran, status_tagihan: tagihan?->status}`.

### rekap / tunaiSaya — lihat field Response. Query inti (satu agregat):
```sql
SELECT metode, sumber, diterima_oleh,
  COUNT(*) FILTER (WHERE pembalik_id IS NULL) AS transaksi,
  COUNT(*) FILTER (WHERE pembalik_id IS NOT NULL) AS pembalik_transaksi,
  SUM(jumlah) AS jumlah,
  COALESCE(SUM(jumlah) FILTER (WHERE pembalik_id IS NOT NULL), 0) AS pembalik_jumlah
FROM pembayaran WHERE tanggal_pembayaran BETWEEN :dari AND :sampai
GROUP BY metode, sumber, diterima_oleh
```
piutang: tagihan `whereNotIn status [lunas, dibatalkan]` + `withSum('pembayaran as total_dibayar','jumlah')`, denda dijumlahkan per PenghitungDenda. hunian: kontrak `tgl_masuk <= sampai AND (tgl_keluar IS NULL OR tgl_keluar >= dari)`, hari terisi = overlap clamp [max(tgl_masuk,dari), min(tgl_keluar ?? sampai)] inklusif.

## Edge case
- **index tanpa per_page** → daftar utuh tanpa halaman; `per_page` HANYA divalidasi/dipakai bila `filled`. `per_page=abc` → 422 `per_page harus berupa bilangan bulat.`
- `sampai < dari` → 422 `sampai harus tanggal setelah atau sama dengan :date.`
- **verifikasi**: pengelola (bahkan dengan wewenang verifikasi) memeriksa catatannya sendiri → 403 `verifikasi_catatan_sendiri`, TIDAK ada baris verifikasi lahir. Pemilik boleh memeriksa catatannya sendiri.
- **verifikasi ulang** menambah baris (bukan menimpa); yang berlaku baris terakhir: terima→tolak = "tolak"; tolak→terima = "terima". nilai_lama audit mencatat keputusan sebelumnya.
- `catatan` terisi tapi whitespace-only pada keputusan tolak → domain trim → null → 422 (pesan VerifikasiDitolak). Validasi `required_if` menangkap null/kosong: `Penolakan harus menyebutkan alasannya.`
- **balik** pada baris pembalik → 422 (`Baris ini adalah pembalik...`). Balik kedua kali → 422 (`Pembayaran Rp 500.000 sudah dibalik sebelumnya...`) — dipilih domain bukan unique-index error.
- Balik pembayaran yang membuat tagihan lunas: `total_final` null kembali, status → `belum_bayar` (bila bersih ≤ 0) atau `sebagian`; tagihan `dibatalkan` tetap `dibatalkan`.
- Baris pembalik muncul di daftar/index: `adalah_pembalik: true`, `jumlah` negatif; baris asal tetap positif dengan `sudah_dibalik: true`.
- `metode` null (baris lama) → `metode_label: "Tidak tercatat"`, masuk kelompok `tanpa_metode` di rekap; `sumber` tetap terisi.
- `diterima_oleh` null pada tunai lama → kelompok `Tidak tercatat` di `tunai_di_tangan`.
- `X-Simulasi-Tanggal` hanya berlaku saat `APP_DEMO_MODE=true`; header salah format diabaikan (bukan 400); `simulasi`/`demo_mode` di meta jujur.
- 404 binding: `/api/pembayaran/999999/verifikasi` → 404 (pesan ModelNotFound di atas).

## Kolom DB yang disentuh
- `pembayaran`: id, tagihan_id (FK), pembalik_id (FK nullable, UNIQUE, index parsial), jumlah decimal(14,0) — positif biasa / negatif pembalik (CHECK `pembayaran_tanda_jumlah`), tanggal_pembayaran date, catatan string nullable (CHECK `pembalik_ada_alasan`: pembalik wajib catatan non-kosong), metode string nullable (CHECK `pembayaran_metode_dikenal` IN tunai/transfer/qris/gateway; CHECK `pembayaran_tunai_ada_pemegang`), sumber (CHECK `pembayaran_sumber_dikenal` IN dicatat_pemilik/gateway_webhook), referensi nullable, dicatat_oleh (FK users, nullOnDelete), diterima_oleh (FK users), created_at. **Trigger `pembayaran_append_only` tolak UPDATE/DELETE; trigger `pembayaran_tolak_pembalik_bertingkat` tolak pembalik dari pembalik.** Index (tagihan_id, tanggal_pembayaran), (tanggal_pembayaran, metode).
- `verifikasi_pembayaran`: id, pembayaran_id FK, diverifikasi_oleh FK users nullable nullOnDelete, keputusan varchar(10) CHECK IN ('terima','tolak'), catatan varchar(255) nullable (CHECK `verifikasi_pembayaran_tolak_beralasan`: tolak wajib catatan NOT NULL), created_at. Trigger append-only. Index (pembayaran_id, id).
- `tagihan`: status (di-UPDATE oleh balik: belum_bayar/sebagian/lunas/dibatalkan), total_final (di-null-kan), pokok, jatuh_tempo, kebijakan_terpakai (JSON), tarif_denda_persen/plafon_persen/masa_tenggang (kolom lama), denda_dimaafkan.
- `log_audit`: aktor_id, aktor_nama, aksi (`pembayaran.verifikasi` / `pembayaran.balik`), entitas `pembayaran`, entitas_id, nilai_lama/nilai_baru (JSON), dibuat_pada.
- `users` (baca): id, name, peran.
- `notifications` (insert via notify): data peristiwa/judul/pesan/tautan.
