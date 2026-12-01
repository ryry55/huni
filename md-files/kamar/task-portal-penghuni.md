# PR #13 — Portal penghuni: tagihan, aturan, rekening, kontrak (T9, O-1, REV-UI-05)

## Endpoint (4)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/penghuni/tagihan` | auth → wajib_ganti_sandi → peran:penghuni | Semua tagihan milik sendiri (termasuk dibatalkan), `periode DESC, id DESC`; meta tanggal_acuan/simulasi/demo_mode |
| 2 | `GET /api/penghuni/aturan` | idem | Hanya `aktif = true`; `urutan, id`; TANPA meta |
| 3 | `GET /api/penghuni/rekening` | idem | Hanya `aktif = true`; `urutan, id`; TANPA meta; tanpa bytea |
| 4 | `GET /api/penghuni/kontrak` | idem | Kontrak aktif milik sendiri; tanpa → `{"data":null}` (bukan 404) |

Semua read-only; tidak ada validasi body/query. Kerusakan portal (`/penghuni/laporan-kerusakan`), perangkat penghuni, bayar-daring — SUDAH ada di huni; jangan duplikat.

## Bentuk respons

### 1. tagihan

```json
{
  "data": [/* TagihanResource lengkap */],
  "meta": {"tanggal_acuan": "2026-12-01", "simulasi": false, "demo_mode": true}
}
```

- Isolasi: `WHERE kontrak.penghuni_id = user.penghuni_id` (akun penghuni tanpa `penghuni_id` → `{"data":[],"meta":{…}}`, bukan galat).
- Elemen = TagihanResource sama seperti `GET /tagihan` pengurus huni (PR tagihan huni sudah punya bentuk ini di `tagihan.rs` — **pakai bentuk yang sudah ada**, termasuk `denda_ringkas`, `rincian`, `pembayaran`, `kontrak`, `tarif_terpakai`, `kebijakan_terpakai`), dengan perbedaan muatan relasi portal:
  - `denda_dimaafkan_oleh_nama` → **null** (relasi pemaaf tidak dimuat)
  - `dibatalkan_oleh_nama` → **null** (idem)
  - `pembayaran[].sudah_dibalik` → **null** (relasi pembalik tidak dimuat)
  - `pembayaran[].diterima_oleh_nama` → **null** (relasi penerima tidak dimuat)
  - `pembayaran[].verifikasi_terakhir` → **null** (relasi verifikasi tidak dimuat)
  - `kontrak.penghuni` **dimuat**: `{id, nama, no_hp}` (data diri sendiri — REV-UI-03); `kontrak.kamar` `{id, nomor}`
  - `dibayar` = `SUM(pembayaran.jumlah)` (termasuk pembalik negatif); `sisa` = `max(0, total - dibayar)`
- Urutan pembayaran: `tanggal_pembayaran ASC, id ASC`.

### 2. aturan

```json
{"data": [{"id": 1, "judul": "Tamu", "isi": "…", "kategori": "umum", "sanksi": "…", "aktif": true, "urutan": 1}]}
```

Bentuk item = AturanResource (PR #10) — 7 field sama. Tanpa `meta.kategori` (beda versi pengurus), tanpa baris non-aktif.

### 3. rekening

```json
{"data": [/* RekeningResource 12 field sama seperti PR #9 — tanpa bytea */]}
```

Tanpa `meta` (beda versi pengurus). Select kolom eksplisit tanpa `gambar`; `gambar_path` relatif `/rekening/{id}/gambar`.

### 4. kontrak

```json
{"data": {"id": 3, "kamar_id": 7, "penghuni_id": 5, "tgl_masuk": "2026-08-15", "tgl_keluar": null, "tarif_awal": 1500000, "status": "aktif", "kamar": {"id": 7, "nomor": "A-2"}, "penghuni": null}}
```

`penghuni` **null** (hanya `with('kamar')`). Tanpa kontrak aktif → `{"data": null}`.

### Galat middleware (sama untuk keempatnya)

- 401 tanpa token: `{"message":"Unauthenticated."}`
- 403 wajib_ganti_sandi: `{"message":"Kata sandi akun ini harus diganti sebelum aplikasi bisa dipakai.","kode":"wajib_ganti_sandi"}`
- 403 peran: `{"message":"Peran Anda tidak berhak mengakses sumber daya ini."}`

## Aturan domain

1. Denda & total dihitung dari `PenghitungDenda` yang sudah ada di huni (PR tagihan #7): bentuk denda dari `kebijakan_terpakai.denda` (dokumen beku), fallback kolom lama persen_harian; status lunas/dibatalkan → denda 0 + `alasan_berhenti` "Tagihan sudah lunas."/"Tagihan dibatalkan."; dasar pokok penuh kecuali `tanggalPokokLunas()` di masa lalu (denda dibekukan, `alasan_berhenti` "Pokok tagihan sudah dibayar penuh pada {Y-m-d}, jadi denda berhenti bertambah.").
2. `denda` = `total_final !== null ? max(0, total_final - pokok) : hasil.denda`; `total` = `total_final ?? pokok + denda`.
3. Semua endpoint read-only: tanpa tx, tanpa audit.

## Edge case

- Akun yatim: tagihan → `{"data":[]}`, kontrak → `{"data":null}`; aturan/rekening normal.
- Tagihan dibatalkan tetap tampil lengkap dengan `alasan_batal`/`dibatalkan_pada`.
- `plafon`/`sisa_hari_ke_plafon` null (bukan 0) untuk nominal_tetap/tanpa_denda.
- `alasan_berhenti` `""` bila tidak berhenti.
- Angka rupiah int, bukan string.
- Pemilik/pengelola memanggil → 403 peran.

## Langkah

1. `api/src/portal.rs` — 4 endpoint GET. Bentuk TagihanResource: gunakan serialisasi tagihan yang sudah ada di `tagihan.rs` (fungsi baris-ke-JSON), tambahkan switch "portal" untuk relasi yang tidak dimuat (null) vs pengurus (dimuat).
2. Rute di `lib.rs` dalam grup penghuni yang sudah ada (kerusakan penghuni sudah di sana).
3. `tests/portal.rs` — 4 endpoint: bentuk persis field-by-field (bandingkan contoh JSON notes/portal-penghuni.md), akun yatim, tanpa kontrak, null-relasi, 403 pemilik.

## Acceptance

- 4 endpoint menjawab bentuk persis (json! banding field-by-field vs contoh notes).
- Relasi tidak-dimuat = null (bukan false/"").
- Kontrak `data: null` tanpa 404; tagihan akun yatim `data: []`.
- Aturan/rekening penghuni tidak pernah memuat baris non-aktif.
- CI hijau.
