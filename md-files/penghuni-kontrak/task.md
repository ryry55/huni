# Task: Penghuni & kontrak (PR #6)

Data induk penghuni + akun login-nya (tanpa sandi dari pemilik, T27), kontrak
sewa berpegang pada satu sumber tarif, dan akhiri kontrak. Drafted: 2026-12-01 ·
Contract: `6_TOOLS_CONTRACTS.md` §penghuni/kontrak, PenghuniController +
KontrakController + SimpanPenghuni/KontrakRequest + Resources.

## Goal

Pemilik mengelola data induk penghuni (akun lahir bersama penghuni, sandi acak
64 karakter, tautan aktivasi 7 hari — email ditunda ke PR notifikasi), membuat
kontrak dengan tarif yang berasal dari riwayat `tarif_sewa` (bukan angka bebas),
dan mengakhiri kontrak (kamar pulih ke kosong/perbaikan). Endpoint (9):

- `GET /api/penghuni` · `GET /api/penghuni/{id}` — peran pemilik|pengelola
- `POST /api/penghuni` · `PUT /api/penghuni/{id}` — wewenang `kelola_penghuni`
- `POST /api/penghuni/{id}/kirim-ulang-aktivasi` — wewenang `kelola_penghuni`
- `GET /api/kontrak` · `GET /api/kontrak/{id}` — peran pemilik|pengelola
- `POST /api/kontrak` — wewenang `kelola_penghuni`
- `POST /api/kontrak/{id}/akhiri` — wewenang `kelola_penghuni`

## Decisions

Delegasi berdiri (pola task sebelumnya). Rekomendasi:

| # | Question | Recommendation | Why |
|---|---|---|---|
| P1 | Akun penghuni & sandi? | Buat `users` bersama penghuni dalam satu tx: sandi `bcrypt(Str::random(64))`, `peran=penghuni`, `penghuni_id`, `email_verified_at=null`; tulis baris `token_akun` (jenis aktivasi, kedaluwarsa 7 hari, token_hash) tanpa mengirim email; `meta.tautan_aktivasi_terkirim=false` | PembuatAkun + TautanAkun; SMTP ditunda (keputusan D9 PR #5) — penghuni@kos.test seed sudah aktif lewat jalur sandi sendiri |
| P2 | Email sudah dipakai? | Pre-check SELECT `users.email` (bukan tunggu 23505 — sqlx Display tidak memuat SQLSTATE): 422 "Email sudah dipakai akun lain." | SimpanPenghuniRequest |
| P3 | Ubah email akun aktif? | Tolak 409 persis kalimat Laravel bila akun sudah aktif (`email_verified_at` terisi) dan email beda | REV-SEC-01 |
| P4 | Update mengubah email? | Ikut sinkron `users.name/email`; bila email berubah (akun belum aktif): `email_verified_at=null` + hapus semua token + tulis baris token aktivasi baru | PenghuniController::update |
| P5 | Bentuk resource penghuni? | `id, nama, email, no_hp, sudah_aktif, kontrak_aktif{id, tgl_masuk, kamar{id, nomor}}` — satu query LEFT JOIN | PenghuniResource + kontrakAktif() `status='aktif'` |
| K1 | Tarif kontrak? | Satu sumber: `berlaku_dari <= tgl_masuk` terbaru. Ada + dikirim beda angka → 422 pesan nomor-format-Laravel; tidak ada + tidak dikirim → 422 "Tarif kamar belum ditetapkan…"; tidak ada + dikirim oleh non-pemilik → 422 `kode: tarif_perlu_pemilik`; tidak ada + dikirim pemilik → tulis baris tarif lewat jalur audit `tarif.tambah` (beritahu=false) di tx yang sama | KontrakController + PenerapPerubahan + PencariTarif |
| K2 | Kamar perbaikan/dipesan? | `status_huni='perbaikan'` → 422 "Kamar %s sedang diperbaiki…"; kamar sudah punya kontrak aktif/dipesan → pre-check SELECT → 422 "Kamar ini sudah punya kontrak aktif atau sudah dipesan…" (constraint jadi jaring pengaman, balapan dua sisi dijawab constraint) | KontrakController 23505 + kontrak_satu_aktif_per_kamar |
| K3 | tgl_masuk masa depan? | `> CURRENT_DATE` → status `dipesan` + kamar `dipesan`; hari ini/masa lalu → `aktif` + kamar `terisi` | S1.9 kontrak lahir `dipesan` |
| K4 | Akhiri? | Tolak 422 bila sudah `selesai`; status `selesai`, `tgl_keluar` pertahankan yang ada; kamar hanya kosong bila tak ada kontrak aktif lain DAN tidak sedang perbaikan (laporan terbuka); audit `kontrak.akhir` nilai_lama status/tgl_keluar | KontrakController::akhiri |
| K5 | Bentuk kontrak? | `id, kamar_id, penghuni_id, tgl_masuk, tgl_keluar, tarif_awal (int), status, kamar{id,nomor}, penghuni{id,nama}` — satu query LEFT JOIN | KontrakResource |
| K6 | Validasi? | `nama` wajib ≤120; `email` format + unik; `no_hp` ≤30 nullable; `kamar_id`/`penghuni_id` wajib + ada; `tgl_masuk` tanggal sah ≤ now+1y; `tarif` int ≥0 nullable — pesan persis SimpanPenghuni/KontrakRequest | Wording parity |
| K7 | 404? | `{ "message": "Penghuni tidak ditemukan." }` / `"Kontrak tidak ditemukan."` — pola handler huni yang sudah ada | Konsistensi kode huni |

## Steps

1. `api/src/penghuni.rs` — 5 handler (index/show/simpan/ubah/kirim_ulang).
2. `api/src/kontrak.rs` — 4 handler (index/show/simpan/akhiri) + tulis tarif
   lewat `crate::tarif::terapkan_payload` (aksi `tambah`).
3. Router di `lib.rs`, tes `api/tests/penghuni.rs`, smoke blok 11.

## Acceptance

- POST penghuni 201 + `meta.tautan_aktivasi_terkirim=false` + baris `token_akun` tertulis; email dipakai → 422.
- PUT: akun aktif + email beda → 409; nama berubah → audit `penghuni.ubah` diff.
- POST kontrak: kamar punya tarif → tarif_awal dari riwayat; mismatch → 422; kamar perbaikan/terisi → 422; tgl masa depan → `dipesan`.
- Akhiri: kamar kosong; perbaikan tetap perbaikan; dobel → 422.
- Smoke + cargo green di CI (base: fitur/tarif-kebijakan).

**Catatan susulan**: `GET /api/cron/kontrak` ditambahkan (advisory lock 7331000003)
untuk menjalankan `kontrak:mulai` 00:05 WIB — kontrak `dipesan` yang tanggal
masuknya tiba menjadi `aktif`, kamar menjadi `terisi` (kecuali sedang
`perbaikan`). Idempoten, keluaran "Kontrak dimulai: N dari M.". Lihat
`api/tests/kontrak_cron.rs`.
