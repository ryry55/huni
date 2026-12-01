# Notes paritas: Auth (lupa/periksa/atur/ganti sandi, setujui PDP) + PDP

Sumber:
- `C:\Users\ACER\project_rpl\api\app\Http\Controllers\Api\AuthController.php` (L39–418; login/logout/me sudah paritas — dilewati)
- `C:\Users\ACER\project_rpl\api\app\Http\Controllers\Api\PdpController.php` (L20–89)
- `C:\Users\ACER\project_rpl\api\app\Domain\Akun\TautanAkun.php`, `PembatasMasuk.php`; `app\Domain\Pdp\LayananPdp.php`
- `C:\Users\ACER\project_rpl\api\app\Models\{User,TokenAkun,PersetujuanPdp,LogAudit,Penghuni,Kontrak,Tagihan}.php`
- `C:\Users\ACER\project_rpl\api\routes\api.php` (L107–109 publik; L133–142 di dalam auth:sanctum, DI LUAR WajibGantiSandi)
- `app\Http\Middleware\WajibGantiSandi.php`; migrasi `2026_10_31_090000_aktivasi_akun_dan_persetujuan_pdp.php`
- `lang/id/validation.php` (APP_LOCALE=id)

Konvensi global: semua respons sukses `{"data": ...}`; semua error `{"message": "...", "errors": {...}}` (SPEC A7). Middleware grup api: `PaksaJson` (selalu JSON), `SimulasiTanggal`, `CatatPermintaanGagal`, `TanpaCache`. Zona waktu aplikasi `Asia/Jakarta` (`toIso8601String()` → offset `+08:00`).

## Endpoint

| Method+Path | Middleware | Controller method | Status codes |
|---|---|---|---|
| POST `/api/lupa-sandi` | publik (tanpa auth) | `AuthController@lupaSandi` | 200; 422; 429 |
| POST `/api/periksa-token` | publik | `@periksaToken` | 200; 422; 429 |
| POST `/api/atur-sandi` | publik | `@aturSandi` | 200; 422; 410 |
| POST `/api/ganti-sandi` | auth:sanctum (DI LUAR WajibGantiSandi) | `@gantiSandi` | 200; 401 (dua makna); 422 |
| POST `/api/persetujuan-pdp` | auth:sanctum (DI LUAR WajibGantiSandi) | `@setujuiPdp` | 200 |
| GET `/api/pdp/data-saya` | auth:sanctum (DI LUAR WajibGantiSandi) | `PdpController@dataSaya` | 200 |
| DELETE `/api/pdp/data-saya` | auth:sanctum (DI LUAR WajibGantiSandi) | `@hapusSaya` | 200; 409; 422 |

Catatan placement: `logout`, `me`, `ganti-sandi`, `persetujuan-pdp`, `pdp/*` didaftarkan sebelum grup `WajibGantiSandi` dibuka (routes L133–142) — justru supaya akun yang ditahan bisa memanggilnya. `notifikasi*` juga di whitelist nama rute.

## Request

### POST /lupa-sandi (L157–199)

Rules inline: `email` => `['required','email']`. Pesan VERBATIM:

- `email.required`: `"Email wajib diisi."`
- `email.email`: `"Format email tidak valid."`

Body valid: `{"email":"budi@kos.test"}`. Email dinormalkan lower-case sebelum dipakai (`$request->string('email')->lower()->value()`).

### POST /periksa-token (L216–251)

Rules inline: `token` => `['required','string']` — TANPA pesan kustom → fallback `lang/id`: `"token wajib diisi."` (tidak ada alias attributes untuk `token`).

Body: `{"token":"<64 char>","jenis":"reset"}`. `jenis` opsional, tanpa validasi; default `TokenAkun::JENIS_RESET` (`"reset"`); nilai lain yang dikenal: `"aktivasi"`.

### POST /atur-sandi (L282–314)

Rules + pesan VERBATIM (L284–295):

- `token` => `['required','string']` — `token.required`: `"Tautan tidak lengkap."`
- `password` => `['required','string','min:8','confirmed']`:
  - `password.required`: `"Kata sandi baru wajib diisi."`
  - `password.min`: `"Kata sandi minimal 8 karakter."`
  - `password.confirmed`: `"Ulangan kata sandi tidak sama."`

`jenis` opsional, default `"reset"`. Body valid:

```json
{ "token": "<64 char>", "password": "sandibaru123", "password_confirmation": "sandibaru123", "jenis": "reset" }
```

### POST /ganti-sandi (L324–368)

Rules dinamis (L328–337): `password` => `['required','string','min:8','confirmed']`; `password_lama` => `['required','string']` **HANYA bila `! $user->wajibGantiSandi()`**. Pesan VERBATIM (L340–344):

- `password_lama.required`: `"Kata sandi lama wajib diisi."`
- `password.required`: `"Kata sandi baru wajib diisi."`
- `password.min`: `"Kata sandi minimal 8 karakter."`
- `password.confirmed`: `"Ulangan kata sandi tidak sama."`

### POST /persetujuan-pdp (L377–395)

Tanpa body/validasi.

### GET /pdp/data-saya

Tanpa parameter. Tanpa query string.

### DELETE /pdp/data-saya (L62–68)

Rules + pesan VERBATIM: `konfirmasi` => `['required','in:HAPUS']`:

- `konfirmasi.required`: `"Ketik HAPUS untuk mengonfirmasi."`
- `konfirmasi.in`: `"Ketik HAPUS (huruf besar) untuk mengonfirmasi."`

Body valid: `{"konfirmasi":"HAPUS"}`. Validasi konfirmasi DIPERIKSA LEBIH DULU sebelum keadaan kontrak (urutan disengaja, lihat L49–61).

## Response (per status)

### POST /lupa-sandi — 200 (selalu, apapun hasilnya; L194–199)

```json
{ "data": { "pesan": "Bila email itu terdaftar, tautan untuk mengatur kata sandi sudah dikirim." } }
```
(Pesan persis dari source L196: `Bila email itu terdaftar, tautan untuk mengatur kata sandi sudah dikirim.`)


- 429 (rate limit tautan, 3/jam per email): `{"message":"Terlalu banyak permintaan tautan untuk email ini. Coba lagi dalam N menit.","errors":{"email":["Terlalu banyak permintaan tautan untuk email ini. Coba lagi dalam N menit."]}}` — N = `(int) ceil(tungguTautan/60)`.
- 422: bentuk standar, key `email`.

### POST /periksa-token — 200 (L232–251)

```json
{
  "data": {
    "berlaku": true,
    "nama": "Budi Santoso",
    "email": "bu***@kos.test"
  }
}
```

- `berlaku`: bool — token sah untuk `jenis` (ada, belum dipakai, belum kedaluwarsa, jenis cocok).
- `nama`: `token->user->name` atau null — nama TIDAK disamarkan.
- `email`: disamarkan `samarkanEmail()` (L261–277): bagian lokal → 2 huruf pertama + `max(3, len-2)` bintang; domain utuh; tanpa `@` → semua bintang `max(3,len)`. Contoh: `budi@kos.test` → `bu***@kos.test`; `bu@x.test` → `bu***@x.test`.
- Token tidak sah → semua `{"berlaku":false,"nama":null,"email":null}` (200, bukan 404 — "tidak ada", "sudah dipakai", "kedaluwarsa" dijawab sama).
- 429 (20/menit per IP): `{"message":"Terlalu banyak pemeriksaan tautan. Coba lagi dalam N detik.","errors":{"token":["… sama …"]}}` — N = detik sisa (`tungguPeriksaToken`).

### POST /atur-sandi — 200 (L308–314)

```json
{ "data": { "pesan": "Kata sandi tersimpan. Silakan masuk dengan kata sandi baru Anda.", "email": "budi@kos.test" } }
```

- 410 (token tidak sah/kedaluwarsa/dipakai): `{"message":"Tautan ini sudah tidak berlaku. Minta tautan baru lewat \"Lupa kata sandi\".","errors":{"token":["Tautan ini sudah tidak berlaku. Minta tautan baru lewat \"Lupa kata sandi\"."]}}`
- 422: pesan validasi seperti di atas.

### POST /ganti-sandi — 200 (L365–368)

```json
{ "data": { "pesan": "Kata sandi diperbarui." } }
```

- 401 (password_lama salah — L348–351): `{"message":"Kata sandi lama tidak cocok.","errors":{"password_lama":["Kata sandi lama tidak cocok."]}}`
- 422: validasi (password kurang dari 8, confirmation beda, password_lama kosong saat tidak wajib-ganti).
- Catatan: 401 "Unauthenticated." (tanpa token) vs 401 "Kata sandi lama tidak cocok." — dua makna berbeda, sama-sama 401.

### POST /persetujuan-pdp — 200 (L389–394)

```json
{ "data": { "pesan": "Persetujuan tersimpan.", "versi": "1.0" } }
```

`versi` = `PersetujuanPdp::VERSI_BERLAKU` = `"1.0"` (konstanta). Idempotent: `firstOrCreate` per `(user_id, versi)` — unique DB `(user_id, versi)`; memanggil ulang tidak menambah baris, respons tetap sama.

### GET /pdp/data-saya — 200 (L29–36)

```json
{
  "data": {
    "akun": {
      "nama": "Budi Santoso",
      "email": "budi@kos.test",
      "peran": "penghuni",
      "dibuat_pada": "2026-08-01T02:00:00+08:00",
      "email_terverifikasi": true
    },
    "penghuni": { "nama": "Budi Santoso", "email": "budi@kos.test", "no_hp": "08123456789" },
    "kontrak": [
      { "id": 3, "kamar": "A-2", "tgl_masuk": "2026-08-15", "tgl_keluar": null, "status": "aktif", "tarif_awal": 1500000 }
    ],
    "persetujuan": [ { "versi": "1.0", "disetujui_pada": "2026-08-01T02:01:00+08:00" } ],
    "jejak_terkait": [
      { "aksi": "tagihan.bayar", "entitas": "pembayaran", "entitas_id": 4, "dibuat_pada": "2026-11-15T09:12:00+08:00" }
    ]
  },
  "meta": { "versi_pdp": "1.0", "sudah_menyetujui": true }
}
```

Field-by-field (`LayananPdp::dataPribadi` L56–104):

- `akun.nama` = `users.name`; `akun.email` = `users.email`; `akun.peran` = `users.peran`; `akun.dibuat_pada` = `users.created_at` → `toIso8601String()`; `akun.email_terverifikasi` = `users.email_verified_at !== null`.
- `penghuni` = null bila `users.penghuni_id` null / baris tidak ada; else `{nama, email, no_hp}` dari tabel `penghuni` (apa adanya, nullable).
- `kontrak` = array (kosong bila bukan penghuni): semua kontrak penghuni `with('kamar')`, urut `tgl_masuk ASC`; per item: `id`, `kamar` = `kamar.nomor` atau null, `tgl_masuk`/`tgl_keluar` `toDateString()`, `status`, `tarif_awal` `(int)`.
- `persetujuan` = `persetujuan_pdp` milik user urut `disetujui_pada ASC`; item `{versi, disetujui_pada (toIso8601String, nullable)}`.
- `jejak_terkait` = `log_audit WHERE aktor_id = user` urut `dibuat_pada DESC` LIMIT 200; item `{aksi, entitas, entitas_id (nullable int), dibuat_pada (toIso8601String)}`.
- `meta.versi_pdp` = `"1.0"`; `meta.sudah_menyetujui` = bool, `persetujuan_pdp WHERE user_id AND versi='1.0' EXISTS`.

### DELETE /pdp/data-saya — 200 (L81–87)

```json
{
  "data": {
    "pesan": "Identitas Anda sudah dilepas dari catatan kos ini. Riwayat pembayaran tetap tersimpan tanpa nama, karena catatan keuangan tidak boleh dihapus."
  }
}
```

(Pesan tersambung dari 3 segmen string di L83–85; di atas bentuk finalnya.)

- 409 (ada alasan penghapusan ditolak, L72–77): `{"message":"<alasan>","kode":"penghapusan_belum_dapat_dilakukan"}` — alasan VERBATIM dari `alasanTidakBolehHapus` (lihat Aturan domain).
- 422: konfirmasi salah/typo — key `konfirmasi`, pesan VERBATIM di atas. Konfirmasi salah DITANYA DULU (422) sebelum 409.

## Aturan domain (paritas perilaku)

### Tautan (TautanAkun)

1. Token mentah = `Str::random(64)`; disimpan HANYA `hash('sha256', mentah)` di `token_akun.token_hash` (char 64, unique).
2. `terbitkan(user, jenis)`: DELETE token lama user yang sama `(user_id, jenis, dipakai_pada IS NULL)` → INSERT baru dengan `kedaluwarsa_pada = now()->addMinutes(umur)` — umur: aktivasi 7 hari (`60*24*7`), reset 60 menit.
3. `kirim(user, jenis)`: terbitkan lalu `Mail::to(user->email)->send(new TautanAkunKos(jenis, nama, tautan: '/atur-sandi?token=...&jenis=...', berlakuSampai))`. Kegagalan pengiriman DI-THROW (berbeda dari email notifikasi).
4. `kirimAman(user, jenis)`: bungkus try/catch; gagal → `Log::warning('Tautan akun gagal dikirim.', {jenis, penerima, sebab})` → return false. Dipakai `/lupa-sandi`.
5. `pakai(mentah, jenis)`: trim kosong → null; cari by `token_hash = sha256(mentah)`; null bila tidak ada ATAU `!masihBerlakuUntuk(jenis)` — jenis harus cocok, `dipakai_pada` null, `kedaluwarsa_pada` belum lewat (dibanding `now()`, BUKAN `WaktuSistem` — tenggat token adalah tenggat jam). Tidak membedakan sebab kegagalan.
6. `setelSandi(token, sandiBaru)` (L170–194): UPDATE `users` SET `password = Hash::make(sandi)`, `email_verified_at = email_verified_at ?? now()` (aktivasi membuktikan email), `wajib_ganti_sandi = false` → tandai token `dipakai_pada = now()` (baris TIDAK dihapus — jejak kapan tautan dipakai) → DELETE **seluruh** `tokens` Sanctum user (memutus pintu belakang).

### Pembatas laju (PembatasMasuk — RateLimiter cache, bukan tabel)

1. Login (sudah paritas, ringkas): 5 gagal/menit per pasangan (lower(email)|ip) + 20 gagal/jam per email; hanya hit() pada gagal; bersihkan lapis pasangan saat sukses. Pesan: `<60s` `"Terlalu banyak percobaan masuk. Coba lagi dalam N detik."`; `≥60s` `"Terlalu banyak percobaan masuk. Coba lagi dalam N menit."` (N = ceil(detik/60)).
2. `bolehMintaTautan(email)`: kunci `tautan:{lower(email)}`; `tooManyAttempts(3)` → false (tolak); selain itu `hit(kunci, 3600)` → true. 3 permintaan/jam per email.
3. `tungguTautan(email)`: detik sisa.
4. `bolehPeriksaToken(ip)`: kunci `periksa-token:{ip}`; `tooManyAttempts(20)` → false; selain itu `hit(kunci, 60)` → true. 20/menit per IP.
5. `tungguPeriksaToken(ip)`: detik sisa.
6. `userTidakDikenal()`: hash tiruan dibuat sekali per proses lalu `Hash::check('sandi', ...)` — menyamakan waktu respons email-terdaftar vs tidak.

### gantiSandi (AuthController L324–368)

1. Ambil `user` dari token.
2. Susun rules: `password` selalu; `password_lama` hanya bila `!wajibGantiSandi()` (akun wajib-ganti tidak ditanya sandi lama — sandi lamanya memang diketahui pemilik).
3. Validasi (422 bila gagal).
4. Bila tidak wajib-ganti: `Hash::check(password_lama, user->password)` — salah → 401 `"Kata sandi lama tidak cocok."` key `password_lama`.
5. `forceFill(password = Hash::make(password), wajib_ganti_sandi = false)->save()`.
6. DELETE token Sanctum lain, PERTAHANKAN token saat ini: `tokens()->where('id','!=', currentAccessToken->id)->delete()`.
7. 200 `"Kata sandi diperbarui."` — TIDAK ada invalidasi sesi lain selain langkah 6, TIDAK menulis `log_audit`.

### setujuiPdp (L377–395)

1. `firstOrCreate(['versi' => '1.0'], ['disetujui_pada' => now(), 'ip' => request->ip()])` — INSERT bila belum ada baris `(user_id, '1.0')`; sudah ada → tidak menulis ulang.
2. 200 `{pesan, versi}`. Tabel `persetujuan_pdp` append-only lewat trigger DB (UPDATE/DELETE ditolak pesan trigger: `Tabel persetujuan_pdp bersifat append-only (T28): % tidak diizinkan.` — internal, tidak pernah keluar via API).

### lupaSandi (L157–199)

1. Validasi email (422).
2. `bolehMintaTautan(lower(email))` — false → 429 pesan menit.
3. Cari `User::where('email', lower(email))`.
4. Ada & `belumAktif()` (`email_verified_at === null`) → `kirimAman(user, 'aktivasi')` (tautan reset untuk akun belum-aktif = jalan pintas aktivasi). Ada & aktif → `kirimAman(user, 'reset')`. Tidak ada → `userTidakDikenal()` (menyamakan waktu).
5. Selalu 200 pesan generik (tidak membocorkan keberadaan akun).

### periksaToken (L216–251)

1. Validasi token required (422).
2. `bolehPeriksaToken(ip)` — false → 429 pesan detik.
3. `jenis = input('jenis') ?: 'reset'`; `pakai(token, jenis)`.
4. 200 `{berlaku, nama, email tersamarkan}` — token null → `berlaku:false, nama:null, email:null`.

### aturSandi (L282–314)

1. Validasi token+password (422).
2. `pakai(token, jenis)` — null → 410 pesan tautan.
3. `setelSandi(token, password)` (lihat TautanAkun #6).
4. 200 `{pesan, email}` — TIDAK menghasilkan token login; pengguna harus login ulang.

### hapusSaya / LayananPdp::hapus (PdpController L45–88; LayananPdp L122–179)

Urutan pemeriksaan `alasanTidakBolehHapus` (L186–231), return string VERBATIM atau null:

1. `isPemilik()` → `"Akun pemilik tidak bisa dihapus dari aplikasi. Hubungi pengelola sistem."`
2. `isPengelola()` → `"Akun pengelola dicabut oleh pemilik lebih dulu, bukan dihapus sendiri."`
3. Penghuni dengan kontrak `status='aktif'` EXISTS → `"Anda masih punya kontrak aktif. Ajukan penghapusan setelah kontrak berakhir."`
4. Penghuni dengan tagihan `status IN ('belum_bayar','sebagian')` pada kontraknya EXISTS → `"Anda masih punya tagihan yang belum lunas. Selesaikan pembayarannya sebelum mengajukan penghapusan akun."` — status `dibatalkan` dan `lunas` TIDAK menghalangi (REV-SEC-04).
5. null → boleh hapus.

Alasan ≠ null → 409 `{"message":<alasan>,"kode":"penghapusan_belum_dapat_dilakukan"}`.

`LayananPdp::hapus(user)` — SATU `DB::transaction`, urutan langkah (L124–178):

1. `SET LOCAL kos.anonimisasi = 'on'` — penanda hanya berlaku transaksi ini; dibutuhkan karena trigger DB menolak UPDATE `log_audit` tanpa penanda (migrasi 090100); `SET LOCAL` dipilih supaya tidak bocor ke koneksi yang dipakai ulang.
2. UPDATE `log_audit` WHERE `aktor_id = user`: SET `aktor_id = null, aktor_nama = 'pengguna dihapus'` (konstanta `NAMA_ANON`). Angka/tanggal/aksi tetap utuh — hanya "siapa" yang hilang.
3. Bila user punya `penghuni`: UPDATE `penghuni` SET `nama = 'pengguna dihapus', email = null, no_hp = null` (null, BUKAN string kosong — kolom email unique; dua akun dihapus dengan `''` akan bertabrakan). Baris TIDAK dihapus (kontrak/tagihan menunjuk lewat FK).
4. DELETE `tokens` Sanctum user (putus sesi berjalan).
5. DELETE `notifications` user.
6. DELETE `token_akun` user.
7. UPDATE `users`: `name = 'pengguna dihapus'`, `email = 'dihapus+' + id + '@invalid.local'`, `password = bcrypt(bin2hex(random_bytes(32)))`, `peran = 'penghuni'`, `penghuni_id = null`, `pemilik_id = null`, `email_verified_at = null`, `wajib_ganti_sandi = false`. Baris TIDAK dihapus (FK `pembayaran.dicatat_oleh`, `usulan_perubahan.diajukan_oleh` RESTRICT).
8. DELETE `pengelola_kewenangan` milik user.

Respons 200 pesan panjang (lihat atas). TIDAK ada `log_audit` baru untuk aksi hapus ini (satu-satunya sentuhan `log_audit` adalah anonimisasi langkah 2).

## Edge case

- `/lupa-sandi` email tidak terdaftar → 200 pesan sama + `userTidakDikenal()` menjalankan hash tiruan (waktu respons disamakan).
- `/lupa-sandi` untuk akun belum aktif → dikirimi tautan AKTIVASI (bukan reset); respons tetap pesan generik yang sama.
- `/periksa-token` jenis salah (token aktivasi dicek sebagai reset) → `berlaku:false` — jenis diperiksa di `masihBerlakuUntuk`.
- `/atur-sandi` token dipakai ulang setelah sukses → 410 (dipakai_pada terisi).
- `/atur-sandi` token aktivasi lama yang sudah dipakai → 410.
- `samarkanEmail`: lokal 2 huruf (`bu`) + bintang `max(3, sisa)` — `budi@x.test` → `bu***@x.test`; `a@x.test` → `a***@x.test` (3 bintang meski lokal 1 huruf); tanpa `@` → semua bintang.
- `/ganti-sandi` pada akun `wajib_ganti_sandi=true`: `password_lama` TIDAK diminta (menghilang dari rules) — mengirim `password_lama` salah tetap diabaikan.
- `/ganti-sandi` token saat ini dipertahankan → pengguna tetap login setelah ganti.
- DELETE `/pdp/data-saya` konfirmasi `"hapus"` (huruf kecil) → 422 `"Ketik HAPUS (huruf besar) untuk mengonfirmasi."` — DIPERIKSA sebelum 409 kontrak aktif (urutan disengaja: 422 bentuk-salah didahulukan daripada 409 keadaan).
- DELETE `/pdp/data-saya` penghuni tanpa `penghuni_id` (akun yatim): langkah 3 dilewati; langkah 4 pengecualian kontrak/tunggakan tidak berlaku (penghuni null) → bisa dihapus; `users` tetap dianonimisasi.
- `/pdp/data-saya` untuk pemilik/pengelola: `penghuni=null`, `kontrak=[]`, `persetujuan` + `jejak_terkait` tetap terisi.
- Rate limit 429 tidak membedakan email ada/tidak (kunci email lower-case; `Budi@` dan `budi@` kunci sama).
- `persetujuan_pdp` unique `(user_id, versi)` — panggilan `setujuiPdp` bersamaan bisa conflict race; Laravel `firstOrCreate` menangkap duplicate → tetap 200.

## Kolom DB yang disentuh

- `users`: `name, email, password, peran, penghuni_id, pemilik_id, email_verified_at, wajib_ganti_sandi, created_at` — SELECT (login/lupa-sandi/periksa-token), UPDATE (setelSandi, gantiSandi, anonimisasi).
- `token_akun`: `user_id, jenis ('aktivasi'|'reset', CHECK), token_hash (char 64 unique, sha256 hex), kedaluwarsa_pada, dipakai_pada, dibuat_pada` — SELECT by hash, INSERT terbitkan, DELETE lama saat terbitkan, DELETE massal saat anonimisasi; `dipakai_pada` diisi saat setelSandi.
- `persetujuan_pdp`: `user_id, versi, disetujui_pada, ip` — SELECT (sudahMenyetujuiPdp, dataPribadi), INSERT firstOrCreate. Append-only via trigger.
- `log_audit`: `aktor_id, aktor_nama, aksi, entitas, entitas_id, nilai_lama, nilai_baru, dibuat_pada` — SELECT WHERE aktor_id (data-saya, limit 200 DESC), UPDATE anonimisasi (`SET LOCAL kos.anonimisasi='on'`), INSERT `email.gagal`.
- `penghuni`: `nama, email, no_hp` — SELECT; UPDATE anonimisasi (nama='pengguna dihapus', email=null, no_hp=null).
- `kontrak`: `id, kamar_id, penghuni_id, tgl_masuk, tgl_keluar, status, tarif_awal` — SELECT (data-saya; EXISTS status='aktif').
- `kamar`: `nomor` — via relasi kontrak.
- `tagihan`: `kontrak_id, status` — EXISTS status IN ('belum_bayar','sebagian').
- `notifications`: DELETE massal milik user saat anonimisasi.
- `personal_access_tokens` (Sanctum): SELECT/DELETE; kedaluwarsa 14 hari (`SANCTUM_EXPIRATION = 60*24*14`), maks 3 sesi per akun (`MAKS_SESI=3`, token terlama diputus saat login).
- `pengelola_kewenangan`: DELETE milik user saat anonimisasi.
