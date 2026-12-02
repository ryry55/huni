# Task: Rekening & gambar QRIS tujuan pembayaran — PR #9

Status: **sudah diimplementasi** (`api/src/rekening.rs`, tes `api/tests/rekening.rs`).

## Endpoint (5)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/rekening` | `peran:pemilik,pengelola` | Kolom `gambar` bytea TIDAK di-SELECT; `?aktif=` boolean (`filled` → where); order `urutan` lalu `id`; meta jenis/label/batas/mime |
| 2 | `POST /api/rekening` | `peran:pemilik` | 201; tx: INSERT + gambar + audit `rekening.tambah` (nilai_baru: salinan) |
| 3 | `PUT /api/rekening/{id}` | `peran:pemilik` | 200; tx: update kolom yang hadir saja + gambar + audit `rekening.ubah` (nilai_lama salinan LENGKAP, nilai_baru salinan fresh) |
| 4 | `DELETE /api/rekening/{id}` | `peran:pemilik` | 200 `{"data":{"id":id}}`; audit `rekening.hapus` (nilai_lama salinan lengkap) |
| 5 | `GET /api/rekening/{id}/gambar` | auth saja (semua peran, DI DALAM `WajibGantiSandi`) | Penghuni + non-aktif → 404; tanpa gambar → 404; sukses = bytes + header keamanan |

Rute `gambar` terdaftar di luar grup peran (hanya auth + WajibGantiSandi) karena semua peran memanggilnya; penyaringan rekening mana yang boleh dibaca dilakukan di controller: **penghuni hanya boleh rekening aktif**.

`PUT /api/rekening/{id}` juga menerima `POST + _method=PUT`: SPA mengirim unggahan berkas lewat `POST` dengan `_method`, karena PHP tidak mengurai badan multipart pada PUT. Handler yang sama menangani keduanya.

## Resource: RekeningResource

```json
{
  "id": 1,
  "jenis": "qris",
  "jenis_label": "QRIS",
  "nama": "QRIS BCA",
  "nomor": null,
  "atas_nama": null,
  "catatan": "Pindai saja di meja",
  "punya_gambar": true,
  "gambar_mime": "image/png",
  "gambar_ukuran": 123456,
  "gambar_path": "/rekening/1/gambar",
  "aktif": true,
  "urutan": 0
}
```

- `jenis_label`: dari `LABEL_JENIS` (transfer → "Transfer bank", qris → "QRIS"); fallback jenis mentah.
- `punya_gambar`: `gambar_mime !== null && gambar_ukuran !== null`.
- `gambar_path`: `"/rekening/"+id+"/gambar"` bila punya gambar, selain itu `null` (bukan path 404 — `<img>` yang menunjuk 404 menampilkan ikon rusak).
- `gambar_ukuran` int, `aktif` bool, `urutan` int.

## Meta index

```json
"meta": {
  "jenis": ["transfer", "qris"],
  "label_jenis": { "transfer": "Transfer bank", "qris": "QRIS" },
  "batas_gambar": 2097152,
  "mime_gambar": ["image/png", "image/jpeg", "image/webp"]
}
```

## Validasi (SimpanRekeningRequest) — pesan verbatim

- `jenis`: sometimes string in:[transfer,qris] — "Jenis rekening harus transfer atau qris."
- `nama`: required string max:60 — "Sebutkan nama bank atau penyedia QRIS-nya." / "Nama bank atau penyedia maksimal 60 karakter."
- `nomor`: nullable string max:60 — "Nomor rekening maksimal 60 karakter."
- `atas_nama`: nullable string max:80 — "Nama pemilik rekening maksimal 80 karakter."
- `catatan`: nullable string max:200 — "Catatan maksimal 200 karakter."
- `gambar`: nullable file max:2048 — "Gambar maksimal 2 MB. Foto QRIS dari ponsel biasanya di bawah 400 kB." / "Gambar gagal diunggah. Coba pilih ulang berkasnya."
- `hapus_gambar`: sometimes boolean
- `aktif`: sometimes boolean
- `urutan`: sometimes integer min:0 max:65535

Default di store: `jenis` kosong/absen → `transfer`; `aktif` absen → `true`; `urutan` absen → 0. `nomor`/`atas_nama`/`catatan` kosong di store → NULL (`filled`).

**Perilaku update (dari Laravel `update($request->only([…]))`)**: hanya kolom yang HADIR di body yang diubah. String kosong `""` sudah menjadi `null` sebelum controller (middleware `ConvertEmptyStringsToNull` Laravel) — jadi mengirim `""` menyimpan NULL, sama dengan store. `false`/`0` tetap nilai aslinya (hanya `""` yang dikonversi).

## Gambar QRIS — aturan domain (PenyimpanGambarQris)

Urutan pemeriksaan `periksa`:
1. Unggahan tidak valid → `gagalUnggah()`
2. ukuran ≤ 0 → `kosong()`
3. ukuran > 2 MiB → `terlaluBesar(ukuran, batas)`
4. `getimagesize` gagal → `bukanGambar()` (menangkap PDF dinamai .png — isi yang dibaca, bukan nama)
5. mime tidak ada di daftar tertutup {png, jpeg, webp} → `formatTidakDidukung(mime)` — SVG ditolak
6. isi kosong → `kosong()`

Pesan verbatim (GambarQrisDitolak):
- `gagalUnggah()`: "Berkas gagal diunggah. Biasanya karena ukurannya melebihi batas server; coba pilih ulang gambarnya."
- `kosong()`: "Berkas kosong. Pilih gambar QRIS yang benar."
- `bukanGambar()`: "Berkas ini bukan gambar yang bisa dibaca. Pilih berkas PNG, JPG, atau WEBP - nama berkas yang berakhiran .png tidak menjamin isinya gambar."
- `formatTidakDidukung(mime)`: "Format gambar \"{mime}\" tidak didukung. Pakai PNG, JPG, atau WEBP. SVG sengaja ditolak karena bisa memuat skrip."
- `terlaluBesar(ukuran, batas)`: "Gambar terlalu besar ({kB, format id ribuan-titik} kB). Maksimal {MB} MB - cukup untuk foto QRIS dari ponsel, dan lebih besar dari itu tidak akan terbaca lebih baik." ({kB} = round(ukuran/1024) diformat `number_format` id: 3000 → "2.952")
- `hanyaUntukQris()`: "Gambar hanya berlaku untuk jenis QRIS. Rekening transfer ditampilkan sebagai nomor rekening, bukan gambar."

## Bentuk domain

**simpanGambarBilaAda** (dipanggil di dalam tx; GalatQrisDitolak → rollback + 422 `{message, errors:{gambar:[pesan]}}`):
1. `hapus_gambar` truthy → NULL-kan gambar+mime+ukuran (kolom lain tak tersentuh), RETURN — unggahan bersamaan diabaikan.
2. Tanpa file `gambar` → return.
3. `jenis !== 'qris'` → `hanyaUntukQris()` — tidak ada rekening transfer dengan gambar setengah jadi.
4. `periksa()` lalu `simpan()`: `UPDATE rekening SET gambar = decode(?, 'base64'), gambar_mime = ?, gambar_ukuran = ? WHERE id = ?` — bytea WAJIB lewat `decode(?,'base64')`; param teks biasa tersimpan 0-byte TANPA galat (silent corruption).

**Audit** (aksi `rekening.tambah` / `rekening.ubah` / `rekening.hapus`, entitas `rekening`): nilai = salinan {id, jenis, nama, nomor, atas_nama, catatan, punya_gambar, gambar_mime, gambar_ukuran, aktif, urutan} — **tanpa bytes** (log dibaca manusia; `punya_gambar` cukup menjawab "apakah gambarnya ada"). nilai_lama di update/hapus dikirim LENGKAP, bukan hanya id — baris bisa sudah terhapus saat pertanyaan "dulu transfer ke mana" datang.

**Endpoint gambar** — header wajib:
- `Content-Type: {gambar_mime}` (fallback `application/octet-stream`)
- `Content-Length: {jumlah byte}`
- `Cache-Control: private, max-age=300, no-transform`
- `X-Content-Type-Options: nosniff`
- `Content-Security-Policy: default-src 'none'; img-src 'self' data:; sandbox`
- `Content-Disposition: inline; filename="qris-{id}.{png|jpg|webp}"` (ekstensi dari MIME_GAMBAR, fallback `bin`)

**404**: penghuni + rekening non-aktif (bukan 403 — penghuni tidak berhak tahu rekening lama itu ada); atau rekening tanpa gambar ("Rekening ini tidak punya gambar.").

## Kolom DB (rekening)

id bigint PK; jenis varchar(20) NOT NULL DEFAULT 'transfer'; nama varchar(60) NOT NULL; nomor varchar(60) NULL; atas_nama varchar(80) NULL; catatan varchar(200) NULL; aktif bool NOT NULL DEFAULT true; urutan smallint NOT NULL DEFAULT 0; gambar bytea NULL (SET STORAGE EXTERNAL); gambar_mime varchar(60) NULL; gambar_ukuran integer NULL.

## Langkah

1. `api/src/rekening.rs` — 5 endpoint; pola tagihan.rs (`galat_bidang`, `catat_entitas` dari fasilitas.rs, tx).
2. Tulis bytea via `decode($1,'base64')`; baca via `SELECT gambar FROM rekening WHERE id=$1`.
3. Rute di `lib.rs`: index (pemilik,pengelola), store/update/destroy (pemilik), gambar (auth saja, di dalam gate `wajib_ganti_sandi` yang sudah ada di pengguna.rs). Daftarkan `POST /api/rekening/{id}` untuk `_method=PUT`; naikkan `DefaultBodyLimit` ke 8 MB (sama dengan `post_max_size` Laravel) supaya gambar 2 MB tidak dijawab 413 oleh axum.
4. `tests/rekening.rs` — validasi; transfer+gambar → 422 verbatim; gambar header; penghuni non-aktif → 404; `?aktif=1`; hapus_gambar; audit 3 aksi.

## Acceptance

- 5 endpoint menjawab bentuk resource + meta persis di atas.
- POST transfer + file gambar → 422 `errors.gambar` = pesan `hanyaUntukQris` verbatim; baris tidak tersimpan.
- `GET /rekening/{id}/gambar` mengirim 6 header persis, Content-Type dari mime, filename="qris-1.png".
- Penghuni meminta gambar rekening non-aktif → 404.
- Index tanpa bytea di SELECT (cek query log), `?aktif=0`/`?aktif=1` bekerja.
- Audit 3 aksi — nilai tanpa bytes, update mengirim nilai_lama lengkap.
- CI hijau.
