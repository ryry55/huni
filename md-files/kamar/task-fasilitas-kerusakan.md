# Task: Kamar — fasilitas & laporan kerusakan (PR #4)

Menutup kelompok "Kamar, fasilitas & kerusakan" (14/14 endpoint) setelah PR #15
membawa 5. Ini task.md kedua dari kelompok yang sama.
Drafted: 2026-12-01 · Contract: `6_TOOLS_CONTRACTS.md` §4.1, §4.4

## Goal

`/pemilik/kamar` berfungsi penuh: panel fasilitas per kamar (sync), katalog fasilitas
CRUD, laporan kerusakan + foto lampiran (bytea + signed URL), dan penutupan laporan yang
mengembalikan status kamar. Portal penghuni bisa melapor (`/penghuni/laporan-kerusakan`).

Endpoint (9):

- `GET/POST/PUT/DELETE /api/fasilitas[/{id}]` — read peran pemilik|pengelola, tulis wewenang `kelola_kamar`
- `PUT /api/kamar/{kamar}/fasilitas` — sync daftar, wewenang `kelola_kamar`
- `GET/POST /api/laporan-kerusakan` + `POST /api/laporan-kerusakan/{laporan}/selesai` — read peran, tulis wewenang
- `GET/POST /api/penghuni/laporan-kerusakan` — peran penghuni (kamar_id dari kontrak aktif)
- `GET /api/lampiran-kerusakan/{id}` — publik + `signed:relative`, 30 menit

## Decisions

Delegasi berdiri seperti skeleton/PR#15. Rekomendasi:

| # | Question | Recommendation | Why |
|---|---|---|---|
| D1 | Foto disimpan di mana? | Kolom `bytea` lewat `decode($1,'base64')` — persis `PenyimpanLampiran` | Menulis bytea lewat parameter teks menghasilkan 0 byte tanpa galat; jalur base64 satu-satunya yang benar dan hanya boleh ada di satu tempat |
| D2 | Validasi jenis gambar? | Deteksi isi berkas (magic bytes JPG/PNG/WEBP), bukan nama/Content-Type | Paritas `getimagesize`; `.png` berisi PDF ditolak |
| D3 | Signed URL algoritma? | HMAC-SHA256 `id + expiry` dengan kunci dari env `APP_KEY`-style (`HUNI_LAMPIRAN_KUNCI`), rute relatif `/api/lampiran-kerusakan/{id}?exp=…&sig=…` | Paritas semantik `temporarySignedRoute` tanpa membawa dependensi Laravel; 403 invalid, 403/lewati expired, id tidak dikenal → 404 **tanpa** membocorkan eksistensi (binding Laravel mengecek signature dulu) |
| D4 | multipart di axum? | Ya — `axum::extract::Multipart` untuk `POST /laporan-kerusakan` (foto 0–3, ≤5MB, JPG/PNG/WEBP) | SPA mengirim `FormData` (lihat `KamarView.vue` simpanLaporan) |
| D5 | `selesai` concurrency? | `SELECT … FOR UPDATE` pada baris kamar, dalam tx | Paritas temuan #4 Laravel; status dibaca ulang dari kontrak |
| D6 | Status setelah perbaikan? | `terisi` bila ada kontrak aktif, else `kosong` (fungsi `statusSetelahPerbaikan`) | Paritas model Kamar |
| D7 | Audit | `fasilitas.tambah/ubah/hapus`, `kamar.fasilitas_ubah` (nama, bukan id), `kamar.kerusakan_lapor/kerusakan_selesai` | Paritas PencatatAudit aksi + bentuk nilai |
| D8 | Penghuni tanpa kontrak? | 422 pesan Laravel ("belum terhubung ke kontrak sewa…") | Paritas storePenghuni |
| D9 | Foto di resource? | `foto[]` dengan `url` signed relatif, `nama_asli`, `mime`, `ukuran` | Paritas `ringkas()` |

## Steps

1. `api/src/fasilitas.rs` — CRUD + sync + audit.
2. `api/src/kerusakan.rs` — laporan CRUD, multipart foto, selesai, lampiran + signed.
3. Router + `Cargo.toml` (`axum` feature `multipart`).
4. `tests/kerusakan.rs` + perluas smoke.
5. CDP: bukti alur lapor→selesai di SPA (pola `e2e-kerusakan.mjs`).

## Acceptance

- Semua 9 endpoint menjawab bentuk resource Laravel.
- Duplikat nama fasilitas → 422 "Fasilitas dengan nama ini sudah ada."; sync dengan id tak dikenal → 422 "Ada fasilitas yang tidak dikenal."
- Laporan ganda (idx parsial) → 422 pesan Laravel; foto bukan gambar → 422.
- `selesai` mengubah `status_huni` sesuai kontrak + jejak audit.
- Lampiran: URL sah → 200 byte; salah signature → 403; kedaluwarsa → 403; id tak dikenal → 404.
- Penghuni tanpa kontrak → 422 pesan.
- CI hijau di PR.
