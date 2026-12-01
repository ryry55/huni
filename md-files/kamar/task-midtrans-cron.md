# PR #12 — Pembayaran daring Midtrans + pemicu cron (T22, T31)

## Endpoint (3)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `POST /api/tagihan/{id}/bayar-daring` | `peran:penghuni` (grup L182, dalam auth) | Isolasi R-07: tagihan orang lain → 404; membuat tautan Snap; status 201/200 |
| 2 | `POST /api/webhook/midtrans` | TANPA auth — dijaga `signature_key` SHA512 + `hash_equals`; throttle 120/menit | Semua hasil → 200 `{message, keadaan}`; tanda tangan salah → 401 "Tidak sah." |
| 3 | `GET /api/cron/tagihan` | TANPA auth — dijaga Bearer `CRON_SECRET` (`hash_equals`) | CRON_SECRET kosong → 503; rahasia salah → 401; sudah berjalan → 409 |

Bayar-daring ada di grup `peran:penghuni` (routes/api.php L182): hanya penghuni yang boleh memulai. `pastikanMilikSendiri` (penghuni pun) menolak tagihan milik penghuni lain dengan 404 — tagihan dibaca lewat `kontrak.penghuni_id`, bukan kolom tagihan.

## Bentuk respons

### mulai (bayar-daring)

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

### webhook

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

### cron tagihan

```json
{"data": {"dijalankan": true, "keluaran": "<output perintah terbitkan>"}}
```

- Rahasia kosong: 503 `{message: "Endpoint cron belum dikonfigurasi. Setel CRON_SECRET."}`
- Salah: 401 `{message: "Tidak berwenang."}`
- Terkunci (Cache::lock `penerbitan-tagihan-harian`, 600s): 409 `{"data":{"dijalankan": false, "keluaran": "Penerbitan lain sedang berjalan."}}`

## Bentuk domain

### mulai (PembayaranGateway::mulai)
1. `siap()` serverKey kosong → 503.
2. tagihan `dibatalkan` → PembayaranDitolak::dibatalkan(); `lunas` → sudahLunas(totalDibayar()).
3. Transaksi menunggu yang ada → dipakai ulang bila `redirect_url` tidak null (`baru: false`); bila null (sisa kegagalan parsial) → baris dihapus, lanjut buat baru.
4. Nominal diminta = `penghitung->hitung(tagihan)->total() - totalDibayar()` → dibekukan: `jumlah` (sisa) + `total_beku` (total saat tautan dibuat; K-20: bayar nominal penuh = lunas, denda berjalan setelah tautan dimaafkan).
5. `jumlah <= 0` → sudahLunas.
6. order_id = `KOS-{tagihan_id}-{YmdHis WIB}`.
7. INSERT transaksi (menunggu) → panggil Snap → simpan token+redirect_url; gagal → DELETE baris (temuan #1: kegagalan gateway tidak boleh mengunci penghuni).
8. Keterangan item: `"Sewa kamar {nomor kamar|'kos'} - {F Y Indonesia}"` (locale id; bulan nama Indonesia), max 50 char di `name` item.
9. kedaluwarsa_pada = sekarang + `kedaluwarsa_menit` (default 60).

### tanganiNotifikasi
1. order_id+status_code+gross_amount → SHA512 dengan server_key → `hash_equals` terhadap `signature_key`. Gagal → TandaTanganTidakSah → 401.
2. TransaksiGateway by order_id → null → diabaikan "order_id tidak dikenal".
3. `statusBerartiDibayar` (settlement; capture hanya bila fraud_status null/accept) → catatDibayar.
4. `statusBerartiGagal` (expire/cancel/deny/failure): transaksi sudah `dibayar`/`dibatalkan` → diabaikan; selain itu UPDATE status kedaluwarsa (expire) / gagal + transaction_id/status/fraud.
5. pending/lainnya → UPDATE transaction_id/status/fraud saja.
6. catatDibayar: idempoten (status sudah dibayar → diabaikan); nominal harus sama persis `diminta == round(gross_amount)` → tidak → diabaikan "nominal tidak cocok"; tx DB: PencatatPembayaran::catat(metode gateway, diterima_oleh null, referensi order_id, catatan "Pembayaran daring (Midtrans)", sumber gateway webhook, total_beku, terimaPadaBatal true) + UPDATE transaksi dibayar + dibayar_pada.
7. PembayaranDitolak saat catat (tagihan lunas lewat jalur lain) → transaksi tetap `dibayar`, hasil perlu_tindakan.
8. unique violation 23505 → diabaikan "notifikasi ganda (kalah balapan)".
9. statusSebelum dibatalkan → perlu_tindakan (uang dikembalikan di luar aplikasi).

### cron (PenerbitanHarian::jalankan)
- `now('Asia/Jakarta')` → periode & hari-ini; Cache::lock `penerbitan-tagihan-harian` 600 detik; jalankan terbitkan massal (idempoten); keluaran = output perintah trim.

## Kolom DB (transaksi_gateway)

id bigint PK; tagihan_id bigint NOT NULL FK tagihan RESTRICT; order_id varchar(64) NOT NULL UNIQUE; jumlah numeric(14,0) NOT NULL; status varchar(20) NOT NULL DEFAULT 'menunggu' + CHECK (menunggu|dibayar|gagal|kedaluwarsa|dibatalkan); redirect_url text NULL; token varchar(128) NULL; transaction_id varchar(64) NULL; transaction_status varchar(32) NULL; fraud_status varchar(32) NULL; kedaluwarsa_pada timestamp(0) NULL; dibayar_pada timestamp(0) NULL; total_beku numeric(14,0) NULL; created_at/updated_at.

Index: UNIQUE (order_id); **UNIQUE partial `(tagihan_id) WHERE status = 'menunggu'`** (`transaksi_gateway_satu_menunggu_per_tagihan`) — satu tagihan satu transaksi menunggu; (tagihan_id, status); (status).

## Langkah

1. `api/src/gateway.rs` — 3 endpoint + verifikasi tanda tangan SHA512 (`sha2` crate — sudah dipakai? cek Cargo.toml).
2. Rute: webhook + cron di LUAR auth (throttle tidak ada di huni — catat sebagai perbedaan; huni tidak punya rate limiter per rute; catat shortcut).
3. `mulai` memanggil logika tagihan huni yang sudah ada (penghitung denda, totalDibayar).
4. HTTP client ke Midtrans: `reqwest` (cek Cargo.toml huni) Basic Auth server_key, timeout 20s.
5. PencatatPembayaran huni = `tagihan.rs::bayar` yang sudah ada — panggil jalur sama.
6. Cron memakai fungsi terbitkan massal dari tagihan.rs (terbitkan periode hari ini WIB).
7. Kunci cron: tabel cache_locks yang sudah ada di baseline (kolom key) — atau sederhana: `INSERT … ON CONFLICT DO NOTHING` + umur 600s; shortcut: tanpa cache Laravel, pakai advisory lock PostgreSQL `pg_try_advisory_lock`.
8. `tests/gateway.rs` — tanda tangan sah/tidak; nominal cocok/tidak; idempoten; order tak dikenal; cron secret kosong/salah; terkunci.

## Acceptance

- Tanda tangan salah → 401 "Tidak sah." tanpa detail; benar → 200 selalu (kecuali 500).
- Notifikasi settlement dengan nominal sama → pembayaran tercatat, tagihan lunas bila total_beku tercapai; notifikasi sama kedua kali → diabaikan "transaksi sudah dibayar sebelumnya".
- Nominal beda satu rupiah pun → diabaikan "nominal tidak cocok".
- `mulai` dua kali → transaksi sama dipakai ulang, `baru: false` 200.
- CRON_SECRET kosong → 503; salah → 401; dua pemanggilan bersamaan → yang kedua 409.
- Pesan-pesan verbatim sesuai daftar di atas.
- CI hijau.

<!-- shortcut: huni tidak punya throttle per-rute (Laravel 120/menit) — diputuskan saat implement; naikkan ke rate limiter tower bila deploy publik. -->
