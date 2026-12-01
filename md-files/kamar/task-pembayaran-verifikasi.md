# PR #14 — Pembayaran: daftar, verifikasi, pembalik, rekap (T20, REV-FIN-01/03/06, REV-SEC-06)

## Endpoint (6)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/pembayaran` | `peran:pemilik,pengelola` | `dari`+`sampai` wajib; `per_page` opsional (halaman) |
| 2 | `GET /api/pembayaran/penerima` | `peran:pemilik,pengelola` | Daftar user pemilik+pengelola order `name` |
| 3 | `GET /api/pembayaran/tunai-saya` | `peran:pemilik,pengelola` | Rekap tunai yang kuterima; default rentang bulan ini |
| 4 | `GET /api/rekap` | `peran:pemilik` (SAJA — REV-SEC-06) | Rekap pendapatan lengkap; rentang opsional |
| 5 | `POST /api/pembayaran/{id}/verifikasi` | `wewenang:verifikasi_pembayaran` | 201; catatan sendiri pengelola → 403; tabel append-only |
| 6 | `POST /api/pembayaran/{id}/pembalik` | `wewenang:verifikasi_pembayaran` | 201; baris negatif + status tagihan turun; tidak ada notifikasi |

Semua dalam auth + wajib_ganti_sandi. Catat: **pembayaran dicatat lewat endpoint bayar tagihan (PR #7 huni `tagihan.rs::bayar`) — PR ini hanya daftar/verifikasi/balik/rekap**.

## Request & validasi — pesan verbatim

### index
- `dari` required `date_format:Y-m-d` — "dari wajib diisi." / "dari harus berformat Y-m-d." (`dari` TIDAK diterjemahkan — tidak ada di peta attributes)
- `sampai` required `date_format:Y-m-d` `after_or_equal:dari` — "sampai harus tanggal setelah atau sama dengan :date." (:date = nilai dari)
- `per_page` opsional; bila filled: integer min:1 max:200 — "per_page harus berupa bilangan bulat." / "per_page harus setidaknya 1." / "per_page tidak boleh lebih besar dari 200."
- Bentuk `message` 422: pesan pertama + " (and N more errors)" bila >1.

### verifikasi (VerifikasiPembayaranRequest)
- `keputusan` required in:[terima,tolak] — "Keputusan verifikasi wajib dipilih." / "Keputusan verifikasi harus \"terima\" atau \"tolak\"."
- `catatan` nullable required_if:keputusan,tolak max:255 — "Penolakan harus menyebutkan alasannya." / "Catatan terlalu panjang (maksimal 255 karakter)."

### pembalik
- `alasan` required string max:255 (inline) — "alasan wajib diisi." / "alasan tidak boleh lebih dari 255 karakter." (`alasan` ADA di peta attributes)

### rekap/tunai-saya
- `dari`/`sampai` nullable date_format; default dari = awal bulan hari ini, sampai = hari ini.

## Bentuk respons

### 1. index

```json
{
  "data": [/* PembayaranResource */],
  "meta": {"dari": "2026-11-01", "sampai": "2026-11-30", "metode": {"tunai": "Tunai", "transfer": "Transfer bank", "qris": "QRIS", "gateway": "Payment gateway"}}
}
```

`per_page` terisi → meta tambah `per_page`, `halaman`, `halaman_terakhir`, `total`. Query: `tanggal_pembayaran BETWEEN`, order `tanggal_pembayaran DESC, id DESC`; eager `verifikasi`, `pencatat`, `penerima`, `pembalik`, `tagihan.kontrak.penghuni`, `tagihan.kontrak.kamar`.

### PembayaranResource — field-by-field

| Field | Nilai |
|---|---|
| `id` | int |
| `tagihan_id` | int |
| `pembalik_id` | null/int |
| `adalah_pembalik` | bool (pembalik_id !== null) |
| `sudah_dibalik` | whenLoaded(pembalik) → bool; **kunci HILANG bila relasi tidak dimuat** (bukan null, bukan false) |
| `jumlah` | int (positif/pembalik negatif) |
| `tanggal_pembayaran` | "Y-m-d" |
| `metode` | null/`tunai`/`transfer`/`qris`/`gateway` |
| `metode_label` | null → "Tidak tercatat"; else label map (tunai "Tunai", transfer "Transfer bank", qris "QRIS", gateway "Payment gateway") atau nilai mentah |
| `sumber` | `dicatat_pemilik`/`gateway_webhook` |
| `sumber_label` | "Dicatat manual" / "Webhook gateway" |
| `referensi` | null/string |
| `dicatat_oleh` | null/int user id |
| `dicatat_oleh_nama` | whenLoaded(pencatat) → name/null |
| `diterima_oleh` | null/int |
| `diterima_oleh_nama` | whenLoaded(penerima) → name/null |
| `penghuni_nama` | tagihan.kontrak.penghuni.nama bila dimuat; else null |
| `kamar_nomor` | tagihan.kontrak.kamar.nomor bila dimuat; else null |
| `tagihan_periode` | tagihan.periode "Y-m-d" bila dimuat; else null |
| `verifikasi_terakhir` | null / `{id, keputusan, catatan, diverifikasi_oleh, diverifikasi_pada ISO8601}` — baris TERAKHIR (id terbesar) |
| `catatan` | null/string |
| `dicatat_pada` | created_at ISO8601 |

### 2. penerima

```json
{"data": [{"id": 2, "nama": "Sari Pengelola", "peran": "pengelola"}]}
```

`users WHERE peran IN (pemilik, pengelola) ORDER BY name` — kolom id, name, peran.

### 3. tunai-saya

```json
{
  "data": {"dari": "2026-11-01", "sampai": "2026-11-30", "jumlah": 500000, "transaksi": 1, "pembalik": {"jumlah": -500000, "transaksi": 1}, "catatan": "Uang tunai yang tercatat Anda terima pada rentang ini. Sistem belum mencatat setoran, jadi angka ini belum dikurangi setoran apa pun."},
  "meta": {"penerima_id": 2, "penerima_nama": "Sari Pengelola", "simulasi": false, "demo_mode": true}
}
```

### 4. rekap (hanya pemilik)

`data`:
- `dari`, `sampai` (Y-m-d)
- `total` int (SUM net)
- `jumlah_transaksi` int (non-pembalik saja)
- `pembalik` `{jumlah: int negatif, transaksi: int}`
- `per_metode` list 4 metode lengkap `{metode, label, jumlah, transaksi}` (nol bila kosong)
- `per_sumber` list 2 `{sumber, label, jumlah, transaksi}`
- `tanpa_metode` `{jumlah, transaksi}`
- `tunai_di_tangan` `[]` / list `{diterima_oleh, nama, jumlah, transaksi}` order jumlah DESC; nama null → "Tidak tercatat"; user hilang → "Akun terhapus"
- `piutang` `{tagihan_terbuka: int, denda_belum_dibayar: int}` (tagihan status bukan lunas/dibatalkan; TIDAK masuk total)
- `hunian` `{jumlah_kamar, hari, hari_tersedia, hari_terisi, occupancy_rate float 1 desimal|null bila 0 kamar}` — hari-kamar overlap kedua ujung inklusif
- `simulasi` bool, `demo_mode` bool

### 5. verifikasi — 201

```json
{"data": {"verifikasi": {"id": 1, "keputusan": "terima", "catatan": null, "diverifikasi_pada": "2026-12-01T00:00:00+07:00"}, "pembayaran": {/* PembayaranResource; tagihan TIDAK dimuat → penghuni_nama/kamar_nomor/tagihan_periode null, kunci sudah_dibalik HILANG */}}}
```

### 6. pembalik — 201

```json
{"data": {"pembalik": {/* resource baris negatif */}, "pembayaran": {/* asal, sudah_dibalik: true */}, "status_tagihan": "belum_bayar"}}
```

### Galat domain — verbatim

- 403 catatan sendiri: `{"message": "Anda tidak bisa memeriksa pembayaran yang Anda catat sendiri. Minta pemilik atau pengelola lain yang memeriksanya.", "kode": "verifikasi_catatan_sendiri"}` — hanya pengelola; pemilik dikecualikan.
- 422 VerifikasiDitolak (tolak + catatan whitespace-only): `{"message": "Penolakan pembayaran harus menyebutkan alasannya, supaya yang mencatatnya tahu apa yang perlu diperbaiki dan tidak mencatat ulang baris yang sama.", "errors": {"catatan": ["<pesan sama>"]}}`
- 422 pembalik (errors.alasan):
  - "Pembalikan pembayaran harus menyebutkan alasannya, supaya angka yang berkurang di rekap bisa dijelaskan."
  - "Baris ini adalah pembalik, bukan pembayaran. Pembalik tidak bisa dibalik lagi; catat pembayaran baru bila uangnya memang diterima."
  - "Pembayaran Rp 500.000 sudah dibalik sebelumnya. Satu pembayaran hanya bisa dibalik sekali." (number_format id)
- 404: `{"message":"No query results for model [App\\Models\\Pembayaran] 999999."}`

## Aturan domain

### verifikasi
1. REV-FIN-03 dulu: pengelola + `dicatat_oleh == user id` → 403 kode `verifikasi_catatan_sendiri`.
2. catatan di-trim; kosong → null. `keputusan == "tolak" && catatan == null` → 422 VerifikasiDitolak.
3. tx: re-read pembayaran `FOR UPDATE`; `$sebelum = keputusan verifikasi terakhir`.
4. INSERT verifikasi (pembayaran_id, diverifikasi_oleh, keputusan, catatan) — tabel append-only; yang berlaku = baris TERAKHIR.
5. audit `pembayaran.verifikasi` (entitas pembayaran, entitas_id = pembayaran.id): nilai_lama `{verifikasi: sebelum|null}`, nilai_baru `{verifikasi: keputusan, catatan, jumlah: int, metode}`.
6. notifikasi `pembayaran.diverifikasi`: penerima = pengurus kecuali pelaku + pencatat (unique); judul "Pembayaran diterima" / "Pembayaran ditolak saat pemeriksaan"; pesan `"{pelaku} memeriksa pembayaran Rp {n}{ untuk tagihan {F Y}}: {diterima|ditolak}."`; tautan `/pemilik/rekap`; label_peristiwa "Pembayaran diperiksa"; kanal in_app.
7. TIDAK mengubah jumlah pembayaran / status tagihan.

### balik
1. alasan trim; kosong → 422 pembalikTanpaAlasan.
2. tx: asal FOR UPDATE; adalahPembalik → 422; sudah ada pembalik (where pembalik_id = asal.id) → 422 sudahDibalik.
3. tagihan FOR UPDATE; simpan `sebelum` status + `dibayarSebelum` (SUM).
4. INSERT pembalik: tagihan_id asal, pembalik_id = asal.id, `jumlah = -asal.jumlah`, metode = asal.metode, sumber `dicatat_pemilik`, referensi = asal.referensi, dicatat_oleh = user, `diterima_oleh = asal.diterima_oleh` (disalin), `tanggal_pembayaran = hari ini` (WaktuSistem, BUKAN tanggal asal), catatan = alasan.
5. status baru: sebelum `dibatalkan` → tetap; `dibayarSesudah <= 0` → `belum_bayar`; else `sebagian`.
6. UPDATE tagihan: status; `total_final = null` kecuali status baru `lunas` (tidak mungkin dari pembalik — selalu dilepas).
7. audit `pembayaran.balik`, entitas_id = **id baris PEMBALIK**: nilai_lama `{pembayaran_id, jumlah: int, status_tagihan: sebelum, dibayar: dibayarSebelum}`, nilai_baru `{status_tagihan: sesudah, dibayar: dibayarSesudah, pembalik_id, jumlah: int, alasan}`.
8. TANPA notifikasi (audit saja).

### rekap
- Satu agregat GROUP BY metode, sumber, diterima_oleh dengan COUNT FILTER + SUM (lihat notes L242-250).
- piutang: tagihan NOT IN (lunas, dibatalkan) + withSum total_dibayar + denda per PenghitungDenda.
- hunian: kontrak `tgl_masuk <= sampai AND (tgl_keluar IS NULL OR tgl_keluar >= dari)`; hari terisi overlap clamp inklusif.

## Kolom DB

- `pembayaran`: id; tagihan_id FK; pembalik_id FK nullable UNIQUE; jumlah decimal(14,0) + CHECK tanda (pembalik negatif, biasa positif); tanggal_pembayaran date; catatan nullable + CHECK `pembalik_ada_alasan`; metode nullable CHECK IN (tunai|transfer|qris|gateway) + CHECK `pembayaran_tunai_ada_pemegang`; sumber CHECK IN (dicatat_pemilik|gateway_webhook); referensi nullable; dicatat_oleh FK nullOnDelete; diterima_oleh FK; created_at. **Trigger append-only (tolak UPDATE/DELETE) + trigger tolak pembalik-bertingkat** — cek nama trigger di baseline.
- `verifikasi_pembayaran`: id; pembayaran_id FK; diverifikasi_oleh FK nullOnDelete; keputusan CHECK IN (terima|tolak); catatan nullable CHECK `tolak_beralasan`; created_at; trigger append-only; index (pembayaran_id, id).
- `log_audit`, `users`, `notifications` — baca/tulis biasa.

## Langkah

1. `api/src/pembayaran.rs` — 6 endpoint; pola tagihan.rs (galat_bidang, catat_entitas, tx + FOR UPDATE).
2. Notifikasi: pakai infrastruktur `notifications` insert yang dipakai domain lain huni (cek modul notifikasi huni yang sudah ada / PR notifikasi; bila belum ada, tulis helper insert baris notifications di sini dan PR notifikasi #15 melengkapinya).
3. Rekap: satu query agregat + dua query bantu (piutang, hunian).
4. `tests/pembayaran.rs` — verbatim: 403 catatan sendiri; 422 whitespace; pembalik bertingkat; status turun; rekap bentuk; index per_page.

## Acceptance

- 6 endpoint bentuk respons persis (json! field-by-field vs notes).
- Verifikasi ulang menambah baris; keputusan terakhir menang; audit nilai_lama = keputusan sebelum.
- Pembalik: baris negatif + tanggal HARI INI (bukan tanggal asal), diterima_oleh disalin, total_final dilepas, status turun benar, audit entitas_id = pembalik.
- Rekap: per_metode 4 baris selalu; tunai_di_tangan "Tidak tercatat"/"Akun terhapus"; piutang tidak masuk total; hunian inklusif.
- Pesan 422/403/404 verbatim.
- CI hijau.
