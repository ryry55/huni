# PR #10 — Perangkat kos & aturan kos (K-16, T19)

## Endpoint (10)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/perangkat` | `peran:pemilik,pengelola` | `?aktif=` filter (filled → where); order `urutan` lalu `id`; meta jenis/label; **sandi tidak pernah ikut** (`ada_sandi` bool) |
| 2 | `POST /api/perangkat` | `wewenang:kelola_kamar` | 201; tx: INSERT + audit `perangkat.tambah` (nilai_baru: salinan tanpa sandi) |
| 3 | `PUT /api/perangkat/{id}` | `wewenang:kelola_kamar` | 200; hanya kolom hadir; sandi kosong/absen = "jangan ganti"; audit `perangkat.ubah` diff-based (hanya kolom berubah) + `sandi_diganti: true` bila diganti |
| 4 | `DELETE /api/perangkat/{id}` | `wewenang:kelola_kamar` | 200 `{"data":{"id":id}}`; audit `perangkat.hapus` (nilai_lama salinan lengkap) |
| 5 | `GET /api/perangkat/{id}/sandi` | `peran:pemilik,pengelola` | `{"data":{"id":id,"sandi":…}}` — satu-satunya tempat sandi keluar untuk pengurus |
| 6 | `GET /api/aturan` | `peran:pemilik,pengelola` | `?aktif=` filter; order `urutan, id`; meta kategori umum |
| 7 | `POST /api/aturan` | `wewenang:kelola_kamar` | 201; tx: INSERT + audit `aturan.tambah` (nilai_baru: judul, kategori, isi, sanksi, urutan, aktif) |
| 8 | `PUT /api/aturan/{id}` | `wewenang:kelola_kamar` | 200; hanya kolom hadir; audit diff-based `aturan.ubah` |
| 9 | `DELETE /api/aturan/{id}` | `wewenang:kelola_kamar` | 200 `{"data":{"id":id}}`; audit `aturan.hapus` (nilai_lama salinan lengkap) |
| 10 | `GET /api/penghuni/perangkat` | `peran:penghuni` | WiFi + aktif saja; sandi IKUT; tanpa kontrak aktif → `{"data":[]}` |

## Resource: PerangkatResource (pengurus)

```json
{
  "id": 1,
  "jenis": "wifi",
  "label_jenis": "WiFi",
  "nama": "WiFi Lantai 1",
  "lokasi": "Lorong depan",
  "nama_pengguna": "kos_huni",
  "catatan": "Ganti tiap 3 bulan",
  "ada_sandi": true,
  "aktif": true,
  "urutan": 0
}
```

`label_jenis`: wifi→"WiFi", cctv→"CCTV", rfid→"Kartu RFID", lainnya→"Lainnya" (fallback jenis mentah). `ada_sandi`: `sandi !== null && sandi !== ''`.

**indexPenghuni** (bentuk beda, tanpa Resource):
```json
{"data": [{"id": 1, "nama": "WiFi Lantai 1", "lokasi": "Lorong depan", "nama_pengguna": "kos_huni", "sandi": "rahasia123", "catatan": "…"}]}
```

## Resource: AturanResource

```json
{
  "id": 1,
  "judul": "Jam malam",
  "isi": "Tamat 23:00.",
  "kategori": "umum",
  "sanksi": "Teguran",
  "aktif": true,
  "urutan": 0
}
```

## Meta index

- perangkat: `{"jenis": ["wifi","cctv","rfid","lainnya"], "label_jenis": {"wifi":"WiFi","cctv":"CCTV","rfid":"Kartu RFID","lainnya":"Lainnya"}}`
- aturan: `{"kategori": ["umum","kebersihan","keamanan","tamu","pembayaran","lainnya"]}` (KATEGORI_UMUM — saran layar, bukan validasi)

## Validasi (SimpanPerangkatRequest) — pesan verbatim

- `jenis`: sometimes string in:[wifi,cctv,rfid,lainnya] — "Jenis perangkat harus WiFi, CCTV, kartu RFID, atau lainnya."
- `nama`: required string min:2 max:60 — "Nama perangkat wajib diisi." / "Nama perangkat minimal 2 huruf." / "Nama perangkat maksimal 60 huruf."
- `lokasi`: nullable string max:80 — "Letak perangkat maksimal 80 huruf."
- `nama_pengguna`: nullable string max:80 — "Nama pengguna atau SSID maksimal 80 huruf."
- `sandi`: nullable string max:120 — "Sandi maksimal 120 huruf."
- `catatan`: nullable string max:200 — "Catatan maksimal 200 huruf."
- `aktif`: sometimes boolean
- `urutan`: sometimes integer min:0 max:65535 — "Urutan harus angka bulat."

Default store: `jenis` kosong → `wifi`; `aktif` absen → `true`; `urutan` absen → 0; `lokasi`/`nama_pengguna`/`sandi`/`catatan` kosong → NULL.

## Validasi (SimpanAturanRequest) — pesan verbatim

- `judul`: required string max:120 — "Judul aturan wajib diisi." / "Judul aturan maksimal 120 karakter."
- `isi`: required string max:5000 — "Isi aturan wajib diisi." / "Isi aturan maksimal 5000 karakter."
- `kategori`: sometimes string max:40 (teks bebas — bukan enum; KATEGORI_UMUM hanya saran layar)
- `sanksi`: nullable string max:200
- `aktif`: sometimes boolean
- `urutan`: sometimes integer min:0 max:65535

Default store aturan: `kategori` kosong → `umum` (default kolom); `aktif` absen → `true` (default kolom); `urutan` absen → 0.

## Bentuk domain

**Audit** (aksi `perangkat.tambah`/`ubah`/`hapus`, entitas `perangkat`; `aturan.tambah`/`ubah`/`hapus`, entitas `aturan_kos`):
- salinan perangkat: {id, jenis, nama, lokasi, nama_pengguna, catatan, ada_sandi, aktif, urutan} — **tanpa sandi**; bila sandi diganti di update → nilai_baru dapat kunci tambahan `sandi_diganti: true` (hanya itu, tidak ada nilainya).
- salinan aturan: {judul, kategori, isi, sanksi, urutan, aktif} (tanpa id di store/destroy... **PERIKSA**: store memakai `$aturan->only([judul,kategori,isi,sanksi,urutan,aktif])` → tanpa id; destroy juga tanpa id di nilai_lama. entitas_id kolom terpisah.
- update diff-based: `array_diff_assoc(strval(sesudah), strval(sebelum))` → hanya kunci berubah yang masuk audit (nilai_lama/nilai_baru `array_intersect_key`). Tidak ada perubahan → tidak ada baris audit.
- store nilai_baru lengkap; destroy nilai_lama lengkap.

**Perilaku update**: hanya kolom hadir di body (`validated()`). Sandi: `isset(sandi) && sandi !== null && sandi !== ''` → diganti; selain itu kolom `sandi` dikeluarkan dari update ("jangan ganti", bukan "hapus"). String kosong `""` sudah menjadi null via ConvertEmptyStringsToNull — jadi `sandi: ""` atau `sandi: null` keduanya "jangan ganti".

**indexPenghuni**: kontrak aktif penghuni → WiFi + aktif, order urutan,id; tanpa kontrak aktif → `{"data":[]}` (200, bukan galat). Bentuk baris: id, nama, lokasi, nama_pengguna, sandi (nilai asli terbaca dari cast encrypted), catatan.

## Kolom DB

- `perangkat`: id bigint PK; jenis varchar(20) NOT NULL DEFAULT 'wifi' + CHECK (wifi|cctv|rfid|lainnya); nama varchar(60) NOT NULL; lokasi varchar(80) NULL; nama_pengguna varchar(80) NULL; sandi text NULL (encrypted cast — Laravel Crypt encrypt/decrypt); catatan varchar(200) NULL; aktif bool NOT NULL DEFAULT true; urutan smallint NOT NULL DEFAULT 0.
- `aturan_kos`: id bigint PK; judul varchar(120) NOT NULL; isi text NOT NULL; kategori varchar(40) NOT NULL DEFAULT 'umum'; sanksi varchar(200) NULL; aktif bool NOT NULL DEFAULT true; urutan smallint NOT NULL DEFAULT 0.

**Enkripsi sandi**: Laravel cast `encrypted` memakai APP_KEY Crypt. Huni (Rust) perlu mekanisme encrypt-atas-kolom sendiri — gunakan AES-256-GCM yang kompatibel, tulis  HMAC kompatibilitas, tulis format base64 Laravel (`eyJpdiI6…` JSON {iv, value, tag, mac} base64). **PERIKSA implementasi**: Huni belum punya modul ini; perlu crate `aes-gcm`/`base64` + kunci dari env. Sandi lama yang ditulis Laravel harus tetap terbaca.

## Langkah

1. `api/src/perangkat.rs` + `api/src/aturan.rs` — 10 endpoint; pola tagihan.rs (`galat_bidang`, `catat_entitas`, tx).
2. Enkripsi sandi kompatibel Laravel `encrypted` cast (AES-GCM + format JSON base64 Laravel, APP_KEY dari env).
3. Rute di `lib.rs`: index+sandi (pemilik,pengelola), store/update/destroy (wewenang kelola_kamar), indexPenghuni (penghuni auth), aturan index (pemilik,pengelola), aturan store/update/destroy (wewenang kelola_kamar).
4. `tests/perangkat_aturan.rs` — validasi; sandi tidak pernah di index/audit; sandi endpoint; penghuni tanpa kontrak → []; diff-based audit; `ada_sandi` benar untuk sandi '' vs null.

## Acceptance

- 10 endpoint menjawab bentuk resource + meta persis.
- `GET /perangkat` TIDAK memuat sandi; `GET /perangkat/{id}/sandi` memuatnya.
- Penghuni (kontrak aktif) → hanya WiFi aktif **dengan sandi**; tanpa kontrak → [].
- Update dengan `sandi: ""` → sandi tidak berubah, audit `sandi_diganti` tidak muncul.
- Update tanpa perubahan → tidak ada baris audit `perangkat.ubah`.
- Audit aturan: nilai tanpa id (hanya kolom domain), diff-based.
- Sandi lama yang ditulis Laravel masih terbaca huni (kompatibilitas enkripsi).
- CI hijau.
