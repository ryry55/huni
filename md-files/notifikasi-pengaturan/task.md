# PR #16 — Kotak masuk notifikasi & pengaturan kanal (T25)

Status: **SUDAH diimplementasi** (`api/src/notifikasi.rs`, tes `api/tests/notifikasi.rs`).

## Endpoint (5)

| # | Endpoint | Middleware | Catatan |
|---|----------|------------|---------|
| 1 | `GET /api/notifikasi` | auth SAJA (di LUAR wajib_ganti_sandi) | Semua peran; `saja_belum_dibaca` + `batas` (default 30, max 100); meta belum_dibaca |
| 2 | `POST /api/notifikasi/baca-semua` | auth saja | UPDATE massal; respons `ditandai` jumlah baris |
| 3 | `POST /api/notifikasi/{uuid}/baca` | auth saja | Idempoten; milik akun lain → 404 |
| 4 | `GET /api/pengaturan-notifikasi` | auth saja | Matriks efektif 9×2 + meta lengkap |
| 5 | `PUT /api/pengaturan-notifikasi` | auth saja | Delete-then-insert per peristiwa yang dikirim; in_app dipaksa true |

Semua di dalam auth TANPA `wajib_ganti_sandi` (kotak masuk harus terbaca saat akun ditahan — pesannya bisa menjelaskan penahanan). Tidak ada peran/wewenang: semua peran.

## Validasi — pesan verbatim

### GET /notifikasi
- `saja_belum_dibaca`: nullable boolean — "saja_belum_dibaca harus bernilai benar atau salah."
- `batas`: nullable integer min:1 max:100 — "batas harus berupa bilangan bulat." / "batas harus setidaknya 1." / "batas tidak boleh lebih dari 100."
- Bentuk 422: `{message: "<pesan pertama>", errors: {batas: [...]}}`.

### PUT /pengaturan-notifikasi (SimpanPengaturanNotifikasiRequest)
- `matriks` required array — "Matriks pengaturan wajib dikirim." / "Matriks pengaturan harus berupa objek."
- `matriks.*` array — "Setiap peristiwa harus berisi pasangan kanal dan nilai."
- `matriks.*.*` boolean — "Nilai kanal harus benar atau salah."
- after(): peristiwa tak dikenal — "Peristiwa \"{peristiwa}\" tidak dikenal."; kanal tak dikenal — "Kanal \"{nama}\" pada peristiwa \"{peristiwa}\" tidak dikenal." (key error `matriks`)

## Bentuk respons

### 1. index

```json
{"data": [{
  "id": "9f3c2a1e-4b0d-4c1a-9e2f-000000000000",
  "peristiwa": "tagihan.terbit",
  "label_peristiwa": "Tagihan baru terbit",
  "judul": "Tagihan baru terbit",
  "pesan": "Tagihan kamar A-2 Rp1.500.000. Jatuh tempo 2026-11-10.",
  "tautan": "/penghuni",
  "dibaca_pada": null,
  "dibuat_pada": "2026-11-01T00:05:00+08:00"
}], "meta": {"belum_dibaca": 2}}
```

- 8 field; `dibaca_pada`/`dibuat_pada` ISO8601 +07:00 (Asia/Jakarta).
- Urutan `created_at DESC`; `saja_belum_dibaca=1` → tambah `read_at IS NULL`.
- `meta.belum_dibaca` = COUNT seluruh belum-dibaca akun (tidak terpengaruh batas/filter).

### 2. baca-semua — 200
```json
{"data": {"ditandai": 5}}
```
Satu UPDATE massal; 0 bila tidak ada → tetap 200.

### 3. baca — 200
```json
{"data": {"pesan": "Ditandai terbaca."}}
```
Idempoten (read_at sudah terisi → tetap 200). Milik akun lain → 404 `{"message":"No query results for model [App\\Notifications\\DatabaseNotification] <uuid>"}` (bukan 403).

### 4. show

```json
{"data": {"matriks": {"usulan.diajukan": {"in_app": true, "email": true}, "…": "9 peristiwa × 2 kanal"}}, "meta": {"peristiwa": ["usulan.diajukan","usulan.diputuskan","tarif.diubah","kebijakan.diubah","komponen.diubah","tagihan.massal","tagihan.terbit","pembayaran.dicatat","pembayaran.diverifikasi"], "label_peristiwa": {"usulan.diajukan": "Usulan perubahan diajukan", "usulan.diputuskan": "Usulan diputuskan", "tarif.diubah": "Tarif sewa diubah", "kebijakan.diubah": "Kebijakan kos diubah", "komponen.diubah": "Komponen biaya diubah", "tagihan.massal": "Tagihan sebulan diterbitkan", "tagihan.terbit": "Tagihan baru terbit", "pembayaran.dicatat": "Pembayaran dicatat", "pembayaran.diverifikasi": "Pembayaran diperiksa"}, "kanal": ["in_app","email"], "label_kanal": {"in_app": "Dalam aplikasi", "email": "Email"}, "kanal_wajib": ["in_app"]}}
```

Matriks = nilai efektif: baris `pengaturan_notifikasi` bila ada → bool aktif; selain itu → kanal ∈ bawaan. Bawaan: in_app+email untuk 7 peristiwa pertama (usulan.diajukan, usulan.diputuskan, tarif.diubah, kebijakan.diubah, komponen.diubah, tagihan.massal, tagihan.terbit); hanya in_app untuk pembayaran.dicatat & pembayaran.diverifikasi. Urutan mengikuti konstanta SEMUA.

### 5. update — 200
```json
{"data": {"matriks": "/* efektif penuh */"}, "meta": {"pesan": "Pengaturan notifikasi disimpan."}}
```

## Aturan domain

### update (simpan matriks)
1. tx: DELETE `pengaturan_notifikasi` milik user HANYA `peristiwa IN (keys matriks)` — peristiwa yang tidak disebut tidak disentuh (dua penyimpanan bersamaan tidak saling menimpa).
2. Normalisasi: hanya peristiwa+kanal yang dikirim, nilai bool. Kanal tidak disebut pada peristiwa yang dikirim = "pakai bawaan".
3. `in_app` → paksa `true` (kanal wajib tidak pernah false).
4. Nilai === bawaan → tidak ditulis (tabel hanya menyimpan penyimpangan).
5. INSERT massal baris `{user_id, peristiwa, kanal, aktif}` bila ada.
6. Tidak ada audit untuk perubahan pengaturan (race tertutup unique + delete-then-insert dalam tx).

### penciptaan notifikasi (dipakai modul lain — PR #14, dll.)
1. INSERT `notifications` DALAM tx perubahan: `type` 'App\Notifications\NotifikasiKos', `data` `{peristiwa, label_peristiwa, judul, pesan, tautan}`, `read_at` null.
2. Penerima in-app: `PengaturanKanal::aktif(user, peristiwa, 'in_app')` (fallback bawaan).
3. Email SETELAH tx; gagal email → log warning + audit `email.gagal` (entitas `email`, nilai_baru `{peristiwa, penerima, sebab}`) — bukan galat permintaan.
4. Penerima: pelaku dikecualikan; pengurus = pemilik+pengelola; penghuni hanya peristiwa menyangkut dirinya; `pembayaran.diverifikasi` + pencatat (≠ pemeriksa, unique id).
5. `tagihan.terbit`/`pembayaran.dicatat` → DUA notifikasi terpisah (pengurus tautan `/pemilik/...`, penghuni `/penghuni`).

## Edge case

- `batas` 0/101/"abc" → 422 verbatim.
- truthy Laravel: "1"/"true"/"on"/1/true aktif; "0"/"false" tidak.
- PUT `in_app: false` → 200 (dipaksa true; bila hasil = bawaan, tanpa baris).
- `notifications.id` UUID string — jangan parse integer.
- Akun wajib_ganti_sandi tetap bisa semua endpoint modul ini.
- Offset +07:00 (bukan Z) — catatan: notes menyebut +08:00 dari contoh tes Laravel; zona aplikasi `Asia/Jakarta` → +07:00. (Konfirmasi: huni sudah konsisten memakai +07:00.)
- Tidak ada endpoint kirim notifikasi — hanya dibuat peristiwa domain.

## Kolom DB

- `notifications`: id uuid PK; type; notifiable_type + notifiable_id (morph `users`); data JSON; read_at; created_at; updated_at.
- `pengaturan_notifikasi`: id; user_id FK cascade; peristiwa (CHECK 9 nilai); kanal (CHECK in_app|email); aktif bool; UNIQUE (user_id, peristiwa, kanal).
- `log_audit` (email gagal saja).

## Langkah

1. `api/src/notifikasi.rs` — 5 endpoint.
2. Helper penciptaan notifikasi (insert notifications + filter penerima + pengaturan kanal) — dipakai PR #14 verifikasi; letakkan `pub(crate)` di modul ini agar modul lain memanggil.
3. Rute di `lib.rs`: auth saja (DI LUAR gate wajib_ganti_sandi — cek struktur router huni; gate saat ini middleware per-rute, jadi cukup jangan pasang gate).
4. `tests/notifikasi.rs` — 5 endpoint bentuk; 422 verbatim; matriks efektif bawaan; in_app dipaksa; 404 uuid milik lain; baca-semua ditandai.

## Acceptance

- 5 endpoint bentuk persis (json! field-by-field vs notes).
- Matriks show: 9 peristiwa urutan SEMUA; bawaan email false untuk 2 peristiwa pembayaran.
- PUT hanya menulis penyimpangan; in_app tidak pernah false tersimpan.
- 404 notification: pesan ModelNotFound verbatim dengan uuid.
- `meta.belum_dibaca` global (bukan halaman).
- CI hijau.

**Catatan implementasi PR #16**:
- `api/src/notifikasi.rs` memuat 5 handler + `kirim_in_app`/`kanal_aktif` untuk modul lain. `pembayaran::verifikasi` sekarang memanggil helper itu, sehingga preferensi `in_app` benar-benar menyaring penerima (bukan hanya tabel pengaturan).
- Rute modul ini memakai `PenggunaAuth` (auth tanpa gerbang `wajib_ganti_sandi`) supaya kotak masuk bisa dibaca saat akun ditahan — padanan Laravel yang mendaftarkannya di luar middleware WGS.
- `saja_belum_dibaca` menerima `1/true/on/yes` dan `0/false/off/no` (task menyebut truthy Laravel); nilai lain 422.
- Email belum dikirim: SMTP masih ditunda (D9). Preferensi `email` disimpan dan matriks efektif sudah benar; saat transport email ditambahkan, `kirim_in_app` tinggal diikuti pengiriman setelah commit.
