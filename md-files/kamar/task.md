# Task: Kamar — PR #3, #4, #10

Satu fitur = satu task.md. Status: **PR #3, #4, dan #10 sudah diimplementasi**. Spesifikasi tiap PR di bawah dipertahankan sebagai referensi.

## PR #3 (kamar master) — sudah diimplementasi


First parity feature: the kamar master-data slice — CRUD kamar, read paths for
tarif/fasilitas context, and the audit trail Laravel writes on every change.
Drafted: 2026-12-01 · Spec: `functional.md` §kamar · Ask: `requirement.md` poin 3, 12 ·
Contract: `project_rpl/docs/produk/6_TOOLS_CONTRACTS.md` §4.1

### Goal

`/pemilik/kamar` becomes a real screen: the list loads from the Rust API, rooms can be
added and edited, duplicate numbers rejected with Laravel's wording, and every write
lands in `log_audit`. This is the pattern-setter for the remaining ~95 endpoints:
auth-extractor, peran/wewenang gates, KamarResource-shaped responses, audit in the same
transaction.

In scope (5 of the 14 "kamar & kerusakan" endpoints):

- `GET /api/kamar` — `peran:pemilik,pengelola`
- `GET /api/kamar/{kamar}` — `peran:pemilik,pengelola`
- `POST /api/kamar` — `wewenang:kelola_kamar`
- `PUT /api/kamar/{kamar}` — `wewenang:kelola_kamar`
- `GET /api/kamar/{kamar}/tarif-berlaku` — `peran:pemilik,pengelola`

Out of scope (their own PRs, same contract table): `/fasilitas` CRUD + `PUT
/kamar/{k}/fasilitas`, `/laporan-kerusakan*`, `/lampiran-kerusakan/{id}` (needs signed
URLs), `/tarif` + `/komponen-biaya` writes (usulan flow).

### Decisions

Drafted by the implementer on 2026-12-01, same standing delegation as the skeleton
("saya ikuti saja saran anda"). Any row can be overridden before merge.

| # | Question | Recommendation | Why |
|---|---|---|---|
| D1 | Gate implementation: middleware vs extractor? | One axum extractor `Pengguna` (resolves token → user, returns 401/403/403-wajib_ganti_sandi Laravel-shaped) + two helper fns `peran()`/`wewenang()` called at handler top | Laravel chains 3 middleware on every route; in axum one extractor is the idiomatic equivalent, and every future endpoint reuses it |
| D2 | Response shape source? | Hand-derive from `KamarResource.php` — each row carries `id, nomor, tipe, status_huni, catatan, penghuni, tarif_terakhir, fasilitas[], laporan_terbuka` with `whenLoaded` fields always present (SPA reads `k.laporan_terbuka` and `k.tarif_terakhir.nilai` directly) | The SPA is the parity gate and already reads these keys; a `null` value where Laravel sends an object breaks the screen silently |
| D3 | Validation errors shape? | `{ message, errors: { nomor: ["Nomor kamar sudah dipakai."] } }` 422, exactly `SimpanKamarRequest` messages + `23505` unique violation mapped to the same shape | SPA shows `galatPerBidang(e)` in the form; wording parity is the contract |
| D4 | Audit rows? | Yes, inside the same transaction: `kamar.tambah`/`kamar.ubah` with `nilai_baru` = the four fillable columns, diff-only `nilai_lama` on update | REV-DAT-05; the schema has `log_audit` and the parity contract includes `baca_audit` later |
| D5 | `PUT` with an open kerusakan report? | Yes: reject `status_huni` change with 422 "Kamar ini sedang diperbaiki…" (Laravel KamarController line 92) | Not our call — parity |
| D6 | `status_huni` allowed values on write? | `sometimes` + `in:kosong,terisi` (Laravel); `perbaikan` only set via the laporan-kerusakan flow, not by hand | Parity + the CHECK constraint in the baseline |
| D7 | Order of the list? | `ORDER BY nomor` (Laravel index()) | The SPA relies on it implicitly |
| D8 | Tests? | cargo integration tests (index shape, store+audit row, duplicate 422, put+diff audit, gate 401/403) + smoke script `uji-api-kamar.mjs` added to the CI smoke job | Same gate as the skeleton — API smoke in CI, CDP later |
| D9 | Branch? | `fitur/kamar` PR, merge by owner | Contract: one task.md = one PR, owner merges |

### Steps

1. `api/src/pengguna.rs` — the extractor + gates (D1). 
2. `api/src/kamar.rs` — 5 handlers, one SQL per handler, no ORM (D2, D3, D7). 
3. Audit insert inside the same tx (D4, D5, D6). 
4. `tests/kamar.rs` + extend `uji-api-skeleton.mjs` → renamed/added `uji-api-kamar.mjs` in CI smoke (D8). 
5. Prove the SPA screen: local stack + CDP check that the list renders and add-room works end-to-end. 

### Acceptance

- `cargo test` green, including new kamar tests, against the baseline schema.
- Smoke: login pemilik → `GET /kamar` 200 `data[]`; `POST /kamar` 201 + row in
  `log_audit`; duplicate → 422 "Nomor kamar sudah dipakai."; penghuni token → 403
  wording Laravel's; `PUT` diff audit only changed columns.
- SPA `/pemilik/kamar` renders the room list from the Rust API and "Tambah kamar"
  persists (proven in Chrome CDP).
- CI green on the PR.

## PR #4 (fasilitas & kerusakan) — sudah diimplementasi


Menutup kelompok "Kamar, fasilitas & kerusakan" (14/14 endpoint) setelah PR #15
membawa 5. Ini task.md kedua dari kelompok yang sama.
Drafted: 2026-12-01 · Contract: `6_TOOLS_CONTRACTS.md` §4.1, §4.4

### Goal

`/pemilik/kamar` berfungsi penuh: panel fasilitas per kamar (sync), katalog fasilitas
CRUD, laporan kerusakan + foto lampiran (bytea + signed URL), dan penutupan laporan yang
mengembalikan status kamar. Portal penghuni bisa melapor (`/penghuni/laporan-kerusakan`).

Endpoint (9):

- `GET/POST/PUT/DELETE /api/fasilitas[/{id}]` — read peran pemilik|pengelola, tulis wewenang `kelola_kamar`
- `PUT /api/kamar/{kamar}/fasilitas` — sync daftar, wewenang `kelola_kamar`
- `GET/POST /api/laporan-kerusakan` + `POST /api/laporan-kerusakan/{laporan}/selesai` — read peran, tulis wewenang
- `GET/POST /api/penghuni/laporan-kerusakan` — peran penghuni (kamar_id dari kontrak aktif)
- `GET /api/lampiran-kerusakan/{id}` — publik + `signed:relative`, 30 menit

### Decisions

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

### Steps

1. `api/src/fasilitas.rs` — CRUD + sync + audit.
2. `api/src/kerusakan.rs` — laporan CRUD, multipart foto, selesai, lampiran + signed.
3. Router + `Cargo.toml` (`axum` feature `multipart`).
4. `tests/kerusakan.rs` + perluas smoke.
5. CDP: bukti alur lapor→selesai di SPA (pola `e2e-kerusakan.mjs`).

### Acceptance

- Semua 9 endpoint menjawab bentuk resource Laravel.
- Duplikat nama fasilitas → 422 "Fasilitas dengan nama ini sudah ada."; sync dengan id tak dikenal → 422 "Ada fasilitas yang tidak dikenal."
- Laporan ganda (idx parsial) → 422 pesan Laravel; foto bukan gambar → 422.
- `selesai` mengubah `status_huni` sesuai kontrak + jejak audit.
- Lampiran: URL sah → 200 byte; salah signature → 403; kedaluwarsa → 403; id tak dikenal → 404.
- Penghuni tanpa kontrak → 422 pesan.
- CI hijau di PR.

## PR #10 (perangkat & aturan) — sudah diimplementasi

Modul: `api/src/perangkat.rs`, `api/src/aturan.rs`, `api/src/kripto.rs`. Tes: `api/tests/perangkat_aturan.rs`.


### Endpoint (10)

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

### Resource: PerangkatResource (pengurus)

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

### Resource: AturanResource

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

### Meta index

- perangkat: `{"jenis": ["wifi","cctv","rfid","lainnya"], "label_jenis": {"wifi":"WiFi","cctv":"CCTV","rfid":"Kartu RFID","lainnya":"Lainnya"}}`
- aturan: `{"kategori": ["umum","kebersihan","keamanan","tamu","pembayaran","lainnya"]}` (KATEGORI_UMUM — saran layar, bukan validasi)

### Validasi (SimpanPerangkatRequest) — pesan verbatim

- `jenis`: sometimes string in:[wifi,cctv,rfid,lainnya] — "Jenis perangkat harus WiFi, CCTV, kartu RFID, atau lainnya."
- `nama`: required string min:2 max:60 — "Nama perangkat wajib diisi." / "Nama perangkat minimal 2 huruf." / "Nama perangkat maksimal 60 huruf."
- `lokasi`: nullable string max:80 — "Letak perangkat maksimal 80 huruf."
- `nama_pengguna`: nullable string max:80 — "Nama pengguna atau SSID maksimal 80 huruf."
- `sandi`: nullable string max:120 — "Sandi maksimal 120 huruf."
- `catatan`: nullable string max:200 — "Catatan maksimal 200 huruf."
- `aktif`: sometimes boolean
- `urutan`: sometimes integer min:0 max:65535 — "Urutan harus angka bulat."

Default store: `jenis` absen → `wifi` (kunci `""`/null ditolak validasi `string`); `aktif` absen → `true`; `urutan` absen → 0; `lokasi`/`nama_pengguna`/`sandi`/`catatan` kosong → NULL.

### Validasi (SimpanAturanRequest) — pesan verbatim

- `judul`: required string max:120 — "Judul aturan wajib diisi." / "Judul aturan maksimal 120 karakter."
- `isi`: required string max:5000 — "Isi aturan wajib diisi." / "Isi aturan maksimal 5000 karakter."
- `kategori`: sometimes string max:40 (teks bebas — bukan enum; KATEGORI_UMUM hanya saran layar)
- `sanksi`: nullable string max:200
- `aktif`: sometimes boolean
- `urutan`: sometimes integer min:0 max:65535

Default store aturan: `kategori` absen → `umum` (default kolom; kunci `""` ditolak `string`); `aktif` absen → `true` (default kolom); `urutan` absen → 0.

### Bentuk domain

**Audit** (aksi `perangkat.tambah`/`ubah`/`hapus`, entitas `perangkat`; `aturan.tambah`/`ubah`/`hapus`, entitas `aturan_kos`):
- salinan perangkat: {id, jenis, nama, lokasi, nama_pengguna, catatan, ada_sandi, aktif, urutan} — **tanpa sandi**; bila sandi diganti di update → nilai_baru dapat kunci tambahan `sandi_diganti: true` (hanya itu, tidak ada nilainya).
- salinan aturan: {judul, kategori, isi, sanksi, urutan, aktif} (tanpa id di store/destroy... **PERIKSA**: store memakai `$aturan->only([judul,kategori,isi,sanksi,urutan,aktif])` → tanpa id; destroy juga tanpa id di nilai_lama. entitas_id kolom terpisah.
- update diff-based: `array_diff_assoc(strval(sesudah), strval(sebelum))` → hanya kunci berubah yang masuk audit (nilai_lama/nilai_baru `array_intersect_key`). Tidak ada perubahan → tidak ada baris audit.
- store nilai_baru lengkap; destroy nilai_lama lengkap.

**Perilaku update**: hanya kolom hadir di body (`validated()`). Sandi: `isset(sandi) && sandi !== null && sandi !== ''` → diganti; selain itu kolom `sandi` dikeluarkan dari update ("jangan ganti", bukan "hapus"). String kosong `""` sudah menjadi null via ConvertEmptyStringsToNull — jadi `sandi: ""` atau `sandi: null` keduanya "jangan ganti".

**indexPenghuni**: kontrak aktif penghuni → WiFi + aktif, order urutan,id; tanpa kontrak aktif → `{"data":[]}` (200, bukan galat). Bentuk baris: id, nama, lokasi, nama_pengguna, sandi (nilai asli terbaca dari cast encrypted), catatan.

### Kolom DB

- `perangkat`: id bigint PK; jenis varchar(20) NOT NULL DEFAULT 'wifi' + CHECK (wifi|cctv|rfid|lainnya); nama varchar(60) NOT NULL; lokasi varchar(80) NULL; nama_pengguna varchar(80) NULL; sandi text NULL (encrypted cast — Laravel Crypt encrypt/decrypt); catatan varchar(200) NULL; aktif bool NOT NULL DEFAULT true; urutan smallint NOT NULL DEFAULT 0.
- `aturan_kos`: id bigint PK; judul varchar(120) NOT NULL; isi text NOT NULL; kategori varchar(40) NOT NULL DEFAULT 'umum'; sanksi varchar(200) NULL; aktif bool NOT NULL DEFAULT true; urutan smallint NOT NULL DEFAULT 0.

**Enkripsi sandi**: kolom `sandi` memakai cast `encrypted` Laravel. Laravel di proyek ini memakai cipher **AES-256-CBC** (bukan GCM): payload `base64({"iv":base64,"value":base64,"mac":hex-hmac-sha256,"tag":""})`, MAC = `hash_hmac('sha256', iv.value, APP_KEY)`; nilai dienkripsi tanpa PHP `serialize` (cast memanggil `encrypt($value, false)`). Huni menerapkannya di `api/src/kripto.rs` dengan `aes` + `cbc` + `hmac`; `APP_KEY` menerima bentuk `base64:…` maupun 32 karakter mentah. Tanpa `APP_KEY` yang sah, menulis/membaca sandi = 500, tidak pernah jatuh ke teks biasa. Fixture Laravel (dibuat PHP) dan known-answer dengan IV tetap diuji di `kripto.rs`; nilai yang ditulis huni juga diverifikasi bisa didekripsi Laravel. `APP_KEY` wajib diset di environment deploy dan CI (`ci.yml` memakai kunci uji tetap).

### Langkah

1. `api/src/perangkat.rs` + `api/src/aturan.rs` — 10 endpoint; pola tagihan.rs (`galat_bidang`, `catat_entitas`, tx).
2. `api/src/kripto.rs` — enkripsi AES-256-CBC + HMAC hex kompatibel Laravel (APP_KEY dari env).
3. Rute di `lib.rs`: index+sandi (pemilik,pengelola), store/update/destroy (wewenang kelola_kamar), indexPenghuni (penghuni auth), aturan index (pemilik,pengelola), aturan store/update/destroy (wewenang kelola_kamar).
4. `tests/perangkat_aturan.rs` — validasi; sandi tidak pernah di index/audit; sandi endpoint; penghuni tanpa kontrak → []; diff-based audit; `ada_sandi` benar untuk sandi '' vs null.

### Acceptance

- 10 endpoint menjawab bentuk resource + meta persis.
- `GET /perangkat` TIDAK memuat sandi; `GET /perangkat/{id}/sandi` memuatnya.
- Penghuni (kontrak aktif) → hanya WiFi aktif **dengan sandi**; tanpa kontrak → [].
- Update dengan `sandi: ""` → sandi tidak berubah, audit `sandi_diganti` tidak muncul.
- Update tanpa perubahan → tidak ada baris audit `perangkat.ubah`.
- Audit aturan: nilai tanpa id (hanya kolom domain), diff-based.
- Sandi lama yang ditulis Laravel masih terbaca huni (kompatibilitas enkripsi).
- CI hijau.

