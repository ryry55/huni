# Notes paritas: Portal penghuni

Sumber:
- `C:\Users\ACER\project_rpl\api\app\Http\Controllers\Api\PortalPenghuniController.php` (L29–137)
- `C:\Users\ACER\project_rpl\api\routes\api.php` (L182–233, grup `peran:penghuni` di dalam `WajibGantiSandi`)
- `C:\Users\ACER\project_rpl\api\app\Http\Resources\TagihanResource.php`, `AturanResource.php`, `KontrakResource.php`, `RekeningResource.php`
- `C:\Users\ACER\project_rpl\api\app\Domain\Billing\PenghitungDenda.php`, `Kalkulator.php`, `HasilDenda.php`, `DendaTerpilih.php`
- `C:\Users\ACER\project_rpl\api\app\Support\WaktuSistem.php`, `app\Models\{Tagihan,AturanKos,Rekening,Kontrak,Penghuni,TagihanRincian,Pembayaran}.php`, `config/sanctum.php`

Semua endpoint di modul ini hidup di dalam `Route::middleware('auth:sanctum')` → `Route::middleware(WajibGantiSandi::class)` → `Route::middleware(PastikanPeran::class.':penghuni')`. Prefix runtime: `/api` (rute file ditulis tanpa prefix).

## Endpoint

| Method+Path | Middleware (urutan) | Controller method | Status codes |
|---|---|---|---|
| GET `/api/penghuni/tagihan` | auth:sanctum → WajibGantiSandi → peran:penghuni | `PortalPenghuniController@tagihan` | 200; 401 (tanpa token); 403 `wajib_ganti_sandi` (akun ditahan); 403 peran (pemilik/pengelola memanggil) |
| GET `/api/penghuni/aturan` | idem | `@aturan` | 200; 401; 403 (dua jenis) |
| GET `/api/penghuni/rekening` | idem | `@rekening` | 200; 401; 403 (dua jenis) |
| GET `/api/penghuni/kontrak` | idem | `@kontrak` | 200 (selalu, `data` bisa null); 401; 403 (dua jenis) |

Tidak ada parameter path/body di keempatnya. Tidak ada query string yang didukung (beda dengan `/tagihan` pemilik: `kontrak_id`, `periode`, `per_page`, `page` — portal TIDAK mendukung semuanya, dan tidak ada pagination).

## Request

Tidak ada validasi. Body dan query string diabaikan seluruhnya. (Laravel tetap mengevaluasi `$request->user()`, jadi header `Authorization: Bearer <token>` tetap wajib.)

Header opsional untuk semua grup `/api/*`: `X-Simulasi-Tanggal: YYYY-MM-DD` — hanya berlaku saat `APP_DEMO_MODE=true`; diabaikan (tanpa galat) saat mode normal (lihat `WaktuSistem::pakaiTanggalSimulasi`, L40–75).

Middleware grup api (semua permintaan, `bootstrap/app.php`): `PaksaJson` (memaksa `Accept: application/json` → semua error berupa JSON, bukan redirect/HTML), `SimulasiTanggal`, `CatatPermintaanGagal`, `TanpaCache`.

## Response (per status)

### GET /penghuni/tagihan — 200

Query Laravel (L43–49): `Tagihan::query()->terlihatOleh($user)->with(['rincian','pembayaran','kontrak.kamar','kontrak.penghuni'])->withSum('pembayaran as total_dibayar','jumlah')->orderByDesc('periode')->orderByDesc('id')->get()`.

- `terlihatOleh` (Tagihan L124–131): penghuni difilter `whereHas('kontrak', penghuni_id = $user->penghuni_id ?? 0)` — akun penghuni tanpa `penghuni_id` (akun yatim) mendapat daftar **kosong**, bukan 403/404.
- Tidak difilter status: tagihan `dibatalkan` ikut tampil. Urutan: `periode DESC, id DESC`.
- `rincian` dan `pembayaran` dimuat lengkap (portal lebih kaya daripada `GET /tagihan` versi pengurus: portal ikut memuat relasi `pembayaran` beserta sub-relasinya).

Struktur:

```json
{
  "data": [ { ...TagihanResource... } ],
  "meta": {
    "tanggal_acuan": "2026-12-01",
    "simulasi": false,
    "demo_mode": true
  }
}
```

- `meta.tanggal_acuan` = `WaktuSistem::hariIni()->toDateString()` (tanggal simulasi bila aktif).
- `meta.simulasi` = bool, true hanya bila header `X-Simulasi-Tanggal` valid dan demo mode aktif.
- `meta.demo_mode` = `(bool) config('app.demo_mode')`.

#### TagihanResource — field-by-field (TagihanResource L41–208)

Setiap elemen `data`:

| Field | Sumber |
|---|---|
| `id` | `tagihan.id` |
| `kontrak_id` | `tagihan.kontrak_id` |
| `periode` | cast `date` → `toDateString()` ("Y-m-d"), null-able |
| `pokok` | `(int) tagihan.pokok` — **integer rupiah, bukan string** |
| `jatuh_tempo` | cast `date` → `toDateString()` |
| `status` | string: `belum_bayar` / `sebagian` / `lunas` / `dibatalkan` |
| `terbit_pada` | cast `datetime` → `toIso8601String()` ("2026-12-01T00:00:00+08:00"), null-able |
| `denda` | computed — lihat Aturan domain #2 |
| `total` | computed: `total_final !== null ? (int) total_final : hasilDenda->total()` |
| `denda_dimaafkan` | `(int) (tagihan.denda_dimaafkan ?? 0)` |
| `alasan_maaf_denda` | kolom, nullable string |
| `denda_dimaafkan_pada` | cast `datetime` → `toIso8601String()`, nullable |
| `denda_dimaafkan_oleh_nama` | `pemaafDenda->name` **hanya bila relasi `pemaafDenda` dimuat**; portal TIDAK memuatnya → selalu `null` |
| `dibayar` | `totalDibayar()` — dari `withSum` alias `total_dibayar` (int) |
| `sisa` | `max(0, total - dibayar)` — tidak pernah negatif |
| `lunas_pada_total` | `total_final !== null ? (int) total_final : null` |
| `alasan_batal` | nullable string |
| `dibatalkan_pada` | `toIso8601String()`, nullable |
| `dibatalkan_oleh_nama` | `pembatal->name` bila relasi dimuat; portal tidak memuat → `null` |
| `denda_ringkas` | object computed — di bawah |
| `rincian` | array (selalu ada karena `whenLoaded('rincian')` dan portal memuatnya) |
| `pembayaran` | array (selalu ada, portal memuat `pembayaran`) |
| `kontrak` | object/null — portal memuat `kontrak.kamar` + `kontrak.penghuni` |
| `tarif_terpakai` | kolom JSON `tarif_terpakai`, dikirim apa adanya (object/null) |
| `kebijakan_terpakai` | kolom JSON `kebijakan_terpakai`, apa adanya |

`denda_ringkas` (12 field, TagihanResource L91–112; semua dari `PenghitungDenda::hitung` kecuali `dimaafkan`/`denda_sebelum_maaf`):

| Field | Sumber |
|---|---|
| `tipe` | `hasilDenda->tipe` — konstanta `PilihanKebijakan::DENDA_*`: `tanpa_denda`, `nominal_tetap`, `persen_bulanan`, `persen_harian` (fallback tagihan lama: selalu `persen_harian`) |
| `bentuk` | `DendaTerpilih::bentukDari(tipe)` → `'persen'` / `'nominal'` / `'tanpa'` |
| `berjalan` | bool, `bentuk() === 'persen'` |
| `hari_terlambat` | int bertanda (negatif = belum jatuh tempo) |
| `masa_tenggang` | int dari bentuk denda |
| `hari_denda` | `max(0, hari_terlambat - masa_tenggang)` |
| `plafon` | int atau **null** (null untuk `nominal_tetap` dan `tanpa_denda`) |
| `sisa_hari_ke_plafon` | int atau **null** (idem; 0 bila plafon tercapai) |
| `berhenti` | bool |
| `alasan_berhenti` | string, `''` bila tidak berhenti (Laravel tetap mengirim field-nya) |
| `denda_sebelum_maaf` | int |
| `dimaafkan` | `(int) tagihan.denda_dimaafkan` |
| `ada_pemaafan` | bool, `dimaafkan > 0` |

`rincian[]` (L114–119): `{ id, nama, nilai: (int), urutan }` — diurutkan `urutan` (relasi `Tagihan::rincian`).

`pembayaran[]` (L121–171) — relasi diurutkan `tanggal_pembayaran ASC, id ASC`; setiap elemen:

| Field | Sumber |
|---|---|
| `id` | `pembayaran.id` |
| `jumlah` | `(int) pembayaran.jumlah` (positif masuk, negatif = pembalik) |
| `tanggal_pembayaran` | cast `date` → `toDateString()` |
| `catatan` | nullable |
| `dicatat_pada` | `pembayaran.created_at` → `toIso8601String()` |
| `pembalik_id` | nullable int |
| `adalah_pembalik` | bool, `pembalik_id !== null` |
| `sudah_dibalik` | **null** di portal — `null` bila relasi `pembalik` tidak dimuat; portal memuat `pembayaran` tanpa `pembayaran.pembalik` → `null`. (`false` hanya bila relasi dimuat dan tidak ada baris.) |
| `metode` | raw string atau null |
| `metode_label` | null → `"Tidak tercatat"`; selain itu `MetodePembayaran::label()[metode] ?? metode` |
| `referensi` | nullable |
| `diterima_oleh` | nullable int |
| `diterima_oleh_nama` | **null** di portal (relasi `penerima` tidak dimuat) |
| `verifikasi_terakhir` | **null** di portal (relasi `verifikasi` tidak dimuat) |

`kontrak` (L173–198): `null` bila relasi kosong; portal selalu memuatnya → object `{ id, kamar, penghuni }`:

- `kamar`: `null` atau `{ id, nomor }`
- `penghuni`: `null` atau `{ id, nama, no_hp }` — `no_hp` DIIKUTKAN (alasan REV-UI-03; untuk portal penghuni ini data diri sendiri, R-07).

Contoh respons nyata (dipadatkan):

```json
{
  "data": [{
    "id": 12, "kontrak_id": 3, "periode": "2026-11-01", "pokok": 1500000,
    "jatuh_tempo": "2026-11-10", "status": "sebagian", "terbit_pada": "2026-11-01T00:00:00+08:00",
    "denda": 45000, "total": 1545000, "denda_dimaafkan": 0, "alasan_maaf_denda": null,
    "denda_dimaafkan_pada": null, "denda_dimaafkan_oleh_nama": null,
    "dibayar": 500000, "sisa": 1045000, "lunas_pada_total": null,
    "alasan_batal": null, "dibatalkan_pada": null, "dibatalkan_oleh_nama": null,
    "denda_ringkas": {
      "tipe": "persen_harian", "bentuk": "persen", "berjalan": true, "hari_terlambat": 30,
      "masa_tenggang": 7, "hari_denda": 23, "plafon": 450000, "sisa_hari_ke_plafon": 7,
      "berhenti": false, "alasan_berhenti": "", "denda_sebelum_maaf": 34500, "dimaafkan": 0, "ada_pemaafan": false
    },
    "rincian": [{ "id": 9, "nama": "Sewa kamar", "nilai": 1400000, "urutan": 1 }],
    "pembayaran": [{
      "id": 4, "jumlah": 500000, "tanggal_pembayaran": "2026-11-15", "catatan": null,
      "dicatat_pada": "2026-11-15T09:12:00+08:00", "pembalik_id": null, "adalah_pembalik": false,
      "sudah_dibalik": null, "metode": "transfer", "metode_label": "Transfer bank",
      "referensi": "TRX-1", "diterima_oleh": null, "diterima_oleh_nama": null,
      "verifikasi_terakhir": null
    }],
    "kontrak": { "id": 3, "kamar": { "id": 7, "nomor": "A-2" }, "penghuni": { "id": 5, "nama": "Budi", "no_hp": "08123456789" } },
    "tarif_terpakai": { "tipe": "persen_harian", "persen": "1.00", "plafon_persen": "30.00", "masa_tenggang": 7, "nominal": 0 },
    "kebijakan_terpakai": { "denda": { "tipe": "persen_harian", "persen": "1.00", "plafon_persen": "30.00", "masa_tenggang": 7, "nominal": 0 } }
  }],
  "meta": { "tanggal_acuan": "2026-12-01", "simulasi": false, "demo_mode": true }
}
```

### GET /penghuni/aturan — 200

Query (L76–80): `AturanKos::where('aktif', true)->orderBy('urutan')->orderBy('id')->get()`. Tanpa meta, tanpa pagination, tanpa filter query string (beda dengan `/aturan` pemilik yang punya `?aktif=` dan `meta.kategori`).

```json
{ "data": [ { "id": 1, "judul": "Tamu", "isi": "Tamu tidak boleh menginap.", "kategori": "umum", "sanksi": "Peringatan", "aktif": true, "urutan": 1 } ] }
```

AturanResource L19–27 — 7 field: `id`, `judul`, `isi`, `kategori`, `sanksi`, `aktif` (bool), `urutan` (int). `kategori` bawaan `'umum'`. Bentuk resource SAMA dengan versi pemilik (`/aturan` juga memakai `AturanResource`); bedanya versi penghuni tidak mengirim `meta.kategori` dan baris tidak-aktif tidak pernah terkirim.

### GET /penghuni/rekening — 200

Query (L125–133): `Rekening::select(['id','jenis','nama','nomor','atas_nama','catatan','gambar_mime','gambar_ukuran','aktif','urutan'])->where('aktif', true)->orderBy('urutan')->orderBy('id')->get()` — kolom `gambar` (bytea) sengaja tidak diambil.

`RekeningResource` L19–54, per elemen:

| Field | Sumber |
|---|---|
| `id` | int |
| `jenis` | `'transfer'` / `'qris'` |
| `jenis_label` | `Rekening::LABEL_JENIS[jenis] ?? jenis` → `"Transfer bank"` / `"QRIS"` |
| `nama` | string |
| `nomor` | nullable |
| `atas_nama` | nullable |
| `catatan` | nullable |
| `punya_gambar` | bool — `gambar_mime !== null && gambar_ukuran !== null` |
| `gambar_mime` | nullable; dihitung dari `select()` walau `gambar` tidak diambil |
| `gambar_ukuran` | `null` atau `(int)` |
| `gambar_path` | `punya_gambar() ? "/rekening/{id}/gambar" : null` — path RELATIF |
| `aktif` | `(bool)` — selalu `true` di portal |
| `urutan` | `(int)` |

Tanpa `meta` (beda dengan `/rekening` pemilik yang mengirim `meta.{jenis,label_jenis,batas_gambar,mime_gambar}`). Bentuk item SAMA dengan versi pemilik.

```json
{ "data": [ { "id": 1, "jenis": "qris", "jenis_label": "QRIS", "nama": "QRIS Kos", "nomor": null, "atas_nama": "Pemilik", "catatan": "Pindai di meja", "punya_gambar": true, "gambar_mime": "image/png", "gambar_ukuran": 104512, "gambar_path": "/rekening/1/gambar", "aktif": true, "urutan": 1 } ] }
```

### GET /penghuni/kontrak — 200

Query (L99–102): `$user->penghuni?->kontrakAktif()->with('kamar')->first()` — `kontrakAktif()` = `hasOne(Kontrak)->where('status','aktif')`.

- Akun tanpa `penghuni_id`, atau penghuni tanpa kontrak aktif → `{"data": null}` (**bukan 404**).
- `KontrakResource` L19–34: `{ id, kamar_id, penghuni_id, tgl_masuk (toDateString, nullable), tgl_keluar (nullable), tarif_awal: (int), status, kamar: {id, nomor} | null (whenLoaded — portal memuat), penghuni: {id, nama} | null }`. `penghuni` TIDAK dimuat portal (`with('kamar')` saja) → `penghuni` null. Bentuk resource sama dengan versi pemilik (`GET /kontrak/{id}`).

```json
{ "data": { "id": 3, "kamar_id": 7, "penghuni_id": 5, "tgl_masuk": "2026-08-15", "tgl_keluar": null, "tarif_awal": 1500000, "status": "aktif", "kamar": { "id": 7, "nomor": "A-2" }, "penghuni": null } }
```

### Error bawaan middleware (semua endpoint)

- 401 tanpa token: `{"message":"Unauthenticated."}` (standar Laravel; `PaksaJson` menjamin JSON).
- 403 `WajibGantiSandi` (L63–66): `{"message":"Kata sandi akun ini harus diganti sebelum aplikasi bisa dipakai.","kode":"wajib_ganti_sandi"}` — hanya bila `wajib_ganti_sandi = true`; nama rute `penghuni.tagihan` dll. tidak ada di whitelist.
- 403 `PastikanPeran` (L27–29): `abort(403, 'Peran Anda tidak berhak mengakses sumber daya ini.')` → `{"message":"Peran Anda tidak berhak mengakses sumber daya ini."}`.

## Aturan domain (paritas perilaku)

1. **Isolasi via `Tagihan::terlihatOleh`** (Tagihan L124–131): satu scope dipakai portal dan `/tagihan`. Penghuni → `whereHas('kontrak', penghuni_id = user->penghuni_id ?? 0)`. Akun yatim (penghuni tanpa `penghuni_id`) tidak pernah match → daftar kosong.
2. **`TagihanResource` denda** (resource L25–39 + `PenghitungDenda::hitung` L57–171):
   - Bentuk denda dari `kebijakan_terpakai['denda']` (dokumen beku R-06); bila tidak ada → fallback kolom lama `tarif_denda_persen`/`plafon_persen`/`masa_tenggang` sebagai `persen_harian`; bila `tarif_denda_persen` null → `tanpa_denda`.
   - Status `lunas`/`dibatalkan` → `denda = 0`, `berhenti = true`, `alasan_berhenti` = `"Tagihan sudah lunas."` / `"Tagihan dibatalkan."`.
   - Dasar selalu **pokok penuh**; kecuali `tanggalPokokLunas()` (kumulatif pembayaran berurutan tanggal ≥ pokok) di masa lalu → denda dibekukan pada tanggal itu (`berhenti=true`, `alasan_berhenti` = `"Pokok tagihan sudah dibayar penuh pada {Y-m-d}, jadi denda berhenti bertambah."`).
   - Rumus persen-harian `Kalkulator::hitungDenda` (L341–378): denda 0 bila `hari_terlambat <= masa_tenggang`; hari denda dijepit ke `ceil(plafon/tarif)` hari; `denda = halfUp(pokok × hariDenda × persenRatusan, 10000)`, dibatasi `plafon = halfUp(pokok × plafonRatusan, 10000)`. Persen string diurai tanpa float ("1.00" → 100). Pembulatan half-up bilangan bulat: `sisa*2 >= penyebut → +1`.
   - Persen-bulanan (L279–289): `bulan = intdiv(hariDenda+29, 30)`; `denda = halfUp(pokok × bulan × persen, 10000)`, min dengan plafon.
   - Nominal tetap (L294–301): `nominal × intdiv(hariDenda+29, 30)`.
   - `sisa_hari_ke_plafon`: hanya bentuk persen dengan `plafon_persen != '0.00'`/`'0'`; `max(0, hariHinggaPlafon - hariDenda)`; `hariHinggaPlafon = intdiv(plafon+tarif-1, tarif)` (0 bila tarif 0).
   - `denda` di resource = `total_final !== null ? max(0, total_final - pokok) : hasilDenda->denda` (denda sudah dikurangi `denda_dimaafkan`, `max(0, ...)`).
   - `total` = `total_final ?? (pokok + denda)`.
3. **`WaktuSistem`**: `hariIni()` = tanggal simulasi (header `X-Simulasi-Tanggal`, hanya demo mode, format ketat `Y-m-d`) atau `now()->startOfDay()`; `selisihHari = intdiv(epochDiff, 86400)`; zona `Asia/Jakarta` (tanpa DST). Denda dibaca dari `WaktuSistem`, bukan `now()` — paritas Rust harus menyuntikkan clock yang sama ke `meta.tanggal_acuan` dan perhitungan denda.
4. **Pengurutan portal**: `periode DESC, id DESC` (tagihan); `urutan ASC, id ASC` (aturan, rekening).

Tidak ada transaksi, audit, atau notifikasi di modul ini — semua read-only.

## Edge case

- **Akun yatim** (`peran=penghuni`, `penghuni_id=null`): `tagihan` → `{"data":[],"meta":{...}}`; `kontrak` → `{"data":null}`; aturan/rekening tetap normal.
- **Tagihan `dibatalkan`** tetap muncul di portal dengan `alasan_batal`, `dibatalkan_pada`, `dibatalkan_oleh_nama` (null), `denda_ringkas.berhenti=true`, `alasan_berhenti="Tagihan dibatalkan."`.
- **`sudah_dibalik`/`diterima_oleh_nama`/`verifikasi_terakhir` selalu null di portal** — `null` berarti "relasi tidak dimuat", bukan "false"/"belum diperiksa". Rust harus mengirim `null` (bukan `false`) untuk ketiganya.
- **Denda tipe nominal/tanpa-denda**: `plafon` dan `sisa_hari_ke_plafon` **null** (bukan 0).
- **`alasan_berhenti`** dikirim `""` (string kosong) saat tidak berhenti — field tidak dihilangkan.
- **Penghuni pemilik/pengelola** memanggil endpoint: 403 `Peran Anda tidak berhak mengakses sumber daya ini.`
- **`periode`/`jatuh_tempo` null**: `toDateString()` null-safe → field null.
- **Angka**: `decimal:0` di-cast `(int)` — JANGAN kirim string "1500000".
- **`total_dibayar` from `withSum`**: `dibayar` adalah int hasil SUM query (termasuk baris pembalik negatif).

## Kolom DB yang disentuh (read-only)

- `tagihan`: `id, kontrak_id, periode, pokok, total_final, jatuh_tempo, status, terbit_pada, denda_dimaafkan, alasan_maaf_denda, denda_dimaafkan_pada, tarif_terpakai, kebijakan_terpakai, tarif_denda_persen, plafon_persen, masa_tenggang, alasan_batal, dibatalkan_pada` (+ `denda_dimaafkan_oleh`, `dibatalkan_oleh` untuk relasi — tidak dimuat portal) + `SUM(pembayaran.jumlah)`
- `tagihan_rincian`: `id, nama, nilai, urutan` (via `tagihan_id`, order `urutan`)
- `pembayaran`: `id, tagihan_id, pembalik_id, jumlah, metode, referensi, diterima_oleh, tanggal_pembayaran, catatan, created_at` (order `tanggal_pembayaran, id`)
- `kontrak`: `id, kamar_id, penghuni_id, tgl_masuk, tgl_keluar, tarif_awal, status`
- `kamar`: `id, nomor`
- `penghuni`: `id, nama, no_hp` (via kontrak)
- `aturan_kos`: `id, judul, isi, kategori, sanksi, aktif, urutan`
- `rekening`: `id, jenis, nama, nomor, atas_nama, catatan, gambar_mime, gambar_ukuran, aktif, urutan` (kolom `gambar` TIDAK diambil)

## Catatan singkat: endpoint portal lain di grup `peran:penghuni` (sudah ada spec di huni � jangan duplikat)

Bentuk respons saja (routes/api.php L210�232; LaporanKerusakanController::indexPenghuni/storePenghuni, PerangkatController::indexPenghuni, PembayaranGatewayController::mulai):

- `GET /api/penghuni/laporan-kerusakan` � 200: `{"data":[...LaporanKerusakanResource...]}`, tanpa meta; query: `where('dilaporkan_oleh', user_id)` + `with(['kamar','penutup','lampiran'])`, urutan `selesai_pada IS NOT NULL ASC, id DESC`.
- `POST /api/penghuni/laporan-kerusakan` � `kamar_id` TIDAK dibaca dari request (diambil dari kontrak aktif). Validasi memakai `SimpanLaporanKerusakanRequest::aturanIsi()/pesanIsi()`. Tanpa kontrak aktif ? 422: `{"message":"Akun Anda belum terhubung ke kontrak sewa yang aktif, jadi belum ada kamar yang bisa dilaporkan. Hubungi pemilik kos.","errors":{"kamar_id":["Tidak ada kontrak aktif untuk akun ini."]}}`.
- `GET /api/penghuni/perangkat`, `POST /api/tagihan/{tagihan}/bayar-daring` � lihat spec kerusakan/pembayaran yang sudah ada di huni.
