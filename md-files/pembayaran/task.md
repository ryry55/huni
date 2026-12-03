# Task: Pembayaran — PR #12, #14, #15

Satu fitur = satu task.md. Status: **PR #12, #14, dan #15 sudah diimplementasi** (`api/src/gateway.rs`, `api/src/pembayaran.rs`, `api/src/tunggakan.rs`; tes `api/tests/gateway.rs`, `api/tests/pembayaran.rs`, `api/tests/tunggakan_ekspor.rs`).

## PR #12 (bayar daring Midtrans + cron) — SUDAH diimplementasi


### Endpoint (3)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `POST /api/tagihan/{id}/bayar-daring` | `peran:penghuni` (grup L182, dalam auth) | Isolasi R-07: tagihan orang lain → 404; membuat tautan Snap; status 201/200 |
| 2 | `POST /api/webhook/midtrans` | TANPA auth — dijaga `signature_key` SHA512 + `hash_equals`; throttle 120/menit | Semua hasil → 200 `{message, keadaan}`; tanda tangan salah → 401 "Tidak sah." |
| 3 | `GET /api/cron/tagihan` | TANPA auth — dijaga Bearer `CRON_SECRET` (`hash_equals`) | CRON_SECRET kosong → 503; rahasia salah → 401; sudah berjalan → 409 |

Bayar-daring ada di grup `peran:penghuni` (routes/api.php L182): hanya penghuni yang boleh memulai. `pastikanMilikSendiri` (penghuni pun) menolak tagihan milik penghuni lain dengan 404 — tagihan dibaca lewat `kontrak.penghuni_id`, bukan kolom tagihan.

### Bentuk respons

#### mulai (bayar-daring)

```json
{
  "data": {
    "order_id": "KOS-12-20261201120000",
    "jumlah": 1500000,
    "redirect_url": "https://app.sandbox.midtrans.com/snap/v2/vtweb/…",
    "kedaluwarsa_pada": "2026-12-01T13:00:00+07:00",
    "baru": true
  }
}
```

- 201 bila transaksi baru dibuat (`baru: true`); 200 bila memakai ulang transaksi menunggu yang masih berlaku (`baru: false`).
- `jumlah` int; `kedaluwarsa_pada` ISO8601 +07:00 atau null; `redirect_url` string.

Galat mulai:
- 503 `{message: "Pembayaran daring belum diaktifkan: MIDTRANS_SERVER_KEY belum diisi. Hubungi pemilik kos, atau bayar melalui transfer/QRIS seperti biasa.", kode: "gateway_belum_siap"}` (GatewayTidakSiap::kunciKosong)
- 502 `{message: "Pembayaran daring sedang tidak dapat diproses. Coba lagi beberapa saat, atau bayar melalui transfer/QRIS.", kode: "gateway_menolak"}` (GatewayMenolak — pesan asli Midtrans untuk log saja)
- 422 `{message: <pesan PembayaranDitolak>, kode: "pembayaran_ditolak"}` — verbatim:
  - sudah lunas: "Tagihan ini sudah lunas (dibayar Rp {n}). Tidak ada sisa yang bisa dibayar." (Rp format id ribuan-titik)
  - dibatalkan: "Tagihan ini dibatalkan. Pembayaran tidak dapat dicatat untuk tagihan yang dibatalkan."

#### webhook

```json
{"message": "Pembayaran tercatat.", "keadaan": "dibayar"}
```

`keadaan`: `dibayar` | `diabaikan` | `perlu_tindakan`. Alasan (`message`) verbatim:
- `dibayar`: "Pembayaran tercatat."
- `order_id tidak dikenal` → diabaikan
- `nominal tidak cocok (diminta %d, diterima %d)` → diabaikan
- `transaksi sudah dibayar sebelumnya` → diabaikan (idempoten)
- `transaksi sudah selesai (%s), status gagal diabaikan` → diabaikan
- `status gateway: %s` → diabaikan (pending dll.)
- `notifikasi ganda (kalah balapan)` → diabaikan (unique violation 23505)
- perlu_tindakan: pesan `PembayaranDitolak` (tagihan lunas lewat jalur lain) / "Pembayaran tercatat berlabel perlu tindakan: tagihannya sudah dibatalkan. Uangnya dikembalikan lewat Midtrans, di luar aplikasi."
- 401: `{message: "Tidak sah."}` — tanpa penjelasan (penyerang tidak boleh belajar apa pun)

#### cron tagihan

```json
{"data": {"dijalankan": true, "keluaran": "<output perintah terbitkan>"}}
```

- Rahasia kosong: 503 `{message: "Endpoint cron belum dikonfigurasi. Setel CRON_SECRET."}`
- Salah: 401 `{message: "Tidak berwenang."}`
- Terkunci (Cache::lock `penerbitan-tagihan-harian`, 600s): 409 `{"data":{"dijalankan": false, "keluaran": "Penerbitan lain sedang berjalan."}}`

### Bentuk domain

#### mulai (PembayaranGateway::mulai)
1. `siap()` serverKey kosong → 503.
2. tagihan `dibatalkan` → PembayaranDitolak::dibatalkan(); `lunas` → sudahLunas(totalDibayar()).
3. Transaksi menunggu yang ada → dipakai ulang bila `redirect_url` tidak null (`baru: false`); bila null (sisa kegagalan parsial) → baris dihapus, lanjut buat baru.
4. Nominal diminta = `penghitung->hitung(tagihan)->total() - totalDibayar()` → dibekukan: `jumlah` (sisa) + `total_beku` (total saat tautan dibuat; K-20: bayar nominal penuh = lunas, denda berjalan setelah tautan dimaafkan).
5. `jumlah <= 0` → sudahLunas.
6. order_id = `KOS-{tagihan_id}-{YmdHis WIB}`.
7. INSERT transaksi (menunggu) → panggil Snap → simpan token+redirect_url; gagal → DELETE baris (temuan #1: kegagalan gateway tidak boleh mengunci penghuni).
8. Keterangan item: `"Sewa kamar {nomor kamar|'kos'} - {F Y Indonesia}"` (locale id; bulan nama Indonesia), max 50 char di `name` item.
9. kedaluwarsa_pada = sekarang + `kedaluwarsa_menit` (default 60).

#### tanganiNotifikasi
1. order_id+status_code+gross_amount → SHA512 dengan server_key → `hash_equals` terhadap `signature_key`. Gagal → TandaTanganTidakSah → 401.
2. TransaksiGateway by order_id → null → diabaikan "order_id tidak dikenal".
3. `statusBerartiDibayar` (settlement; capture hanya bila fraud_status null/accept) → catatDibayar.
4. `statusBerartiGagal` (expire/cancel/deny/failure): transaksi sudah `dibayar`/`dibatalkan` → diabaikan; selain itu UPDATE status kedaluwarsa (expire) / gagal + transaction_id/status/fraud.
5. pending/lainnya → UPDATE transaction_id/status/fraud saja.
6. catatDibayar: idempoten (status sudah dibayar → diabaikan); nominal harus sama persis `diminta == round(gross_amount)` → tidak → diabaikan "nominal tidak cocok"; tx DB: PencatatPembayaran::catat(metode gateway, diterima_oleh null, referensi order_id, catatan "Pembayaran daring (Midtrans)", sumber gateway webhook, total_beku, terimaPadaBatal true) + UPDATE transaksi dibayar + dibayar_pada.
7. PembayaranDitolak saat catat (tagihan lunas lewat jalur lain) → transaksi tetap `dibayar`, hasil perlu_tindakan.
8. unique violation 23505 → diabaikan "notifikasi ganda (kalah balapan)".
9. statusSebelum dibatalkan → perlu_tindakan (uang dikembalikan di luar aplikasi).

#### cron (PenerbitanHarian::jalankan)
- `now('Asia/Jakarta')` → periode & hari-ini; Cache::lock `penerbitan-tagihan-harian` 600 detik; jalankan terbitkan massal (idempoten); keluaran = output perintah trim.

### Kolom DB (transaksi_gateway)

id bigint PK; tagihan_id bigint NOT NULL FK tagihan RESTRICT; order_id varchar(64) NOT NULL UNIQUE; jumlah numeric(14,0) NOT NULL; status varchar(20) NOT NULL DEFAULT 'menunggu' + CHECK (menunggu|dibayar|gagal|kedaluwarsa|dibatalkan); redirect_url text NULL; token varchar(128) NULL; transaction_id varchar(64) NULL; transaction_status varchar(32) NULL; fraud_status varchar(32) NULL; kedaluwarsa_pada timestamp(0) NULL; dibayar_pada timestamp(0) NULL; total_beku numeric(14,0) NULL; created_at/updated_at.

Index: UNIQUE (order_id); **UNIQUE partial `(tagihan_id) WHERE status = 'menunggu'`** (`transaksi_gateway_satu_menunggu_per_tagihan`) — satu tagihan satu transaksi menunggu; (tagihan_id, status); (status).

### Langkah

1. `api/src/gateway.rs` — 3 endpoint + verifikasi tanda tangan SHA512 (`sha2` crate — sudah dipakai? cek Cargo.toml).
2. Rute: webhook + cron di LUAR auth (throttle tidak ada di huni — catat sebagai perbedaan; huni tidak punya rate limiter per rute; catat shortcut).
3. `mulai` memanggil logika tagihan huni yang sudah ada (penghitung denda, totalDibayar).
4. HTTP client ke Midtrans: `reqwest` (cek Cargo.toml huni) Basic Auth server_key, timeout 20s.
5. PencatatPembayaran huni = `tagihan.rs::bayar` yang sudah ada — panggil jalur sama.
6. Cron memakai fungsi terbitkan massal dari tagihan.rs (terbitkan periode hari ini WIB).
7. Kunci cron: tabel cache_locks yang sudah ada di baseline (kolom key) — atau sederhana: `INSERT … ON CONFLICT DO NOTHING` + umur 600s; shortcut: tanpa cache Laravel, pakai advisory lock PostgreSQL `pg_try_advisory_lock`.
8. `tests/gateway.rs` — tanda tangan sah/tidak; nominal cocok/tidak; idempoten; order tak dikenal; cron secret kosong/salah; terkunci.

### Acceptance

- Tanda tangan salah → 401 "Tidak sah." tanpa detail; benar → 200 selalu (kecuali 500).
- Notifikasi settlement dengan nominal sama → pembayaran tercatat, tagihan lunas bila total_beku tercapai; notifikasi sama kedua kali → diabaikan "transaksi sudah dibayar sebelumnya".
- Nominal beda satu rupiah pun → diabaikan "nominal tidak cocok".
- `mulai` dua kali → transaksi sama dipakai ulang, `baru: false` 200.
- CRON_SECRET kosong → 503; salah → 401; dua pemanggilan bersamaan → yang kedua 409.
- Pesan-pesan verbatim sesuai daftar di atas.
- CI hijau.

<!-- shortcut: huni tidak punya throttle per-rute (Laravel 120/menit) — diputuskan saat implement; naikkan ke rate limiter tower bila deploy publik. -->

**Catatan implementasi PR #12**:
- `api/src/gateway.rs`: 3 endpoint + verifikasi tanda tangan SHA512 dengan perbandingan waktu-tetap; 401 selalu `{"message":"Tidak sah."}`.
- `tagihan::catat_pembayaran` diekstrak dari handler `POST /tagihan/{id}/pembayaran` supaya webhook memakai jalur uang yang sama (kunci baris, total beku K-20, `terima_pada_batal` K-19, audit dengan aktor NULL). Penutupan baris `transaksi_gateway` ikut commit di transaksi yang sama.
- `tagihan::terbitkan_massal` diekstrak dari handler massal; cron mengisi `hari_ini` sehingga siklus/tanggal terbit yang belum tiba dilewati (`sebab: belum_waktunya`), sedangkan penerbitan manual tetap boleh lebih awal.
- HTTP client: `reqwest` (rustls, tanpa default-tls). Env: `MIDTRANS_SERVER_KEY`, `MIDTRANS_IS_PRODUCTION`, `MIDTRANS_KEDALUWARSA_MENIT` (60), `CRON_SECRET`; `MIDTRANS_SNAP_URL` hanya untuk tes/lokal (mock Snap), bukan konfigurasi produksi.
- Kunci cron memakai `pg_try_advisory_lock(7331000001)`, bukan `cache_locks`: koneksi yang drop otomatis melepas kunci, jadi tidak ada kunci basi 600 detik setelah proses mati.
- Cron dengan kebijakan kosong / belum ada kontrak aktif menjawab 200 `dijalankan: true` dengan pesan gerbang di `keluaran` (Laravel akan menulis baris `gagal` per kontrak); jalur normal mengeluarkan teks `Periode … / terbit / dilewati / gagal` yang sama dengan perintah Artisan.
- `customer_details.email` tidak dikirim: `SQL_TAGIHAN` tidak memuat email penghuni dan Midtrans menjadikannya opsional; nama penyewa tetap dikirim.
- Tanggal denda di jalur daring memakai WIB (`hari_ini_wib`), bukan `tagihan::hari_ini` yang masih UTC.
- Tes memakai server Snap tiruan lewat `MIDTRANS_SNAP_URL`; tidak ada panggilan Midtrans sungguhan. `pembayaran` dan `tarif_sewa` append-only, jadi baris uji tidak dibersihkan (kontrak uji ditutup `selesai`).

## PR #14 (daftar, verifikasi, pembalik, rekap) — SUDAH diimplementasi


### Endpoint (6)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/pembayaran` | `peran:pemilik,pengelola` | `dari`+`sampai` wajib; `per_page` opsional (halaman) |
| 2 | `GET /api/pembayaran/penerima` | `peran:pemilik,pengelola` | Daftar user pemilik+pengelola order `name` |
| 3 | `GET /api/pembayaran/tunai-saya` | `peran:pemilik,pengelola` | Rekap tunai yang kuterima; default rentang bulan ini |
| 4 | `GET /api/rekap` | `peran:pemilik` (SAJA — REV-SEC-06) | Rekap pendapatan lengkap; rentang opsional |
| 5 | `POST /api/pembayaran/{id}/verifikasi` | `wewenang:verifikasi_pembayaran` | 201; catatan sendiri pengelola → 403; tabel append-only |
| 6 | `POST /api/pembayaran/{id}/pembalik` | `wewenang:verifikasi_pembayaran` | 201; baris negatif + status tagihan turun; tidak ada notifikasi |

Semua dalam auth + wajib_ganti_sandi. Catat: **pembayaran dicatat lewat endpoint bayar tagihan (PR #7 huni `tagihan.rs::bayar`) — PR ini hanya daftar/verifikasi/balik/rekap**.

### Request & validasi — pesan verbatim

#### index
- `dari` required `date_format:Y-m-d` — "dari wajib diisi." / "dari harus berformat Y-m-d." (`dari` TIDAK diterjemahkan — tidak ada di peta attributes)
- `sampai` required `date_format:Y-m-d` `after_or_equal:dari` — "sampai harus tanggal setelah atau sama dengan :date." (:date = nilai dari)
- `per_page` opsional; bila filled: integer min:1 max:200 — "per_page harus berupa bilangan bulat." / "per_page harus setidaknya 1." / "per_page tidak boleh lebih besar dari 200."
- Bentuk `message` 422: pesan pertama + " (and N more errors)" bila >1.

#### verifikasi (VerifikasiPembayaranRequest)
- `keputusan` required in:[terima,tolak] — "Keputusan verifikasi wajib dipilih." / "Keputusan verifikasi harus \"terima\" atau \"tolak\"."
- `catatan` nullable required_if:keputusan,tolak max:255 — "Penolakan harus menyebutkan alasannya." / "Catatan terlalu panjang (maksimal 255 karakter)."

#### pembalik
- `alasan` required string max:255 (inline) — "alasan wajib diisi." / "alasan tidak boleh lebih dari 255 karakter." (`alasan` ADA di peta attributes)

#### rekap/tunai-saya
- `dari`/`sampai` nullable date_format; default dari = awal bulan hari ini, sampai = hari ini.

### Bentuk respons

#### 1. index

```json
{
  "data": [/* PembayaranResource */],
  "meta": {"dari": "2026-11-01", "sampai": "2026-11-30", "metode": {"tunai": "Tunai", "transfer": "Transfer bank", "qris": "QRIS", "gateway": "Payment gateway"}}
}
```

`per_page` terisi → meta tambah `per_page`, `halaman`, `halaman_terakhir`, `total`. Query: `tanggal_pembayaran BETWEEN`, order `tanggal_pembayaran DESC, id DESC`; eager `verifikasi`, `pencatat`, `penerima`, `pembalik`, `tagihan.kontrak.penghuni`, `tagihan.kontrak.kamar`.

#### PembayaranResource — field-by-field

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

#### 2. penerima

```json
{"data": [{"id": 2, "nama": "Sari Pengelola", "peran": "pengelola"}]}
```

`users WHERE peran IN (pemilik, pengelola) ORDER BY name` — kolom id, name, peran.

#### 3. tunai-saya

```json
{
  "data": {"dari": "2026-11-01", "sampai": "2026-11-30", "jumlah": 500000, "transaksi": 1, "pembalik": {"jumlah": -500000, "transaksi": 1}, "catatan": "Uang tunai yang tercatat Anda terima pada rentang ini. Sistem belum mencatat setoran, jadi angka ini belum dikurangi setoran apa pun."},
  "meta": {"penerima_id": 2, "penerima_nama": "Sari Pengelola", "simulasi": false, "demo_mode": true}
}
```

#### 4. rekap (hanya pemilik)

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

#### 5. verifikasi — 201

```json
{"data": {"verifikasi": {"id": 1, "keputusan": "terima", "catatan": null, "diverifikasi_pada": "2026-12-01T00:00:00+07:00"}, "pembayaran": {/* PembayaranResource; tagihan TIDAK dimuat → penghuni_nama/kamar_nomor/tagihan_periode null, kunci sudah_dibalik HILANG */}}}
```

#### 6. pembalik — 201

```json
{"data": {"pembalik": {/* resource baris negatif */}, "pembayaran": {/* asal, sudah_dibalik: true */}, "status_tagihan": "belum_bayar"}}
```

#### Galat domain — verbatim

- 403 catatan sendiri: `{"message": "Anda tidak bisa memeriksa pembayaran yang Anda catat sendiri. Minta pemilik atau pengelola lain yang memeriksanya.", "kode": "verifikasi_catatan_sendiri"}` — hanya pengelola; pemilik dikecualikan.
- 422 VerifikasiDitolak (tolak + catatan whitespace-only): `{"message": "Penolakan pembayaran harus menyebutkan alasannya, supaya yang mencatatnya tahu apa yang perlu diperbaiki dan tidak mencatat ulang baris yang sama.", "errors": {"catatan": ["<pesan sama>"]}}`
- 422 pembalik (errors.alasan):
  - "Pembalikan pembayaran harus menyebutkan alasannya, supaya angka yang berkurang di rekap bisa dijelaskan."
  - "Baris ini adalah pembalik, bukan pembayaran. Pembalik tidak bisa dibalik lagi; catat pembayaran baru bila uangnya memang diterima."
  - "Pembayaran Rp 500.000 sudah dibalik sebelumnya. Satu pembayaran hanya bisa dibalik sekali." (number_format id)
- 404: `{"message":"Pembayaran tidak ditemukan."}` (konvensi 404 domain huni, menggantikan `No query results for model …`).

### Aturan domain

#### verifikasi
1. REV-FIN-03 dulu: pengelola + `dicatat_oleh == user id` → 403 kode `verifikasi_catatan_sendiri`.
2. catatan di-trim; kosong → null. `keputusan == "tolak" && catatan == null` → 422 VerifikasiDitolak.
3. tx: re-read pembayaran `FOR UPDATE`; `$sebelum = keputusan verifikasi terakhir`.
4. INSERT verifikasi (pembayaran_id, diverifikasi_oleh, keputusan, catatan) — tabel append-only; yang berlaku = baris TERAKHIR.
5. audit `pembayaran.verifikasi` (entitas pembayaran, entitas_id = pembayaran.id): nilai_lama `{verifikasi: sebelum|null}`, nilai_baru `{verifikasi: keputusan, catatan, jumlah: int, metode}`.
6. notifikasi `pembayaran.diverifikasi`: penerima = pengurus kecuali pelaku + pencatat (unique); judul "Pembayaran diterima" / "Pembayaran ditolak saat pemeriksaan"; pesan `"{pelaku} memeriksa pembayaran Rp {n}{ untuk tagihan {F Y}}: {diterima|ditolak}."`; tautan `/pemilik/rekap`; label_peristiwa "Pembayaran diperiksa"; kanal in_app.
7. TIDAK mengubah jumlah pembayaran / status tagihan.

#### balik
1. alasan trim; kosong → 422 pembalikTanpaAlasan.
2. tx: asal FOR UPDATE; adalahPembalik → 422; sudah ada pembalik (where pembalik_id = asal.id) → 422 sudahDibalik.
3. tagihan FOR UPDATE; simpan `sebelum` status + `dibayarSebelum` (SUM).
4. INSERT pembalik: tagihan_id asal, pembalik_id = asal.id, `jumlah = -asal.jumlah`, metode = asal.metode, sumber `dicatat_pemilik`, referensi = asal.referensi, dicatat_oleh = user, `diterima_oleh = asal.diterima_oleh` (disalin), `tanggal_pembayaran = hari ini` (WaktuSistem, BUKAN tanggal asal), catatan = alasan.
5. status baru: sebelum `dibatalkan` → tetap; `dibayarSesudah <= 0` → `belum_bayar`; else `sebagian`.
6. UPDATE tagihan: status; `total_final = null` kecuali status baru `lunas` (tidak mungkin dari pembalik — selalu dilepas).
7. audit `pembayaran.balik`, entitas_id = **id baris PEMBALIK**: nilai_lama `{pembayaran_id, jumlah: int, status_tagihan: sebelum, dibayar: dibayarSebelum}`, nilai_baru `{status_tagihan: sesudah, dibayar: dibayarSesudah, pembalik_id, jumlah: int, alasan}`.
8. TANPA notifikasi (audit saja).

#### rekap
- Satu agregat GROUP BY metode, sumber, diterima_oleh dengan COUNT FILTER + SUM (lihat notes L242-250).
- piutang: tagihan NOT IN (lunas, dibatalkan) + withSum total_dibayar + denda per PenghitungDenda.
- hunian: kontrak `tgl_masuk <= sampai AND (tgl_keluar IS NULL OR tgl_keluar >= dari)`; hari terisi overlap clamp inklusif.

### Kolom DB

- `pembayaran`: id; tagihan_id FK; pembalik_id FK nullable UNIQUE; jumlah decimal(14,0) + CHECK tanda (pembalik negatif, biasa positif); tanggal_pembayaran date; catatan nullable + CHECK `pembalik_ada_alasan`; metode nullable CHECK IN (tunai|transfer|qris|gateway) + CHECK `pembayaran_tunai_ada_pemegang`; sumber CHECK IN (dicatat_pemilik|gateway_webhook); referensi nullable; dicatat_oleh FK nullOnDelete; diterima_oleh FK; created_at. **Trigger append-only (tolak UPDATE/DELETE) + trigger tolak pembalik-bertingkat** — cek nama trigger di baseline.
- `verifikasi_pembayaran`: id; pembayaran_id FK; diverifikasi_oleh FK nullOnDelete; keputusan CHECK IN (terima|tolak); catatan nullable CHECK `tolak_beralasan`; created_at; trigger append-only; index (pembayaran_id, id).
- `log_audit`, `users`, `notifications` — baca/tulis biasa.

### Langkah

1. `api/src/pembayaran.rs` — 6 endpoint; pola tagihan.rs (galat_bidang, catat_entitas, tx + FOR UPDATE).
2. Notifikasi: pakai infrastruktur `notifications` insert yang dipakai domain lain huni (cek modul notifikasi huni yang sudah ada / PR notifikasi; bila belum ada, tulis helper insert baris notifications di sini dan PR notifikasi #15 melengkapinya).
3. Rekap: satu query agregat + dua query bantu (piutang, hunian).
4. `tests/pembayaran.rs` — verbatim: 403 catatan sendiri; 422 whitespace; pembalik bertingkat; status turun; rekap bentuk; index per_page.

**Catatan implementasi PR #14**:
- Notifikasi `pembayaran.diverifikasi` ditulis langsung ke tabel `notifications` (data in-app persis NotifikasiKos). Penyaringan preferensi kanal belum ada dan diserahkan ke PR #16; selama belum ada baris preferensi, bawaannya sama dengan menulis langsung.
- Respons verifikasi memuat `penghuni_nama`/`kamar_nomor`/`tagihan_periode` karena controller Laravel mengakses `$pembayaran->tagihan` untuk notifikasi, sehingga relasinya termuat sebelum resource dibuat (spesifikasi awal "tagihan TIDAK dimuat" tidak sesuai perilaku aktual).
- `POST /pembayaran/{id}/verifikasi` memakai urutan Laravel: 404 binding → 422 validasi FormRequest → 403 catatan sendiri.
- Tabel `pembayaran` append-only; tes memakai tanggal unik dan tidak membersihkan barisnya.

### Acceptance

- 6 endpoint bentuk respons persis (json! field-by-field vs notes).
- Verifikasi ulang menambah baris; keputusan terakhir menang; audit nilai_lama = keputusan sebelum.
- Pembalik: baris negatif + tanggal HARI INI (bukan tanggal asal), diterima_oleh disalin, total_final dilepas, status turun benar, audit entitas_id = pembalik.
- Rekap: per_metode 4 baris selalu; tunai_di_tangan "Tidak tercatat"/"Akun terhapus"; piutang tidak masuk total; hunian inklusif.
- Pesan 422/403/404 verbatim.
- CI hijau.

## PR #15 (tunggakan & ekspor CSV) — SUDAH diimplementasi


### Endpoint (4)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/tunggakan` | `peran:pemilik,pengelola` | 4 kelompok umur selalu lengkap; ringkasan; tanpa parameter |
| 2 | `GET /api/ekspor/rekap` | `peran:pemilik` SAJA | CSV dua bagian; dari/sampai opsional (default bulan ini) |
| 3 | `GET /api/ekspor/tunggakan` | `peran:pemilik,pengelola` | CSV 10 kolom; tanpa parameter |
| 4 | `GET /api/ekspor/pembayaran` | `peran:pemilik,pengelola` | CSV 13 kolom; dari/sampai WAJIB |

Semua dalam auth + wajib_ganti_sandi. Semua baca murni (tanpa tx/audit/notifikasi). Tanggal acuan hanya via header `X-Simulasi-Tanggal` (demo mode) — TIDAK via query string.

### Validasi — pesan verbatim

- ekspor/rekap: `dari`/`sampai` nullable date_format Y-m-d; `sampai.after_or_equal` — "sampai harus tanggal setelah atau sama dengan :date." (dari/sampai tampil apa adanya, tanpa terjemahan attributes)
- ekspor/pembayaran: `dari`/`sampai` **required** date_format — "dari wajib diisi." / "sampai wajib diisi." / format + after_or_equal seperti atas. Rentang wajib: ekspor yang memilih rentangnya sendiri adalah ekspor yang menipu.
- tunggakan + ekspor/tunggakan: tanpa parameter.

### Bentuk respons

#### 1. tunggakan

```json
{"data": {
  "tanggal_acuan": "2026-11-21",
  "simulasi": false,
  "demo_mode": true,
  "kelompok": [/* 4 kelompok, selalu lengkap, urutan tetap */],
  "ringkasan": {"jumlah": 1, "total_pokok": 1500000, "total_denda": 450000, "total": 1950000}
}}
```

Kelompok (kunci/label/keterangan verbatim):
1. `belum_jatuh_tempo` / "Belum jatuh tempo" / "Belum waktunya bayar"
2. `0_30` / "0-30 hari" / "Baru terlambat, cukup diingatkan"
3. `31_60` / "31-60 hari" / "Perlu ditagih langsung"
4. `lebih_60` / "Lebih dari 60 hari" / "Perlu keputusan: tegur atau akhiri kontrak"

Tiap kelompok: `{kunci, label, keterangan, jumlah, total_pokok, total_denda, total, tagihan: [...]}`. Tiap tagihan:
```json
{"id": 5, "penghuni": "Budi", "kamar": "A1", "periode": "2026-10-01", "jatuh_tempo": "2026-10-15", "pokok": 1500000, "denda": 450000, "total": 1950000, "hari_terlambat": 37, "hari_denda": 30, "status": "belum_bayar"}
```

- Tagihan dihitung: status NOT IN (lunas, dibatalkan) — filter di SQL; eager kontrak.kamar/penghuni + `withSum total_dibayar`; order `jatuh_tempo, id`.
- `denda` = PenghitungDenda huni (PR tagihan #7 — jangan disalin).
- Kelompok umur dari `hari_terlambat`: `< 0` → belum_jatuh_tempo; `<= 30` → 0_30; `<= 60` → 31_60; else lebih_60 (30 masih 0_30, 31 sudah 31_60).
- Denda dihitung TANPA baris pembayaran (jalur kalender REV-DFD-05).

#### 2–4. ekspor CSV

Headers:
```
Content-Type: text/csv; charset=UTF-8
Content-Disposition: attachment; filename="<nama>"
Cache-Control: no-store, max-age=0
```

Nama berkas: `rekap-{dari}-sampai-{sampai}.csv` / `tunggakan-{tanggal_acuan}.csv` / `pembayaran-{dari}-sampai-{sampai}.csv` (dari/sampai = rentang efektif setelah default).

Format byte (paritas):
- BOM UTF-8 `\xEF\xBB\xBF` di awal.
- Pemisah `;`, kutip `"`, escape `\`, baris `\n`.
- `sel()`: null → `''`; int → mentah; string numerik `^-?\d+(\.\d+)?$` → tanpa kutip; teks berawalan `=`,`+`,`-`,`@`,`\t`,`\r` → diawali `'` (netralisasi rumus Excel; angka negatif sah tidak dikutip).
- Uang selalu mentah (`1500000`), bukan "Rp 1.500.000".

#### ekspor/rekap — dua bagian

Bagian 1 (ringkasan, sel demi sel):
```
Rekap pendapatan
Dari;<dari>
Sampai;<sampai>
Total diterima (Rp);<int>
Jumlah transaksi;<int>
Ditarik kembali (Rp);<int negatif>
Denda belum dibayar - piutang, bukan pendapatan (Rp);<int>
<kosong>
Per metode;Jumlah (Rp);Transaksi
<Tunai|Transfer bank|QRIS|Payment gateway>;<jumlah>;<transaksi>   ×4, nol tetap
[Tanpa metode;<jumlah>;<transaksi>]  ← hanya bila transaksi > 0
<kosong>
[Uang tunai di tangan;Jumlah (Rp);Transaksi
<nama>;<jumlah>;<transaksi> …]  ← hanya bila tunai_di_tangan ≠ []
<kosong>
```

Bagian 2 — judul 12 kolom:
```
Tanggal;Penghuni;Kamar;Periode;Metode;Sumber;Jumlah (Rp);Diterima oleh;Dicatat oleh;Referensi;Ditarik kembali;Catatan
```
Per transaksi (order `tanggal_pembayaran, id` ASC — beda dari index yang DESC): tanggal Y-m-d; penghuni nama; kamar nomor; periode; metode label atau "Tanpa metode"; sumber mentah; jumlah int (negatif tetap); penerima nama; pencatat nama; referensi; pembalik "ya"/"tidak"; catatan.

#### ekspor/tunggakan — judul 10 kolom baris PERTAMA (tanpa blok ringkasan)

```
Kelompok;Penghuni;Kamar;Periode;Jatuh tempo;Pokok (Rp);Denda (Rp);Total (Rp);Hari terlambat;Status
```
Per tagihan per kelompok (urutan kelompok tetap): label kelompok; penghuni; kamar; periode; jatuh_tempo; pokok; denda; total; hari_terlambat; status.

#### ekspor/pembayaran — judul 13 kolom

```
Tanggal;Penghuni;Kamar;Periode;Metode;Sumber;Jumlah (Rp);Diterima oleh;Dicatat oleh;Pemeriksaan;Ditarik kembali;Referensi;Catatan
```
Seperti rekap bagian 2 + kolom ke-10 `Pemeriksaan` = keputusan verifikasi terakhir ("terima"/"tolak") atau "belum diperiksa".

### Aturan domain

1. `DaftarTunggakan::susun()` dipakai bersama layar + ekspor (satu instance logika, bukan salinan).
2. Ekspor rekap: `RekapPendapatan::susun` (logika sama dengan GET /api/rekap PR #14) + query transaksi rentang.
3. Ekspor pembayaran: eager `verifikasi` (keputusan terakhir per pembayaran) + `pembalik`.
4. Semua angka int; nama null → `''` (CSV).

### Edge case

- Hari terlambat 30 → 0_30; 31 → 31_60; 61 → lebih_60; negatif → belum_jatuh_tempo.
- Pengelola ekspor/rekap → 403; penghuni semua ekspor + tunggakan → 403.
- Ekspor rekap tanpa param → nama berkas memakai rentang efektif.
- Nama penghuni `=HYPERLINK(...)` → `'` di depan di CSV.
- "Tanpa metode" hanya bila ada; "Uang tunai di tangan" hanya bila ada tunai.
- Ekspor tunggakan/pembayaran: baris pertama WAJIB judul kolom (tanpa blok ringkasan).

### Langkah

1. `api/src/tunggakan.rs` — endpoint tunggakan + `ekspor` modul CSV (EksporCsv: BOM + `;` + fputcsv-parity + sel() escaping). Gunakan `csv` crate? TIDAK — paritas byte fputcsv PHP (escape `\`, kutip `"`) lebih mudah ditulis manual; tulis writer kecil di modul.
2. Kelompok umur + PenghitungDenda dari tagihan.rs (sudah ada).
3. Rute: `/api/tunggakan` (pemilik,pengelola), `/api/ekspor/*` (rekap pemilik; tunggakan/pembayaran pemilik,pengelola).
4. `tests/tunggakan_ekspor.rs` — bentuk 4 kelompok; batas 30/31/61; paritas byte CSV (bandingkan string persis); formula-injection escaping; 403 pengelola rekap.

**Catatan implementasi PR #15**:
- `api/src/tunggakan.rs` memuat endpoint tunggakan + keempat handler ekspor + penulis CSV kecil (BOM, `;`, `\n`, kutip ganda, escape `\`, netralisasi `=+ -@\t\r`). Tidak memakai crate `csv`: paritas byte fputcsv PHP lebih mudah ditulis langsung dan diuji sebagai string literal.
- `susun_rekap` dari `pembayaran.rs` dipakai ulang untuk ekspor rekap; `hitung_denda_tagihan` dipakai ulang untuk tunggakan.
- `DaftarTunggakan::susun`, `PembayaranResource`, dan `RekapPendapatan` tidak disalin: logikanya satu sumber di modul yang sudah ada.

### Acceptance

- Tunggakan: 4 kelompok selalu lengkap + ringkasan; denda = PenghitungDenda sama dengan PR #7.
- CSV: BOM + `;` + byte-identik dengan contoh (tulis expected string literal di test).
- Kolom Pemeriksaan "belum diperiksa" bila tanpa verifikasi.
- Nama berkas persis pola di atas.
- Pesan 422 verbatim; 403 peran verbatim.
- CI hijau.

