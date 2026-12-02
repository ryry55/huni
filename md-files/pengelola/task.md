# Task: Pengelola — PR #8

Status: **sudah diimplementasi** (`api/src/pengelola.rs`, tes `api/tests/pengelola.rs`).

## Endpoint (6)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/pengelola` | `peran:pemilik` | Daftar + meta wewenang (SEMUA/label/SENSITIF) |
| 2 | `POST /api/pengelola` | `peran:pemilik` | 201; sandi acak 64-char, `email_verified_at` NULL; audit `pengelola.tambah` (nilai_baru: hanya wewenang) |
| 3 | `GET /api/pengelola/{id}` | `peran:pemilik` | Bukan pengelola → 404 "Akun ini bukan pengelola." (errors.pengelola) |
| 4 | `PUT /api/pengelola/{id}` | `peran:pemilik` | Email berubah → null-kan verified_at + hapus token + kirim ulang aktivasi; audit `pengelola.ubah` (lama/baru: hanya wewenang sorted) |
| 5 | `POST /api/pengelola/{id}/kirim-ulang-aktivasi` | `peran:pemilik` | Sudah aktif → 409 "Akun ini sudah aktif. Minta pemiliknya memakai \"lupa kata sandi\" di halaman masuk."; sukses → data.pesan "Tautan aktivasi dikirim ulang." |
| 6 | `DELETE /api/pengelola/{id}` | `peran:pemilik` | Bukan hapus baris: peran→penghuni, pemilik_id NULL, wewenang & token dihapus; audit `pengelola.cabut` (lama: wewenang; baru: peran+`wewenang: []`); data `{"id": id}` |

Semua non-index: `pastikanPengelola` → 404 (status 404 via ValidationException) bila `users.peran <> 'pengelola'`.

## Resource: PengelolaResource

```json
{
  "id": 5, "nama": "Budi", "email": "budi@x.id", "peran": "pengelola",
  "pemilik_id": 1,
  "wewenang": ["kelola_kamar"],
  "sudah_aktif": false
}
```

`wewenang`: pluck `pengelola_kewenangan.wewenang` (relasi kewenangan), `values()->all()` (tanpa user_id). `sudah_aktif` = `email_verified_at !== null`.

## Validasi (SimpanPengelolaRequest)

- `nama`: required string max:120 — "Nama pengelola wajib diisi."
- `email`: required email max:120, unique users.email ignore id — "Email wajib diisi karena dipakai untuk masuk." / "Email sudah dipakai akun lain."
- `wewenang`: present array; `wewenang.*` string in:SEMUA — "Ada wewenang yang tidak dikenal. Muat ulang halaman lalu coba lagi."
- Tidak ada field password. `peran`/`pemilik_id` dari sesi (bukan body).

## Bentuk domain

**PembuatAkun::untukPengelola** — INSERT users (name, email, password = bcrypt(random 64), peran 'pengelola', pemilik_id = user pemanggil, email_verified_at NULL).

**simpanWewenang** — DELETE pengelola_kewenangan WHERE user_id = id lalu INSERT unik (duplikat dari klien dibuang, bukan ditolak).

**meta di store/update/kirim-ulang**: `tautan_aktivasi_terkirim` (bool: kirim email gagal → false, request tetap sukses), `email`.

**destroy**: UPDATE users SET peran='penghuni', pemilik_id=NULL; DELETE kewenangan + personal_access_tokens; audit nilai_lama `{wewenang: [...]}`, nilai_baru `{peran: 'penghuni', wewenang: []}`; respons `{"data": {"pesan": "Akses pengelola dicabut. Akunnya tidak bisa mengurus kos lagi."}}` (200) — verbatim `PengelolaController::destroy`.

**audit aksi**: `pengelola.tambah` / `pengelola.ubah` / `pengelola.cabut` — entitas `users`. Sengaja TANPA nama/email di nilai audit (T28).

## Meta index

```json
"meta": {
  "semua_wewenang": ["catat_pembayaran", "kelola_kamar", "kelola_penghuni", "terbitkan_tagihan", "ubah_tarif", "ubah_kebijakan", "verifikasi_pembayaran", "baca_audit"],
  "label_wewenang": { "catat_pembayaran": "Mencatat pembayaran", "kelola_kamar": "Mengelola kamar", "kelola_penghuni": "Mengelola penghuni", "terbitkan_tagihan": "Menerbitkan tagihan", "ubah_tarif": "Mengusulkan perubahan tarif sewa", "ubah_kebijakan": "Mengusulkan perubahan kebijakan kos", "verifikasi_pembayaran": "Memverifikasi pembayaran", "baca_audit": "Membaca jejak audit" },
  "wewenang_sensitif": ["ubah_tarif", "ubah_kebijakan"]
}
```

## Kolom DB

- `users` (id, name, email, password, peran, pemilik_id, email_verified_at)
- `pengelola_kewenangan` (user_id, wewenang)
- `personal_access_tokens` (hapus saat cabut/email-berubah)
- `token_akun` + email (TautanAkun — sudah ada infrastruktur di auth/penghuni PR)

## Langkah

1. `api/src/pengelola.rs` — 6 endpoint (pola fasilitas.rs: galat_bidang, catat_entitas, BEGIN/tx).
2. Rute di `lib.rs` — `/api/pengelola` + `/api/pengelola/{id}` + `POST /api/pengelola/{id}/kirim-ulang-aktivasi` (rute biasa; tidak ada tabrakan sub-path).
3. Email aktivasi: pakai `TautanAkun` port yang sudah ada (task penghuni PR #6) — email dikirim "aman" (gagal → false) di luar tx, log warning.
4. `tests/pengelola.rs` — store 201 + wewenang; show/update; kirim-ulang 409; destroy (peran berubah, token hilang); email ganda → 422 "Email sudah dipakai akun lain."

## Acceptance

- 6 endpoint menjawab bentuk resource + meta persis di atas.
- Duplikat wewenang klien → 201 tetap (dibuang, disimpan unik).
- show non-pengelola (id pemilik) → 404 `{"message": ..., "errors": {"pengelola": [...]}}`.
- destroy: users.baris tetap (bukan DELETE), peran 'penghuni', wewenang & token bersih.
- audit aksi + nilai persis (tanpa nama/email).
- CI hijau.
