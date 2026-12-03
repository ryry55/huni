# PR #17 — Pemulihan akses, ganti sandi, dan hak subjek data PDP (T27, T28)

Status: **SUDAH diimplementasi** (`api/src/akun.rs`, tes `api/tests/akun.rs`).

## Endpoint (7)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `POST /api/lupa-sandi` | publik | 200 selalu (tidak membocorkan keberadaan); 429 3/jam per email |
| 2 | `POST /api/periksa-token` | publik | `{berlaku, nama, email tersamarkan}`; 429 20/menit per IP |
| 3 | `POST /api/atur-sandi` | publik | Set sandi dari tautan; 410 token mati |
| 4 | `POST /api/ganti-sandi` | auth, DI LUAR wajib_ganti_sandi | password_lama hanya bila tidak wajib-ganti; token saat ini dipertahankan |
| 5 | `POST /api/persetujuan-pdp` | auth, di luar gate | Idempoten firstOrCreate versi "1.0" |
| 6 | `GET /api/pdp/data-saya` | auth, di luar gate | Data pribadi + jejak audit aktor |
| 7 | `DELETE /api/pdp/data-saya` | auth, di luar gate | Anonimisasi total dalam satu tx; 409 bila terhalang |

`ganti-sandi`, `persetujuan-pdp`, `pdp/*` didaftarkan DI LUAR gate `wajib_ganti_sandi` (akun yang ditahan harus bisa memanggilnya).

## Validasi — pesan verbatim

### lupa-sandi
- `email` required email — "Email wajib diisi." / "Format email tidak valid." (email di-lower-case sebelum dipakai)

### periksa-token
- `token` required string — "token wajib diisi." (fallback lang/id, tanpa attributes)
- `jenis` opsional tanpa validasi; default "reset"; dikenal: "aktivasi".

### atur-sandi
- `token` required — "Tautan tidak lengkap."
- `password` required string min:8 confirmed — "Kata sandi baru wajib diisi." / "Kata sandi minimal 8 karakter." / "Ulangan kata sandi tidak sama."

### ganti-sandi
- `password` required string min:8 confirmed — "Kata sandi baru wajib diisi." / "Kata sandi minimal 8 karakter." / "Ulangan kata sandi tidak sama."
- `password_lama` required HANYA bila `!wajib_ganti_sandi` — "Kata sandi lama wajib diisi."

### DELETE pdp/data-saya
- `konfirmasi` required in:HAPUS — "Ketik HAPUS untuk mengonfirmasi." / "Ketik HAPUS (huruf besar) untuk mengonfirmasi." (dicek SEBELUM 409)

## Bentuk respons

### lupa-sandi — 200 selalu
```json
{"data": {"pesan": "Bila email itu terdaftar, tautan untuk mengatur kata sandi sudah dikirim."}}
```
- 429: `{"message":"Terlalu banyak permintaan tautan untuk email ini. Coba lagi dalam N menit.","errors":{"email":["…sama…"]}}` (N = ceil(sisa/60))
- Email tidak terdaftar → 200 pesan sama + hash tiruan (waktu respons disamakan).
- Email terdaftar + belum aktif → kirim tautan **aktivasi** (bukan reset); respons sama.

### periksa-token — 200
```json
{"data": {"berlaku": true, "nama": "Budi Santoso", "email": "bu***@kos.test"}}
```
- Token tidak sah → `{"berlaku":false,"nama":null,"email":null}` (200; "tidak ada"/"dipakai"/"kedaluwarsa"/"jenis salah" dijawab sama).
- `email` disamarkan: lokal → 2 huruf pertama + `max(3, len-2)` bintang; domain utuh (`a@x.test` → `a***@x.test`); tanpa @ → semua bintang `max(3,len)`.
- 429: `{"message":"Terlalu banyak pemeriksaan tautan. Coba lagi dalam N detik.","errors":{"token":["…"]}}`.

### atur-sandi — 200
```json
{"data": {"pesan": "Kata sandi tersimpan. Silakan masuk dengan kata sandi baru Anda.", "email": "budi@kos.test"}}
```
- 410: `{"message":"Tautan ini sudah tidak berlaku. Minta tautan baru lewat \"Lupa kata sandi\".","errors":{"token":["…sama…"]}}`

### ganti-sandi — 200
```json
{"data": {"pesan": "Kata sandi diperbarui."}}
```
- 401 (sandi lama salah): `{"message":"Kata sandi lama tidak cocok.","errors":{"password_lama":["Kata sandi lama tidak cocok."]}}`

### persetujuan-pdp — 200
```json
{"data": {"pesan": "Persetujuan tersimpan.", "versi": "1.0"}}
```
Idempoten: `firstOrCreate (user_id, '1.0')`; ulang → tetap 200 bentuk sama.

### GET pdp/data-saya — 200
```json
{"data": {
  "akun": {"nama": "Budi Santoso", "email": "budi@kos.test", "peran": "penghuni", "dibuat_pada": "2026-08-01T02:00:00+07:00", "email_terverifikasi": true},
  "penghuni": {"nama": "Budi Santoso", "email": "budi@kos.test", "no_hp": "08123456789"},
  "kontrak": [{"id": 3, "kamar": "A-2", "tgl_masuk": "2026-08-15", "tgl_keluar": null, "status": "aktif", "tarif_awal": 1500000}],
  "persetujuan": [{"versi": "1.0", "disetujui_pada": "2026-08-01T02:01:00+07:00"}],
  "jejak_terkait": [{"aksi": "tagihan.bayar", "entitas": "pembayaran", "entitas_id": 4, "dibuat_pada": "2026-11-15T09:12:00+07:00"}]
}, "meta": {"versi_pdp": "1.0", "sudah_menyetujui": true}}
```
- `penghuni` null bila bukan penghuni; `kontrak` [] bila bukan penghuni (kontrak order `tgl_masuk ASC`); `jejak_terkait` = log_audit aktor, `dibuat_pada DESC` LIMIT 200.

### DELETE pdp/data-saya — 200
```json
{"data": {"pesan": "Identitas Anda sudah dilepas dari catatan kos ini. Riwayat pembayaran tetap tersimpan tanpa nama, karena catatan keuangan tidak boleh dihapus."}}
```
- 409: `{"message": <alasan>, "kode": "penghapusan_belum_dapat_dilakukan"}` — alasan verbatim (urutan cek):
  1. pemilik → "Akun pemilik tidak bisa dihapus dari aplikasi. Hubungi pengelola sistem."
  2. pengelola → "Akun pengelola dicabut oleh pemilik lebih dulu, bukan dihapus sendiri."
  3. kontrak aktif → "Anda masih punya kontrak aktif. Ajukan penghapusan setelah kontrak berakhir."
  4. tagihan belum lunas (belum_bayar|sebagian) → "Anda masih punya tagihan yang belum lunas. Selesaikan pembayarannya sebelum mengajukan penghapusan akun."
  5. null → boleh.

## Aturan domain

### TautanAkun
1. Token mentah `random 64 char`; disimpan hanya `sha256` hex di `token_akun.token_hash` (unique).
2. Terbitkan: DELETE token lama (user, jenis, belum dipakai) → INSERT baru; umur: aktivasi 7 hari, reset 60 menit. `kedaluwarsa_pada` dibanding `now()` nyata (bukan tanggal simulasi — tenggat token adalah tenggat jam).
3. `kirimAman` (dipakai lupa-sandi): try/catch; gagal → log warning + false (permintaan tetap sukses).
4. `pakai(mentah, jenis)`: cari by hash; harus: jenis cocok, `dipakai_pada` null, belum kedaluwarsa. Tidak membedakan sebab gagal.
5. `setelSandi`: UPDATE users SET password=hash, `email_verified_at ??= now()`, `wajib_ganti_sandi=false`; tandai token `dipakai_pada=now()` (baris TIDAK dihapus); DELETE semua token Sanctum user.

### Rate limiter (cache, bukan tabel)
- `tautan:{lower(email)}`: 3/jam. `periksa-token:{ip}`: 20/menit. (`PembatasMasuk` huni — cek modul auth.rs yang sudah ada untuk login; tambahkan dua kunci ini.)

### ganti-sandi
1. rules dinamis (password_lama hanya bila !wajib_ganti_sandi).
2. Hash::check password_lama → salah → 401.
3. UPDATE password + wajib_ganti_sandi false.
4. DELETE token lain, PERTAHANKAN token saat ini.
5. Tanpa audit.

### lupa-sandi / periksa-token / atur-sandi — lihat notes auth-pdp.md L229-249.

### hapusSaya (satu tx)
1. `SET LOCAL kos.anonimisasi = 'on'` (penanda trigger log_audit).
2. UPDATE log_audit WHERE aktor_id=user: `aktor_id=null, aktor_nama='pengguna dihapus'` (aksi/entitas/tanggal tetap).
3. Bila ada penghuni: UPDATE penghuni SET `nama='pengguna dihapus', email=null, no_hp=null` (null, bukan '' — kolom email unique).
4. DELETE personal_access_tokens user.
5. DELETE notifications user.
6. DELETE token_akun user.
7. UPDATE users: `name='pengguna dihapus', email='dihapus+{id}@invalid.local', password=random-hash, peran='penghuni', penghuni_id=null, pemilik_id=null, email_verified_at=null, wajib_ganti_sandi=false` (baris tetap — FK RESTRICT).
8. DELETE pengelola_kewenangan user.
Tanpa baris log_audit baru (anonimisasi langkah 2 satu-satunya sentuhan).

## Edge case

- Token dipakai ulang → 410. Jenis salah → berlaku false.
- `ganti-sandi` pada akun wajib-ganti: kirim password_lama salah pun diabaikan.
- Token saat ini dipertahankan → tetap login setelah ganti.
- Konfirmasi "hapus" kecil → 422 (dicek dulu sebelum 409).
- Akun yatim: bisa dihapus (tanpa langkah penghuni), users tetap dianonimisasi.
- Rate limit kunci email lower-case (Budi@ = budi@).
- Pemilik/pengelola `data-saya`: `penghuni null`, `kontrak []`, persetujuan + jejak tetap.

## Kolom DB

`users` (update berat saat anonimisasi); `token_akun` (token_hash sha256 unique, jenis CHECK, kedaluwarsa_pada, dipakai_pada); `persetujuan_pdp` (user_id, versi, disetujui_pada, ip; UNIQUE (user_id, versi); trigger append-only); `log_audit` (UPDATE aktor → butuh `SET LOCAL kos.anonimisasi`); `penghuni`; `notifications`; `personal_access_tokens`; `pengelola_kewenangan`.

## Langkah

1. `api/src/akun.rs` (atau tambah ke auth.rs) — 7 endpoint.
2. Rate limiter: cache in-memory/`cache` tabel (huni pakai apa? cek auth.rs login limiter) — 2 kunci baru (tautan per email 3/jam; periksa-token per IP 20/menit).
3. Email: pakai jalur `kirimAman` yang sudah ada di PR penghuni/pengelola (infra TautanAkun huni).
4. `SET LOCAL kos.anonimisasi = 'on'` — sqlx: jalankan dalam tx yang sama sebelum UPDATE log_audit.
5. `tests/akun.rs` — 7 endpoint; verbatim semua pesan; 429/410/409/401; anonimisasi (users + penghuni + log_audit + token bersih).

## Acceptance

- 7 endpoint bentuk + pesan verbatim.
- lupa-sandi tidak membocorkan keberadaan akun (200 selalu; hash tiruan untuk email tak dikenal).
- Token sekali pakai (dipakai_pada terisi; ulang → 410); email_verified_at terisi saat aktivasi.
- ganti-sandi mempertahankan token saat ini.
- hapus-saya: seluruh langkah tx dalam satu commit; NAMA_ANON 'pengguna dihapus'; users tidak ter-DELETE.
- persetujuan idempoten.
- CI hijau.

**Catatan implementasi PR #17**:
- `api/src/akun.rs` memuat 7 handler. Rute `ganti-sandi`, `persetujuan-pdp`, dan `pdp/*` memakai `PenggunaAuth` (auth tanpa gerbang `wajib_ganti_sandi`), jadi akun yang ditahan tetap bisa memakainya.
- Rate limiter in-process (`PembatasAkun`) meniru `RateLimiter` cache: tautan 3/jam per email lower-case, periksa-token 20/menit per IP. `shortcut:` multi-instance butuh cache bersama.
- `lupa-sandi` selalu 200; email tak terdaftar membakar waktu bcrypt. Token ditulis dengan hash SHA-256 (aktivasi 7 hari, reset 60 menit). Pengiriman email masih ditunda (D9/SMTP), jadi `kirimAman` mencatat warning dan permintaan tetap sukses.
- `hapus-saya` menjalankan urutan anonimisasi Laravel dalam satu tx: `SET LOCAL kos.anonimisasi`, update `log_audit`, anonimkan penghuni, putus token/notifikasi, lalu update `users` (baris tetap). Konfirmasi divalidasi sebelum alasan 409.
