# PR #18 — Backup database harian ke object storage (peningkatan disengaja, 1 Des 2026)

Status: **SUDAH diimplementasi** (`api/src/backup.rs`, tes `api/tests/backup.rs`, cron di `api/vercel.json`).

Bukan paritas: Laravel menulis backup ke disk container (hilang saat restart — Render free tanpa disk persisten). Pemilik memutuskan 1 Des 2026: penulisan ulang menulis ke object storage (technical.md §4 L72-75). Keputusan provider ada di tabel Keputusan di bawah.

## Endpoint / mekanisme

Tidak ada endpoint baru. Backup dijalankan oleh mekanisme cron yang sama dengan PR #12 (`GET /api/cron/...` rahasia-terjaga) — Vercel cron memanggil satu rute; rute menjalankan pekerjaan terjadwal.

**Bentuk rute**: `GET /api/cron/backup` — Bearer `CRON_SECRET` (`hash_equals`), persis pola `/api/cron/tagihan` PR #12: rahasia kosong → 503 "Endpoint cron belum dikonfigurasi. Setel CRON_SECRET."; salah → 401 "Tidak berwenang."; sudah berjalan → 409. Respons `{"data":{"dijalankan":bool,"keluaran":"<pesan>"}}`.

Jadwal harian 02:00 WIB (saat pemakaian paling sepi — urutan cron harian WIB: kontrak 00:05 → tagihan 00:10 → backup 02:00). Satu mekanisme (Vercel cron), bukan dua seperti Laravel (`schedule:work` + Vercel).

## Keputusan (diisi pemilik saat implement)

| ID | Keputusan | Alasan |
|---|---|---|
| B1 | Provider object storage: **Cloudflare R2** (S3-compatible, gratis 10 GB — cukup untuk puluhan tahun SQL dump harian kos satu) | biaya nol + API S3 = crate `rust-s3`/`object_store` standar; alternatif: Supabase Storage (jika DB tinggal di sana) |
| B2 | `pg_dump --clean --if-exists --no-owner --no-privileges` via `std::process::Command` (bukan dump-rust-manual) | hasil dipulihkan `psql -f`; bisa ditimpakan ke DB terisi; image deploy memasang postgresql16-client — cek Dockerfile huni |
| B3 | Nama objek: `kos-{YYYYMMDDTHHMMSS WIB}.sql` (cap `Asia/Jakarta`, format `Ymd\THis` Laravel-parity) | urut natural di bucket; kompatibel dengan nama berkas lama |
| B4 | Retensi 14 hari bawaan (hapus objek `kos-*.sql` lebih tua) — opsi `BACKUP_SIMPAN_HARI` env | persis bawaan Laravel `--simpan-hari=14` |
| B5 | Kredensial env: `BACKUP_BUCKET`, `BACKUP_ENDPOINT`, `BACKUP_ACCESS_KEY_ID`, `BACKUP_SECRET_ACCESS_KEY`, `BACKUP_REGION` | tanpa kredensial → rute menjawab 503 "Backup belum dikonfigurasi…" (jangan pernah "berhasil" tanpa berkas — pelajaran Laravel: berkas 0-byte = kegagalan paling berbahaya) |

## Aturan domain

1. Cek `CRON_SECRET` (hash_equals; kosong → 503, salah → 401).
2. Kunci anti-tumpang-tindih: sama dengan PR #12 (advisory lock / cache-lock) — nama `backup-harian`, umur 600s.
3. Bila kredensial object storage kosong → 409/503 dengan pesan konfigurasi (TIDAK menjalankan dump ke disk lokal; tidak ada jalur "fallback sukses").
4. `pg_dump` ke berkas temp (direktori temp OS): `--clean --if-exists --no-owner --no-privileges`, env `PGPASSWORD` — ambil koneksi DB dari `DATABASE_URL`/env aplikasi (jangan hardcode).
5. **Validasi pasca-dump (WAJIB)**: berkas ada dan `size > 0`; 0 byte → galat (hapus berkas), jangan unggah. Pelajaran dari Laravel: "berkas nol byte terlihat seperti backup, berumur benar, dan baru ketahuan rusak saat dibutuhkan".
6. Unggah ke object storage dengan nama B3; kunci `Content-Type: application/sql`.
7. Retensi: list objek prefix `kos-`, hapus yang lebih tua dari `BACKUP_SIMPAN_HARI` (default 14) hari — pakai tanggal cap nama objek (bukan mtime objek, supaya juga benar untuk objek yang disalin ulang).
8. Respons `{"data":{"dijalankan":true,"keluaran":"backup 1234567 byte → kos-20261201T020000.sql"}}` (keluaran bebas bentuk — tidak ada client yang memparsing-nya; jujur & informatif).
9. Kegagalan unggah → `dijalankan: false` + 500? **Tidak** — 409 pola cron: `{"data":{"dijalankan":false,"keluaran":"<sebab>"}}` dengan HTTP 200 bila rahasia sah tapi pekerjaan gagal? Tidak: pekerjaan gagal = 500 dengan body keluaran; keputusan: **500 + body `{"message":"Backup gagal.","errors":{"backup":["<sebab>"]}}`** supaya monitor uptime Vercel/uptime-eksternal melihatnya (backup yang gagal diam-diam adalah backup yang tidak ada).

## vercel.json

Tambah entri cron (huni sudah punya `vercel.json`? cek — PR #12 menambah `/api/cron/tagihan` di 00:10 WIB = 17:10 UTC):

```json
{"crons": [{"path": "/api/cron/tagihan", "schedule": "10 17 * * *"}, {"path": "/api/cron/backup", "schedule": "0 19 * * *"}]}
```

Offset WIB = UTC+7: 00:10 WIB = 17:10 UTC, 02:00 WIB = 19:00 UTC (keduanya "kemarin" dari sudut UTC). Entri kontrak (00:05 WIB = 17:05 UTC) ditambahkan bila PR #12 belum menuliskannya.

## Langkah

1. `api/src/backup.rs` — handler rute cron + `pg_dump` Command + unggah + retensi.
2. Crate: `object_store` (atau `rust-s3`) — pilih yang paling tipis; kredensial dari env (B5).
3. Rute di `lib.rs`: `/api/cron/backup` (auth CRON_SECRET, di luar auth-sanctum).
4. `vercel.json` — entri cron backup (dan pastikan entri tagihan/kontrak sesuai technical.md §4).
5. `tests/backup.rs` — rahasia kosong 503; salah 401; terkunci 409; dump gagal → 500 dengan pesan; sukses → objek dibuat dengan nama pola + retensi menghapus objek usia >14 hari (minio/gaul? — pakai `object_store` dengan filesystem lokal `file://` untuk tes, bukan mock S3).

## Acceptance

- Rute menjawab 503/401/409/200 persis pola cron PR #12.
- Dump diproduksi via `pg_dump` (bukan SQL-manual) — cek header `--` di isi berkas.
- Berkas 0 byte TIDAK diunggah (galat).
- Objek tersimpan bernama `kos-YYYYMMDDTHHMMSS.sql`; retensi 14 hari berjalan.
- Kegagalan pengunggahan terlihat sebagai galat (500), bukan sukses diam-diam.
- vercel.json memuat 2+ entri cron dengan jam WIB yang benar.
- CI hijau.

**Catatan implementasi PR #18**:
- Provider: Cloudflare R2 lewat crate `object_store` (fitur `aws` + `fs`). Env B5 wajib; `BACKUP_REGION` default `auto` (R2).
- `pg_dump --clean --if-exists --no-owner --no-privileges --file <temp> --dbname <DATABASE_URL>` dijalankan lewat `std::process::Command`; `PGPASSWORD` diambil dari URL, `PGCONNECT_TIMEOUT=10`. `PG_DUMP_BIN` hanya jalan pintas tes/lokal.
- Validasi pasca-dump: berkas >0 byte dan diawali komentar `--`; selain itu tidak diunggah. Unggah gagal = 500 `{"message":"Backup gagal.","errors":{"backup":[…]}}`.
- Retensi memakai cap waktu di nama objek (bukan mtime), `BACKUP_SIMPAN_HARI` default 14. Kegagalan retensi hanya warning karena dump sudah tersimpan.
- `file://` memakai `LocalFileSystem` untuk tes; jalur S3/R2 mengirim `Content-Type: application/sql`. Tes mengganti `pg_dump` dengan helper kecil agar tidak bergantung pada postgresql-client di mesin penguji.
- `api/Dockerfile` ditambahkan dan memasang `postgresql-client`, karena image deploy butuh `pg_dump` (repo sebelumnya belum punya Dockerfile API).
