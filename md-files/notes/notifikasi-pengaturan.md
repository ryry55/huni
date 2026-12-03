# Notes paritas: Notifikasi + Pengaturan notifikasi

Sumber:
- `C:\Users\ACER\project_rpl\api\app\Http\Controllers\Api\NotifikasiController.php` (L22–94)
- `C:\Users\ACER\project_rpl\api\app\Http\Controllers\Api\PengaturanNotifikasiController.php` (L26–124)
- `C:\Users\ACER\project_rpl\api\app\Http\Requests\Api\SimpanPengaturanNotifikasiRequest.php` (L18–125)
- `C:\Users\ACER\project_rpl\api\app\Domain\Notifikasi\Peristiwa.php`, `PengaturanKanal.php`, `Pemberitahu.php`, `Penerima.php`; `app\Notifications\NotifikasiKos.php`
- `C:\Users\ACER\project_rpl\api\app\Models\PengaturanNotifikasi.php`, `app\Models\User.php`
- `C:\Users\ACER\project_rpl\api\routes\api.php` (L128–156), `app\Http\Middleware\WajibGantiSandi.php`
- Migrasi: `2026_10_30_090100_create_notifikasi_tables.php`, `2026_11_05_090200_add_komponen_peristiwa.php`

Semua endpoint di modul ini terdaftar di dalam `Route::middleware('auth:sanctum')` tetapi DI LUAR grup `WajibGantiSandi` (routes L147–156, sebelum grup WGS dibuka di L159): kotak masuk harus tetap terbaca saat akun ditahan ganti-sandi karena pesannya bisa menjelaskan penahanannya. `WajibGantiSandi` juga meng-whitelist nama rute `notifikasi.index`, `notifikasi.baca`, `notifikasi.baca-semua` (L40–47) — notifikasi lolos penahanan dua kali. Seluruh peran (pemilik/pengelola/penghuni) boleh; tidak ada `peran:`/`wewenang:`. Prefix runtime: `/api`.

## Endpoint

| Method+Path | Middleware | Controller method | Status codes |
|---|---|---|---|
| GET `/api/notifikasi` | auth:sanctum (tanpa WajibGantiSandi) | `NotifikasiController@index` | 200; 401; 422 (query tidak valid) |
| POST `/api/notifikasi/baca-semua` | auth:sanctum | `@tandaiSemuaDibaca` | 200; 401 |
| POST `/api/notifikasi/{notifikasi}/baca` | auth:sanctum | `@tandaiDibaca` | 200; 401; 404 (id tidak milik akun / tidak ada) |
| GET `/api/pengaturan-notifikasi` | auth:sanctum (tanpa WajibGantiSandi) | `PengaturanNotifikasiController@show` | 200; 401 |
| PUT `/api/pengaturan-notifikasi` | auth:sanctum (tanpa WajibGantiSandi) | `@update` | 200; 401; 422 (validasi) |

## Request

### GET /notifikasi (query string, inline validate L29–32)

Rules: `saja_belum_dibaca` => `['nullable','boolean']`; `batas` => `['nullable','integer','min:1','max:100']`.

Pesan error (dari `lang/id/validation.php`, APP_LOCALE=id; field tanpa alias `attributes` sehingga nama field mentah):

- boolean: `"saja_belum_dibaca harus bernilai benar atau salah."`
- integer: `"batas harus berupa bilangan bulat."`
- min: `"batas harus setidaknya 1."`
- max: `"batas tidak boleh lebih dari 100."`

Bentuk 422 Laravel: `{"message":"<pesan pertama>","errors":{"batas":["pesan",...]}}`; bila pesan >1, `message` mendapat akhiran bahasa Inggris `" (and N more error(s))"` (dari `ValidationException::summarize`, tidak diterjemahkan). Contoh `batas=0` menghasilkan `{"message":"batas harus setidaknya 1.","errors":{"batas":["batas harus setidaknya 1."]}}`.

Default: `batas = 30` (`$request->integer('batas', 30)`), `saja_belum_dibaca` = false. Filter query string yang didukung HANYA dua itu — tidak ada `page`/`per_page`/pagination, hanya `LIMIT` pada urutan terbaru dulu.

### POST /notifikasi/{notifikasi}/baca

`{notifikasi}` = UUID string. Bukan route-model binding: dicari via `$request->user()->notifications()->whereKey($notifikasi)->firstOrFail()` — notifikasi milik akun lain → 404 (bukan 403, aturan R-07: 403 membocorkan keberadaan). Bentuk 404: `{"message":"No query results for model [App\Notifications\DatabaseNotification] <uuid>"}` (pesan default `ModelNotFoundException`).

### POST /notifikasi/baca-semua

Tanpa body, tanpa validasi.

### PUT /pengaturan-notifikasi (SimpanPengaturanNotifikasiRequest L28–93)

Body: seluruh matriks sekaligus:

```json
{ "matriks": { "tarif.diubah": { "in_app": true, "email": false } } }
```

Rules: `matriks` => `['required','array']`; `matriks.*` => `['array']`; `matriks.*.*` => `['boolean']`.

Pesan VERBATIM (messages() L43–48):

- `matriks.required`: `"Matriks pengaturan wajib dikirim."`
- `matriks.array`: `"Matriks pengaturan harus berupa objek."`
- `matriks.*.array`: `"Setiap peristiwa harus berisi pasangan kanal dan nilai."`
- `matriks.*.*.boolean`: `"Nilai kanal harus benar atau salah."`

Validasi `after()` (L62–92), key `matriks`, hanya jalan bila kaidah dasar lolos (L64–66):

- peristiwa tak dikenal: `"Peristiwa \"{$peristiwa}\" tidak dikenal."` — contoh: `Peristiwa "tarif.diubahkan" tidak dikenal.`
- kanal tak dikenal: `"Kanal \"{$nama}\" pada peristiwa \"{$peristiwa}\" tidak dikenal."` — contoh: `Kanal "sms" pada peristiwa "tarif.diubah" tidak dikenal.`

## Response (per status)

### GET /notifikasi — 200 (L41–63)

Item dipetakan manual (bukan Resource), 8 field:

| Field | Sumber |
|---|---|
| `id` | UUID `notifications.id` |
| `peristiwa` | `n->data['peristiwa'] ?? null` — kolom JSON `data`, disusun `NotifikasiKos::toArray` |
| `label_peristiwa` | `n->data['label_peristiwa'] ?? null` — nilai `Peristiwa::label(peristiwa)` saat notifikasi dibuat |
| `judul` | `n->data['judul'] ?? null` |
| `pesan` | `n->data['pesan'] ?? null` |
| `tautan` | `n->data['tautan'] ?? null` — path SPA relatif, mis. `/penghuni` |
| `dibaca_pada` | `read_at` cast datetime → `toIso8601String()`; null bila belum dibaca |
| `dibuat_pada` | `created_at` → `toIso8601String()` |

`meta.belum_dibaca` = COUNT seluruh notifikasi belum dibaca milik akun (dihitung dari seluruh tabel, bukan halaman terkirim).

```json
{
  "data": [{
    "id": "9f3c2a1e-4b0d-4c1a-9e2f-000000000000", "peristiwa": "tagihan.terbit",
    "label_peristiwa": "Tagihan baru terbit", "judul": "Tagihan baru terbit",
    "pesan": "Tagihan kamar A-2 Rp1.500.000. Jatuh tempo 2026-11-10.",
    "tautan": "/penghuni", "dibaca_pada": null, "dibuat_pada": "2026-11-01T00:05:00+08:00"
  }],
  "meta": { "belum_dibaca": 2 }
}
```

Urutan: terbaru dulu (relasi `notifications()` = morphMany `latest()` → `ORDER BY created_at DESC`). `saja_belum_dibaca=1` → `unreadNotifications()` = tambah `whereNull('read_at')`.

Label peristiwa (`Peristiwa::label` L118–132) — dipakai saat notifikasi dibuat:

- `usulan.diajukan` → `Usulan perubahan diajukan`
- `usulan.diputuskan` → `Usulan diputuskan`
- `tarif.diubah` → `Tarif sewa diubah`
- `kebijakan.diubah` → `Kebijakan kos diubah`
- `komponen.diubah` → `Komponen biaya diubah`
- `tagihan.massal` → `Tagihan sebulan diterbitkan`
- `tagihan.terbit` → `Tagihan baru terbit`
- `pembayaran.dicatat` → `Pembayaran dicatat`
- `pembayaran.diverifikasi` → `Pembayaran diperiksa`
- default → string peristiwa apa adanya

### POST /notifikasi/{id}/baca — 200

```json
{ "data": { "pesan": "Ditandai terbaca." } }
```

`markAsRead()`: hanya menulis `read_at` bila masih null.

### POST /notifikasi/baca-semua — 200

Satu UPDATE massal (bukan per baris): `unreadNotifications()->update(['read_at' => now()])`.

```json
{ "data": { "ditandai": 5 } }
```

`ditandai` = jumlah baris terubah (int; 0 bila tidak ada yang belum dibaca — tetap 200).

### GET /pengaturan-notifikasi — 200 (L30–55)

```json
{
  "data": {
    "matriks": {
      "usulan.diajukan": { "in_app": true, "email": true },
      "usulan.diputuskan": { "in_app": true, "email": true },
      "tarif.diubah": { "in_app": true, "email": true },
      "kebijakan.diubah": { "in_app": true, "email": true },
      "komponen.diubah": { "in_app": true, "email": true },
      "tagihan.massal": { "in_app": true, "email": true },
      "tagihan.terbit": { "in_app": true, "email": true },
      "pembayaran.dicatat": { "in_app": true, "email": false },
      "pembayaran.diverifikasi": { "in_app": true, "email": false }
    }
  },
  "meta": {
    "peristiwa": ["usulan.diajukan","usulan.diputuskan","tarif.diubah","kebijakan.diubah","komponen.diubah","tagihan.massal","tagihan.terbit","pembayaran.dicatat","pembayaran.diverifikasi"],
    "label_peristiwa": {
      "usulan.diajukan": "Usulan perubahan diajukan",
      "usulan.diputuskan": "Usulan diputuskan",
      "tarif.diubah": "Tarif sewa diubah",
      "kebijakan.diubah": "Kebijakan kos diubah",
      "komponen.diubah": "Komponen biaya diubah",
      "tagihan.massal": "Tagihan sebulan diterbitkan",
      "tagihan.terbit": "Tagihan baru terbit",
      "pembayaran.dicatat": "Pembayaran dicatat",
      "pembayaran.diverifikasi": "Pembayaran diperiksa"
    },
    "kanal": ["in_app", "email"],
    "label_kanal": { "in_app": "Dalam aplikasi", "email": "Email" },
    "kanal_wajib": ["in_app"]
  }
}
```

`data.matriks` = nilai efektif (bawaan sudah diterapkan), 9 peristiwa × 2 kanal, urutan mengikuti konstanta `Peristiwa::SEMUA` (L72–82). Kanal bawaan (`kanalBawaan` L89–103): `in_app`+`email` untuk `usulan.diajukan`, `usulan.diputuskan`, `tarif.diubah`, `kebijakan.diubah`, `komponen.diubah`, `tagihan.massal`, `tagihan.terbit`; hanya `in_app` untuk `pembayaran.dicatat` dan `pembayaran.diverifikasi` (default `match`). Nilai efektif = baris `pengaturan_notifikasi` bila ada → `(bool) aktif`; selain itu → in_array(kanal, bawaan).

### PUT /pengaturan-notifikasi — 200 (L119–123)

```json
{
  "data": { "matriks": { "…matriks efektif penuh, bentuk sama dengan show…" } },
  "meta": { "pesan": "Pengaturan notifikasi disimpan." }
}
```

### PUT /pengaturan-notifikasi — 422

Contoh: `{"message":"Matriks pengaturan wajib dikirim.","errors":{"matriks":["Matriks pengaturan wajib dikirim."]}}` (bentuk generik: pesan pertama di `message`, detail per field di `errors`).

## Aturan domain (paritas perilaku)

### Simpan matriks (update, L85–115)

1. `DB::transaction` membungkus langkah 2–6.
2. DELETE baris `pengaturan_notifikasi` milik user, HANYA `whereIn('peristiwa', array_keys($matriks))` — peristiwa yang tidak disebut permintaan tidak disentuh (mencegah dua pengguna yang menyimpan bersamaan saling menimpa baris yang tidak mereka sentuh).
3. `matriks()` request (L112–124) menormalkan input: hanya peristiwa+kanal yang benar-benar dikirim, nilai `(bool)`. Kanal yang tidak disebut pada peristiwa yang dikirim berarti "pakai bawaan" (tidak dikembalikan).
4. Loop per peristiwa → per kanal: bila kanal == `in_app`, paksa nilai `true` (kanal wajib tidak pernah tersimpan sebagai `false`).
5. Bila nilai ternormalkan === bawaan (`in_array($nama, Peristiwa::kanalBawaan($peristiwa), true)`) → `continue` (baris identik dengan bawaan tidak ditulis; tabel hanya menyimpan penyimpangan).
6. Kumpulkan baris `{user_id, peristiwa, kanal, aktif}`; bila tidak kosong → satu INSERT massal.
7. Setelah commit: `$this->pengaturan->lupakan()` — invalidasi cache in-memory `PengaturanKanal` (kunci `"{userId}|{peristiwa}|{kanal}"`).
8. Respons matriks efektif dihitung ulang dari DB.

Tidak ada FOR UPDATE dan tidak ada `log_audit` untuk perubahan pengaturan (race tertutup unique `(user_id, peristiwa, kanal)` + delete-then-insert dalam satu transaksi).

### Penciptaan notifikasi (domain `Pemberitahu` — dipanggil modul lain; diperlukan untuk paritas isi `data`)

1. Notifikasi in-app dibuat DI DALAM transaksi perubahan: `$user->notify(new NotifikasiKos($peristiwa, $judul, $pesan, $tautan))` → INSERT `notifications` (kolom `type` = `App\Notifications\NotifikasiKos`; `data` = `{peristiwa, label_peristiwa, judul, pesan, tautan}` dari `NotifikasiKos::toArray` L46–55; `read_at` null).
2. Filter penerima in-app: `PengaturanKanal::aktif(user, peristiwa, 'in_app')` (tembolok per permintaan; fallback bawaan bila tidak ada baris). Yang lolos ditambahkan ke kandidat email.
3. Email dikirim SETELAH transaksi (`setelahTransaksi`): kandidat difilter ulang `aktif(..., 'email')`, lalu dispatch `KirimPemberitahuan` (antrean; `QUEUE_CONNECTION=sync` menjalankan seketika).
4. Kegagalan email TIDAK di-throw: `Log::warning('Email notifikasi gagal dikirim.', [...])` + `PencatatAudit::catat(aksi: 'email.gagal', entitas: 'email', nilaiBaru: {peristiwa, penerima, sebab})` — ditulis dalam try-catch sendiri supaya DB bermasalah tidak berubah jadi galat permintaan.
5. Aturan penerima (`Penerima`): pelaku dikecualikan (`pengurus($pelaku)`); pemilik+pengelola = `pengurus`; penghuni hanya menerima peristiwa menyangkut dirinya via `akunPenghuni(penghuniId)` (koleksi kosong bila penghuni tak punya akun); `pembayaran.diverifikasi` juga menambahkan pencatat bila ≠ pemeriksa (unique('id')).
6. `tagihan.terbit` dan `pembayaran.dicatat` mengirim DUA notifikasi terpisah (pengurus tautan `/pemilik/...`; penghuni tautan `/penghuni`) — satu `Surat` hanya membawa satu tautan.

### Tandai terbaca

- `tandaiDibaca`: query `notifications` scoped `notifiable_type='App\Models\User'` + `notifiable_id = user id` + `id = {uuid}` → `firstOrFail` → `markAsRead()` (idempotent; memanggil ulang tetap 200).
- `tandaiSemuaDibaca`: satu UPDATE `WHERE notifiable_* = user AND read_at IS NULL` → jumlah baris dikembalikan sebagai `ditandai`.

## Edge case

- `batas=0` → 422 `"batas harus setidaknya 1."`; `batas=101` → `"batas tidak boleh lebih dari 100."`; `batas="abc"` → `"batas harus berupa bilangan bulat."`
- `saja_belum_dibaca` truthy Laravel: `"1"`, `"true"`, `"on"`, `1`, `true` → filter aktif; `"0"`, `"false"` → tidak; string lain → 422 boolean.
- Notifikasi milik akun lain → 404 `{"message":"No query results for model [App\Notifications\DatabaseNotification] <uuid>"}` — bukan 403.
- `baca-semua` tanpa yang belum dibaca → 200 `{"data":{"ditandai":0}}`.
- `meta.belum_dibaca` dihitung dari seluruh notifikasi akun — tidak terpengaruh `batas`/filter.
- PUT `matriks` dengan `in_app: false` → 200 (in_app dipaksa true; bila hasil efektif = bawaan, tidak ada baris ditulis).
- PUT dengan peristiwa tak dikenal → 422, key error `matriks` (bukan `matriks.foo`).
- `notifications.id` adalah UUID string — route param jangan di-parse integer.
- Akun `wajib_ganti_sandi=true`: seluruh endpoint modul ini tetap bisa dipanggil (di luar grup WGS; notifikasi juga masuk whitelist nama rute).
- `toIso8601String()` menghasilkan offset zona aplikasi `Asia/Jakarta` (`+08:00`), bukan `Z`/UTC.
- Tidak ada endpoint KIRIM notifikasi — notifikasi hanya dibuat oleh peristiwa domain.

## Kolom DB yang disentuh

- `notifications`: `id (uuid pk), type, notifiable_type, notifiable_id, data (JSON), read_at, created_at, updated_at` — SELECT (order `created_at DESC`, limit), UPDATE `read_at` (satu baris / massal).
- `pengaturan_notifikasi`: `id, user_id (fk users cascade), peristiwa, kanal, aktif (bool)` — SELECT per pasangan, DELETE scoped, INSERT massal. Unique `(user_id, peristiwa, kanal)`; CHECK DB: peristiwa ∈ 9 nilai, kanal ∈ (`in_app`,`email`).
- `log_audit` (jalur email gagal): `aktor_id, aktor_nama, aksi='email.gagal', entitas='email', nilai_baru={peristiwa, penerima, sebab}`.
- `users` (baca, untuk filter penerima): `id, peran, penghuni_id`.
