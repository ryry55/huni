# PR — Perbaikan audit ulang (4 Des 2026, setelah PR #20)

Laporan audit pendahulu (dieksekusi penuh lewat PR #20): `md-files/audit-perbaikan/laporan-audit.md`.
Status: **diimplementasi** di branch `perbaikan/audit-2` (4 Des 2026). Catatan
eksekusi & penyimpangan dari spesifikasi ada di bagian akhir dokumen. Dokumen ini spesifikasi lengkap bagi siapa pun
(manusia/agen) yang mengeksekusinya. Audit ulang dilakukan report-only dengan
membaca ulang seluruh kode; 20 temuan di bawah sudah di-spot-check manual di
repo (semua nomor baris diverifikasi terhadap `main` = `358f9e2`, tree bersih).
**Audit ketiga** (4 Des 2026, setelah `c1901ff`; report-only) menambah 4
temuan baru K1–K4 — spesifikasi lengkapnya di bagian "Audit ketiga" di
akhir dokumen.

**Cara membaca tiap temuan:** setiap item punya (a) lokasi file+baris,
(b) kode saat ini, (c) skenario gagal yang konkret, (d) perbaikan terkecil.
Jangan "berimprovisasi" melampaui (d) — perbaikan lebih besar dari yang
diminta justru berisiko. Kalau realita kode sudah berbeda dari (b), baca dulu
konteksnya; jangan asal tempel.

## Aturan tetap (berlaku untuk SEMUA perbaikan)

1. **Paritas verbatim Laravel.** Bentuk respons dan pesan validasi tidak
   boleh berubah kecuali temuan secara eksplisit menyuruh mengubahnya
   (mis. #10 menambah 422 yang Laravel punya). Pesan baru harus mengikuti
   gaya kalimat yang sudah dipakai modulnya.
2. **Jangan ubah tes agar aplikasi lolos** ("petunjuk-cocok"). KeGagalan E2E
   ditriase: salah aplikasi → perbaiki aplikasi; salah tes → hanya boleh
   diubah kalau tesnya memang keliru secara spesifikasi.
3. **Gate sebelum selesai:** `cargo fmt --check`, `cargo clippy --D warnings`,
   seluruh tes API + tes web hijau. Tes API perlu
   `DATABASE_URL=postgres://huni:huni@localhost:5433/huni_test` + `APP_KEY`.
4. Commit author: `ryry555 <ryry555@users.noreply.github.com>`.
5. **PERINGATAN ZONA WAKTU (#5):** JANGAN menyetel `TimeZone=Asia/Jakarta`
   di pool sqlx. `iso()` di `tagihan.rs:357` menambah +7 ke kolom
   timestamptz; mengubah TZ sesi akan menggeser ganda
   `dibatalkan_pada`/`denda_dimaafkan_pada`. Perbaikan yang aman hanya
   `now() AT TIME ZONE 'Asia/Jakarta'` pada insert ke kolom naive.

## Struktur PR yang disarankan

- **Batch 1 (satu PR):** temuan #1–#9 — semua jalur uang + gate deploy.
  Wajib disertai tes regresi untuk #1 dan #2 (lihat bagian Tes).
- **Batch 2 (satu PR):** #10–#20 termasuk perapian tes.

---

## Batch 1 — jalur uang & gate deploy

### #1 `batal` masih balapan uang (SUM di dalam SELECT yang mengunci)

- Lokasi: `api/src/tagihan.rs:1924-1927`
- Kode:
  ```rust
  let terkunci: Option<(String, i64)> = sqlx::query_as(
      "SELECT t.status, COALESCE((SELECT SUM(jumlah) FROM pembayaran pm WHERE pm.tagihan_id = t.id), 0)::bigint \
       FROM tagihan t WHERE t.id = $1 FOR UPDATE OF t",
  )
  ```
- Salah karena: di READ COMMITTED, subquery SUM memakai snapshot statement
  yang diambil SEBELUM `FOR UPDATE` menunggu lock. Kalau pembayaran lain
  komit saat `batal` menunggu lock, `batal` re-evaluasi baris tagihan tapi
  SUM masih snapshot lama (= 0) → penjaga `dibayar != 0` di baris 1946
  lolos → tagihan `dibatalkan` padahal ada Rp 500.000 di dalamnya.
  Ini persis kelas bug yang sudah diperbaiki di `catat_pembayaran`
  (komentar di `tagihan.rs:1528-1530` menjelaskannya).
- Perbaikan: setelah lock didapat, baca ulang SUM di **statement terpisah**
  di dalam tx yang sama — salin pola `tagihan.rs:1532-1537`:
  ```rust
  // setelah fetch_optional FOR UPDATE yang sekarang mengembalikan hanya status:
  let dibayar: i64 = sqlx::query_scalar(
      "SELECT COALESCE(SUM(jumlah), 0)::bigint FROM pembayaran WHERE tagihan_id = $1",
  )
  .bind(id)
  .fetch_one(&mut *tx)
  .await
  .map_err(galat_server)?;
  ```
  (SELECT locking boleh tetap mengembalikan status; yang penting SUM tidak
  lagi berada di statement yang sama dengan `FOR UPDATE`.)
- Tes regresi (WAJIB): lihat bagian Tes di bawah.

### #2 Webhook Midtrans menelan galat DB → balas 200 "diabaikan"

- Lokasi: `api/src/gateway.rs:390-392`
- Kode: `.fetch_optional(&state.db).await.ok().flatten()` pada pencarian
  tagihan berdasarkan `order_id`.
- Salah karena: DB sempat tumbang saat notifikasi settlement datang →
  `Err` diubah `.ok()` jadi `None` → handler membalas
  `diabaikan("order_id tidak dikenal")` dengan **HTTP 200** → Midtrans
  berhenti mencoba ulang → uang sudah terpotong tapi tagihan tetap belum
  lunas dan tidak ada jejak. Uang bisa hilang diam-diam.
- Perbaikan (satu baris):
  `.await.map_err(|_| galat_server_value())?` — atau bentuk `galat_server`
  yang dipakai modul gateway — pastikan Err → HTTP 500 supaya Midtrans
  retry. JANGAN mengubah jalur `None` (order memang tak dikenal → 200
  "diabaikan" tetap benar).

### #3 Usulan kedaluwarsa tetap bisa disetujui

- Lokasi: `api/src/usulan.rs:191` (cek hanya `u.3 != "menunggu"`), query
  FOR UPDATE di `usulan.rs:172-178`.
- Salah karena: kedaluwarsa (batas 7 hari, `HARI_KEDALUWARSA` baris 19)
  hanya dipakai sebagai filter daftar (`usulan.rs:47-51`), tidak dicek saat
  `putuskan`. Usulan tarif 8 hari tua → pemilik klik Setujui → tetap
  diterapkan dan menulis `tarif_sewja`. Komentar modul (baris 160-161)
  menjanjikan kedaluwarsa ditolak saat keputusan.
- Perbaikan: di dalam tx, setelah cek status, tambahkan:
  baca `kedaluwarsa_pada` (sudah ada di SELECT), bandingkan dengan `now()`;
  lewat → 409 dengan pesan gaya modul ini, mis.
  `"Usulan ini sudah kedaluwarsa (lewat 7 hari). Minta pengelola mengajukan ulang."`
  Sesuaikan kalimat dengan gaya pesan 409 yang sudah ada (lihat pesan
  "Usulan ini sudah diputuskan." baris 194). Kedaluwarsa dibanding `now()`
  di sisi DB (bandingkan `u.kedaluwarsa_pada < now()` di query atau parse
  teksnya — pilih yang paling sedikit kode).

### #4 Layar kebijakan menampilkan kebijakan yang BEDA dengan yang diterapkan tagihan

- Lokasi: `api/src/tarif.rs:174-186` (`berlaku_rows`).
- Salah karena: `DISTINCT ON (k.tipe)` dengan `ORDER BY k.tipe,
  k.berlaku_dari DESC, k.id DESC` membuat baris **terbaru menang, kamar-khusus
  tidak diutamakan**. Sementara tagihan (`tagihan.rs:577`) mengurutkan
  `kamar_id IS NULL ASC` — khusus menang dulu. Akibatnya:
  denda global (persen, efektif Nov) + denda kamar 5 (nominal, efektif Okt)
  → `GET /api/kebijakan?kamar_id=5` menampilkan persen, tagihan menerapkan
  nominal. Layar dan tagihan tidak sinkron.
- Perbaikan: tambahkan `k.kamar_id IS NULL ASC` sebagai kunci ORDER BY
  pertama (sebelum `k.berlaku_dari DESC`):
  ```sql
  ORDER BY k.tipe, k.kamar_id IS NULL ASC, k.berlaku_dari DESC, k.id DESC
  ```
  Setelah itu logika `khusus.or(baris)` di `tarif.rs:190-192` menjadi
  redundan — boleh disederhanakan menjadi `find(|r| r.2 == tipe)`, tapi
  HATI-HATI: cabang `khusus` juga dipakai untuk `meta.kurang`. Verifikasi
  dulu `meta.kurang` (`tarif.rs:199-201`): gerbang penerbitan
  (`tagihan.rs` / `terbitkan_massal`) hanya menuntut tipe global; kalau
  `kurang` ikut menghitung baris khusus sebagai "memenuhi", layar bilang
  "lengkap" padahal penerbitan menolak. Pastikan `kurang`/`lengkap`
  memakai kriteria yang sama dengan gerbang penerbitan (tiga tipe global:
  satuan_sewa, jatuh_tempo, denda).

### #5 Stempel waktu 7 jam melenceng bila TZ sesi Postgres bukan Asia/Jakarta

- Lokasi: insert `now()` ke kolom `timestamp without time zone`:
  - `api/src/tagihan.rs:863` (`terbit_pada`/`created_at`, VALUES `..., now(), 0, now(), now()`)
  - `api/src/tagihan.rs:1475` (`pembayaran.created_at`, VALUES `..., $9, now()`)
  - `api/src/pembayaran.rs:609` (`verifikasi.created_at`)
- Salah karena: Laravel menulis jam WIB (app TZ Asia/Jakarta) ke kolom naive;
  Rust menulis `now()` = jam sesi DB (UTC di Postgres default), lalu lapisan
  respons menstempel `+07:00` (`tagihan.rs:345-361` `iso()`,
  `pembayaran.rs:62-65`, `tagihan.rs:482-484`). Hasil: verifikasi jam 10:00
  WIB tersimpan 03:00 → respons `"T03:00:00+07:00"` (7 jam terlalu dini).
  Gateway sudah benar (`wib_now()`); tiga titik ini belum.
- **PERINGATAN (ulang):** JANGAN setel `TimeZone=Asia/Jakarta` di pool
  (`lib.rs:70-76`) atau `PGTZ`. `iso()` menambah +7 ke kolom timestamptz
  (`tagihan.rs:357`) — benar hanya bila TZ sesi = UTC; mengubah TZ akan
  menggeser ganda `dibatalkan_pada`/`denda_dimaafkan_pada` (kolom
  timestamptz yang di-update `now()` di `tagihan.rs:1958/2045` — biarkan
  `now()` untuk kolom timestamptz, itu memang zona-agnostik).
- Perbaikan: pada TIGA insert ke kolom naive itu saja, ganti
  `now()` → `now() AT TIME ZONE 'Asia/Jakarta'`. Jangan sentuh `now()` di
  UPDATE timestamptz (`tagihan.rs:887,1498,1638,1647,1958,2045`), di
  `pengguna.rs:59` (token expiry — kedua sisi pakai `now()`, aman), atau di
  gateway (sudah pakai `wib_now()`).

### #6 Email kapital-vs-kecil: lupa sandi gagal diam + duplikat 500

- Lokasi (exact-match, harus jadi `lower(email) = $1`):
  - `api/src/akun.rs:131` — `SELECT id, email_verified_at IS NULL FROM users WHERE email = $1` (lupa sandi)
  - `api/src/penghuni.rs:166` — pre-check duplikat
  - `api/src/pengelola.rs:169` — pre-check duplikat
- Salah karena: login memakai `lower(email) = $1` (case-insensitive),
  tiga pencarian ini exact-match terhadap input yang sudah di-lowercase.
  Akun tersimpan `Ali@x.com` → login sukses, "lupa sandi" balas 200 tapi
  token tak pernah ditulis (terkunci selamanya). Buat penghuni `ALI@x.com`
  saat `ali@x.com` sudah ada → pre-check lolos, constraint
  `users_email_unique` kena → 500, bukan 422 "Email sudah dipakai".
- Perbaikan: `WHERE lower(email) = $1` di tiga titik. Kalau insert
  penghuni/pengelola menyimpan email dengan kapital apa adanya,
  lowercase-kan saat simpan (agar `lower(email)` pencarian dan data
  konsisten). Pesan 422 duplikat tetap verbatim seperti yang sudah ada.

### #7 `bayar-daring`: tautan kedaluwarsa dipakai ulang + klik-ganda 500

- Lokasi: `api/src/gateway.rs:183-213` (reuse) dan `240-252` (insert).
- Salah karena:
  (a) Baris `menunggu` yang punya `redirect_url` dikembalikan apa adanya
  (`gateway.rs:192-204`) tanpa cek `kedaluwarsa_pada` — penghuni bayar lagi
  61 menit kemudian → dapat 200 dengan tautan Snap yang sudah mati.
  (b) Klik-ganda "bayar daring" → dua INSERT serentak; index parsial
  `transaksi_gateway_satu_menunggu_per_tagihan` menangkap race dengan 23505,
  tapi `map_err(galat_server)` → 500 "Kesalahan server" di SPA.
- Perbaikan:
  - (a) Sebelum mengembalikan reuse, bandingkan `kedaluwarsa_pada` dengan
    `now()`. Lewat → jalankan DELETE yang sama dengan cabang tanpa-redirect
    (`gateway.rs:208-212`), lalu jatuh ke pembuatan transaksi baru.
    Bandingkan dalam bentuk yang sudah ada di baris (`kedaluwarsa::text`
    sudah di-SELECT baris 184).
  - (b) Petakan galat 23505 pada INSERT (`gateway.rs:250-252`) ke jalur
    reuse: bila unique-violation (cek kode error sqlx `23505`, pola yang
    sudah dipakai modul ini untuk `kode_unik` di webhook), re-SELECT baris
    `menunggu` dan kembalikan 200 seperti jalur reuse — JANGAN balas
    konflik, karena tautan pertama masih sah dan harus dipakai.

### #8 Deploy jalan walaupun CI merah

- Lokasi: `.github/workflows/deploy.yml:3-10` — `on: push: branches: [main]`,
  tanpa `needs:`, tanpa cek status CI.
- Salah karena: push yang merusak `cargo test`/vitest tetap membangun dan
  deploy kontainer API ke produksi Vercel (`npx vercel deploy --prebuilt
  --prod`).
- Perbaikan (pilih satu, urut preferensi):
  1. Pindahkan job deploy ke `ci.yml` sebagai job dengan
     `needs: [api, web, security, smoke]` (sesuaikan nama job yang benar di
     `ci.yml` — baca dulu).
  2. Atau ubah `deploy.yml` memakai `workflow_run` (trigger saat CI di
     `main` selesai sukses).
  Perhatikan env yang sudah dipakai `deploy.yml` (mis. `VERCEL_TOKEN`,
     `HUNI_LAMPIRAN_KUNCI`) harus ikut pindah. Saat `VERCEL_TOKEN` kosong,
     job harus tetap skip dengan ringkasan `$GITHUB_STEP_SUMMARY` (perilaku
     sekarang dipertahankan).

### #9 Rekap hunian menghitung kontrak batal/tumpang-tindih → okupansi >100%

- Lokasi: `api/src/pembayaran.rs:473-481`
- Kode:
  ```sql
  SELECT tgl_masuk::text, tgl_keluar::text FROM kontrak \
   WHERE tgl_masuk <= $1::date AND (tgl_keluar IS NULL OR tgl_keluar >= $2::date)
  ```
- Salah karena: tanpa filter status, kontrak `dibatalkan` (penghuni tidak
  pernah masuk) tetap menyumbang rentang harinya; kontrak tumpang-tindih
  untuk kamar sama double-count. `hari_terisi` bengkak, `occupancy_rate`
  bisa >100%.
- Perbaikan: tambahkan `AND status IN ('aktif', 'selesai')` (atau
  `status <> 'dibatalkan'` — pilih yang konsisten dengan nilai enum status
  kontrak di schema; cek dulu nilai yang sah).

---

## Batch 2 — sisanya

### #10 `per_page=abc` di `/api/tagihan` diam-diam diabaikan → dump penuh

- Lokasi: `api/src/tagihan.rs:972-983`
- Salah karena: `Some(Err(_))` jatuh melewati `if let Some(Ok(..))` tanpa
  galat → 200 + seluruh baris (dengan kueri denda per baris di
  `muat_rincian`). `/api/pembayaran` (`pembayaran.rs:203-224`) menolak
  input sama dengan 422 — pemutusan paritas; Laravel akan 422.
- Perbaikan: `Some(Err(_))` → `galat_bidang("Jumlah per halaman harus
  berupa angka.", "per_page")` — salin bentuk & kalimat dari pembayaran.rs
  (sesuaikan hanya bila kalimatnya memang beda di sana).

### #11 Balapan kontrak yang diketahui memproduksi 500, bukan 422

- Lokasi: `api/src/kontrak.rs:240-252` (INSERT, `.map_err(galat_server)`),
  index unik parsial `kontrak_satu_aktif_per_kamar`.
- Salah karena: dua `POST /api/kontrak` serentak kamar sama → yang kalah
  23505 → 500 "Kesalahan server.", alih-alih 422 "Kamar ini sudah punya
  kontrak aktif…" (pesan pre-check yang sudah ada di modul ini — pakai
  verbatim).
- Perbaikan: deteksi 23505 pada INSERT, balas 422 dengan pesan pre-check
  yang sama. (Pola serupa sudah ada di `tagihan.rs` untuk 23505 → 409.)

### #12 Id fasilitas non-numerik diam-diam dibuang → semua fasilitas tercopot

- Lokasi: `api/src/fasilitas.rs:268`
- Kode: `Value::Array(a) => a.iter().filter_map(|v| v.as_i64()).collect(),`
- Salah karena: `{"fasilitas":["abc"]}` → ids = `[]` → 200 dan seluruh
  fasilitas kamar hilang tanpa peringatan.
- Perbaikan: `ids.len() != a.len()` → 422
  `"Ada fasilitas yang tidak dikenal."` (gaya galat_bidang modul fasilitas).

### #13 Kolom numerik kebijakan dikirim sebagai string lolos validasi → NULL masuk DB

- Lokasi: `api/src/tarif.rs:773-783` (cek kehadiran saja) + cek rentang
  yang memakai `as_i64()`.
- Salah karena: `{"tipe":"tanggal_terbit","nilai":"tanggal_tetap","tanggal":"5"}`
  — `"5"` lolos cek kehadiran (`!v.is_null()`), `as_i64()` = None → cek
  rentang 1–28 dilewati → string tidak di-bind → NULL di kolom `tanggal`.
  Sama untuk `masa_tenggang`/`nominal`.
- Perbaikan: untuk kolom wajib yang numerik: non-null tapi `as_i64() = None`
  → 422 `"Kolom {k} harus berupa angka."` (gayakan kalimatnya dengan
  galat_bidang yang ada). Cek dulu daftar kolom wajib per tipe di
  `pilihan::kolom_wajib` supaya tidak salah menuntut numerik pada kolom
  non-numerik (mis. `nilai` bertipe string enum).

### #14 `tarif-berlaku` mengabaikan parameter `tanggal`-nya sendiri

- Lokasi: `api/src/kamar.rs:91-126`
- Salah karena: docstring menjanjikan "tarif yang berlaku pada tanggal itu
  (or today)" tapi handler selalu memakai `CURRENT_DATE` di SQL-nya —
  `?tanggal=2026-01-15` mengembalikan tarif masa kini. Pemanggil yang
  menghitung histori salah semua.
- Perbaikan: parse `tanggal` dari RawQuery (format YYYY-MM-DD, invalid →
  422 gaya modul; kosong → default hari ini), bind sebagai `$1::date` di
  WHERE pengganti `CURRENT_DATE`. Perhatikan handler mungkin memakai
  `RawQuery` yang sudah ada di modul ini — ikuti pola parsing parameter
  GET yang dipakai tetangganya (mis. `tarif.rs` `berlaku_pada`).

### #15 Membaca sandi perangkat hanya butuh peran, bukan wewenang

- Lokasi: `api/src/perangkat.rs:566-571` (GET `/perangkat/{id}/sandi`)
- Salah karena: tulis (simpan/ubah/hapus) memeriksa wewenang
  `kelola_kamar`; GET sandi hanya `peran pemilik|pengelola`. Pengelola yang
  hanya diberi wewenang `catat_pembayaran` bisa membaca semua sandi
  WiFi/CCTV/RFID plaintext — aturan yang modulnya sendiri tulis di baris 8.
- Perbaikan: tambahkan pemeriksaan wewenang `kelola_kamar` yang sama
  dengan endpoint tulis (salin pemanggilan `wewenang(...)` dari endpoint
  simpan/ubah di file yang sama).

### #16 `komponen-biaya` tanpa `kamar_id` membocorkan baris kamar lain secara acak

- Lokasi: `api/src/tarif.rs:95-100`
- Salah karena: `WHERE (kb.kamar_id IS NULL OR kb.kamar_id = COALESCE($1,
  kb.kamar_id))` — saat `$1` NULL, `COALESCE` mengembalikan `kb.kamar_id`
  sendiri → `kb.kamar_id = kb.kamar_id` selalu true → SEMUA baris kamar
  ikut; `DISTINCT ON (nama)` lalu menciutkan: satu "listrik" acak (milik
  kamar mana yang terakhir di ORDER BY) ditampilkan sebagai harga global.
- Perbaikan: untuk cabang `(None, false)` (tanpa kamar_id, dengan
  `berlaku_pada`), filter `kb.kamar_id IS NULL` saja — sama dengan cabang
  `(None, true)`. Lihat struktur `match (kamar_id,
  berlaku_pada_str.is_empty())` baris 92: cabang `(k, false)` saat `k` =
  None dan saat `k` = Some sekarang digabung — pisahkan kasus None.

### #17 Asersi uang E2E lolos pada regresi 1000× (substring match)

- Lokasi: `tests-e2e/e2e-t9.mjs:215`; pola sama `tests-e2e/e2e-nama-kos.mjs:109,114`
- Salah karena: `teksMemuat(teks, DENDA_DIHARAPKAN.toLocaleString('id-ID'))`
  — `'Rp 15.000.000'.includes('15.000')` = true. Denda meledak 15rb → 15jt
  tetap hijau.
- Perbaikan: cocokkan angka dengan batas digit — mis. helper kecil yang
  mengecek `teks` mengandung `rupiah(n)` dan TIDAK mengandung
  `${rupiah(n)}0`… atau regex `/15\.000(?!\d)/` per angka; atau bandingkan
  sel/teks eksak. Pastikan helper meng-handle `rupiah()` dari harness
  (`Intl.NumberFormat` id-ID, 0 desimal). Ini perbaikan TES yang sah
  (tesnya keliru lemah, bukan aplikasi yang berubah).

### #18 Tanggal simulasi bocor antar-pengguna saat logout

- Lokasi: `web/src/sesi.js:126-133` (`keluarLokal` hanya menghapus
  `KUNCI_TOKEN` di baris 132)
- Salah karena: `X-Simulasi-Tanggal` dikirim dari localStorage
  (`kos.simulasiTanggal`, `web/src/simulasi.js:15`) di setiap permintaan
  (`sesi.js:39`) untuk siapa pun yang login saat `DEMO_MODE=1`. Mode demo
  browser bersama: pemilik set simulasi 30 Sep → logout → penghuni login →
  denda dashboardnya dihitung dari tanggal pemilik.
- Perbaikan (satu baris): di dalam `keluarLokal()`, panggil
  `simulasiTanggal.bersihkan()` — `sesi.js` sudah mengimpor
  `simulasiTanggal` (cek import di atas file). Setelah itu `sesi.js:156`
  (jalur 401) otomatis ikut bersih karena memanggil `keluarLokal()`.

### #19 Audit pembalik mencatat total pra-pembalikan basi

- Lokasi: `api/src/pembayaran.rs:800-807` (`dibayar_sebelum` dari SUM dalam
  SELECT yang mengunci) → ditulis ke `log_audit` baris 856.
- Salah karena: kelas snapshot yang sama dengan #1 — bila pembayaran lain
  komit saat pembalik menunggu lock, `nilai_lama.dibayar` bisa basi
  (audit-only; uang aman karena status dihitung dari bacaan ulang
  `dibayar_sesudah` baris 827).
- Perbaikan: sama dengan #1 — baca ulang SUM di statement terpisah setelah
  lock, SEBELUM insert audit, pakai nilai itu sebagai `dibayar_sebelum`.
  Bacaan `dibayar_sesudah` pasca-insert tetap seperti sekarang.

### #20 Batch kecil (masing-masing 1–5 baris)

- `api/src/tarif.rs:234` + `261` — `berlaku_pau` tidak terpakai DAN
  `&tanggal[..7]` panik pada input multibyte (`?berlaku_pada=éééé`
  membunuh handler). Hapus keduanya. Hati-hati: `berlaku_pau` dipanggil
  di baris 234 — pastikan penghapusan tidak meninggalkan kode mati lain.
- `api/src/kerusakan.rs:313-319` — deskripsi laporan penghuni tanpa batas
  2000 karakter (jalur pengelola punya) → salin ceknya (pesan verbatim
  dari jalur pengelola).
- `web/src/views/pemilik/AuditLogView.vue:123-135` dan
  `PersetujuanView.vue:185-196` — `Intl.DateTimeFormat` tanpa
  `timeZone` → tambahkan `timeZone: 'Asia/Jakarta'` (API sengaja
  mengirim +07:00, `api/src/audit.rs:25-30`; tanpa ini jejak audit tampil
  di zona penonton dan urutan kejadian bisa tampak terbalik).
- `web/src/views/pemilik/RekeningView.vue:141` — `URL.createObjectURL`
  tanpa revoke → simpan URL sebelumnya dan `URL.revokeObjectURL` saat
  ganti/kosong foto QRIS (pola sudah ada di `sesi.js:247-259` dan
  `GambarQris.vue`).
- `web/src/kuitansi.js:144`,
  `web/src/views/pemilik/komponen/PanelDetailTagihan.vue:500`,
  `web/src/views/pemilik/TabelTagihan.vue:63`,
  `web/src/views/pemilik/TunggukanView.vue:209` — periode ditampilkan
  sebagai tanggal hari ("1 Sep 2026") padahal itu periode bulanan;
  `web/src/bagikan.js:126-130` menjelaskan kenapa menyesatkan. Pakai
  `namaBulan` seperti `DashboardPenghuni.vue:177-183` (ekspor dari
  `bagikan.js` atau pindah ke `format.js` — ikuti struktur impor yang ada).
- `api/src/kripto.rs:69` — komparasi MAC `eq_ignore_ascii_case`
  (early-exit) → ganti fold konstan-waktu (pola `sama_waktu` di
  `gateway.rs:84`).
- `api/src/error.rs:36` — `ApiError::Internal` membuang galat sqlx tanpa
  log → tambahkan `tracing::error!` (atau makro log yang dipakai repo)
  sebelum respons 500. Jangan bocorkan detail galat ke respons.
- `api/src/usulan.rs:287` — cabang 23505 mati (tidak ada constraint unik
  di `usulan_perubahan`) → hapus cabangnya (jangan tambah constraint —
  komentar baris 160 menjelaskan 23505 memang tidak menutup usulan).
- `web/src/views/pemilik/KontrakView.vue:26,32` — dua computed identik
  (`kamarKosong`/`kamarTerpilih`, sama-sama filter `status_huni ===
  'kosong'`) → hapus satu, pakai satu untuk count (baris 125) dan
  `<option>` (baris 148).
- Duplikasi yang akan saling melenceng (rapikan HANYA bila batch 2
  menyentuh file itu juga; jangan buat PR khusus): `konstan_sama` ≡
  `sama_waktu`; `strval`+`selisih` dua salinan; `catat` (kamar) vs
  `catat_entitas` (fasilitas); `format_rp` vs `tagihan::format_rp`;
  `deteksi_mime` dua salinan.

---

## Tes yang wajib ditambah (batch 1)

Semua di `api/tests` (pola: spawn app + DB uji `huni_test` di port 5433,
lihat tes yang ada untuk boilerplate). Kesenjangan tajam yang sudah ada:
balapan pembayaran tidak punya tes regresi cargo; `POST /tagihan/{id}/
pembayaran` manual, `batal`, `maaf-denda`, kedaluwarsa usulan, presedensi
kebijakan — semuanya tanpa tes.

1. **#1 regresi balapan `batal`:** buat tagihan; jalankan dua task
   `tokio::spawn` — satu `catat_pembayaran` (atau insert pembayaran lewat
   jalur endpoint manual), satu `batal`; pastikan hasilnya: batal ditolak
   422 (dibayar != 0) ATAU pembayaran masuk & tagihan tidak batal —
   tergantung siapa yang dapat lock; yang TIDAK BOLEH: tagihan batal
   dengan pembayaran tercatat. Cara deterministik yang lebih sederhana:
   ambil lock tagihan lewat `BEGIN; SELECT ... FOR UPDATE` di koneksi lain
   (tahan beberapa ms), insert pembayaran + commit, baru panggil `batal`
   — `batal` harus menolak dengan pesan "sudah menerima pembayaran".
2. **#2 regresi webhook:** sulit mensimulasikan DB tumbang; minimal tes
   negatif: mon-mock tidak dimungkinkan → tulis tes unit pada fungsi
   kecil hasil refactor (pisahkan pencarian tagihan jadi fn yang
   mengembalikan `Result`, tes bahwa `Err` dari pool memetakan ke 500,
   bukan 200 "diabaikan"). Kalau refactor lebih besar dari satu fungsi,
   cukup ubah kode + komentar mengapa tidak dites — jangan paksa mock.
3. **#10:** `GET /api/tagihan?per_page=abc` → 422, bidang `per_page`.
4. **#3:** usulan dengan `kedaluwarsa_pada` di masa lalu (insert SQL) →
   PUT putusan → 409.
5. **#4:** kebijakan denda global berlaku Nov + denda kamar 5 nominal
   berlaku Okt; `GET /api/kebijakan?kamar_id=5` harus mengembalikan yang
   kamar 5 (nominal), bukan global terbaru.
6. **#6:** user dengan email `Ali@x.com` (insert SQL kapital) →
   lupa-sandi sukses 200 DAN baris token reset benar-benar tertulis.
7. **#9:** kontrak dibatalkan (insert SQL status `dibatalkan`) → rekap
   tidak menghitung hari kosongnya.

## Verifikasi & catatan eksekusi

- Setelah semua: `cargo fmt --check` + `cargo clippy --D warnings` +
  seluruh tes API/web.
- E2E lokal (stack: DB uji `huni_e2e` container `huni-test-db` port 5433,
  API :8080, Vite :3000, CDP :9222, Mailpit :8025; runner
  `C:\Users\ACER\AppData\Local\Temp\opencode\jalan-e2e.ps1`). 8 skrip email
  (asap, r3, t9, t24–t28) tetap terhenti karena SMTP belum ada — itu
  utang lingkungan (D9), BUKAN regresi; jangan "memperbaiki" tesnya.
  `uji-proxy` 3/5 dan deploy Vercel skip karena env — status quo.
- Skrip t9 (`tests-e2e/e2e-t9.mjs`) tercantum di atas sebagai terhenti
  SMTP — setelah #17 diperbaiki tetap tidak bisa diverifikasi E2E lokal;
  andalkan review + unit-ekuivalen (helper asersi bisa dites langsung di
  Node: `assert(helper('Rp 15.000.000', 15000) === false)`).
- Catat hasil eksekusi ke bagian "Verifikasi" file ini (tanggal, gate,
  temuan saat suite dijalankan — ditriase, bukan dipetunjuk-cocok).

## Hal yang SUDAH benar — jangan disentuh

- `catat_pembayaran` (`tagihan.rs:1510-1537`): lock + SUM statement
  terpisah — pola acuan untuk #1/#19.
- Idempotensi & signature webhook, pengecekan `gross_amount`, transaksi
  gagal tidak menurunkan status.
- Token TTL 30 hari, sha256 at-rest, limiter login, `HUNI_PERCAYA_PROXY`.
- Batas hari WIB (`hari_ini()` FixedOffset +07:00), matematika denda
  integer-only, penerbitan massal + advisory lock, 23505 tagihan → 409.
- URL lampiran bertanda tangan (`exp`/`sig`), tanpa XSS di SPA, tanpa SQL
  injection (semua format! hanya i64/NaiveDate/konstanta).

## Verifikasi & catatan eksekusi (4 Des 2026, branch `perbaikan/audit-2`)

**Gate lokal:** `cargo fmt --check` bersih, `cargo clippy --all-targets -- -D
warnings` bersih, seluruh tes API hijau (23 unit + 15 berkas integrasi), 19
tes web hijau, `npm run lint` dan `npm run build` bersih.

**Tes regresi yang ditambahkan:**
- `api/tests/pembayaran.rs`: `batal_menolak_setelah_pembayaran_komit_di_balik_lock`
  (#1, lock deterministik dari koneksi lain) dan
  `rekap_hunian_menghitung_hari_kamar_unik` (#9).
- `api/tests/tarif.rs`: `kebijakan_khusus_kamar_menang_atas_global_terbaru`
  (#4), `usulan_kedaluwarsa_ditolak_saat_diputuskan` (#3).
- `api/tests/akun.rs`: `lupa_sandi_menemukan_email_kapital` (#6).
- `api/tests/skeleton.rs`: `per_page_bukan_angka_ditolak` (#10).
- `api/src/gateway.rs`: unit test `galat_pencarian_transaksi_menjadi_500`
  (#2, dipisah ke `galat_cari_transaksi` supaya bisa dites tanpa mematikan DB).

**E2E lokal (stack `huni_e2e` + Chrome CDP + Mailpit):** skrip yang tersentuh
dijalankan ulang dan lulus penuh — `e2e-nama-kos` 10/10, `uji-api-skeleton`
semua, `uji-pembalik` 13/13, `uji-tiga-peran` 28/28, `e2e-perangkat` 22/22,
`e2e-t2` 26/26, `e2e-t5` 22/22. Sisa 18 skrip non-email juga dijalankan ulang
dan lulus penuh: t1, t3, t4, t6, t7, t18, t19, t20, aksesibilitas, anniversary,
fase35, kerusakan, balapan-t4, balapan-t5, galat-muat, kartu-tabel, qris,
tata-letak. Delapan skrip alur email tetap tidak bisa diverifikasi karena SMTP
belum ada (utang D9 — bukan regresi, tes tidak diubah). `e2e-t9` juga terhalang
SMTP; helper `teksMenyebutAngka` diverifikasi langsung di Node
(`Rp 15.000` cocok 15000, `Rp 15.000.000` tidak cocok 15000).
`uji-proxy` (membaca `docker compose logs`) dan `uji-pwa` (butuh build
produksi + preview) tetap terkunci lingkungan, sama seperti sebelumnya.

**Penyimpangan dari spesifikasi (diverifikasi ulang terhadap kode/schema):**
- **#9:** schema `kontrak.status` hanya `aktif|selesai|dipesan` — tidak ada
  `dibatalkan` seperti tertulis di spesifikasi. Perbaikan nyata: filter
  `status IN ('aktif','selesai')` (kontrak `dipesan` belum dihuni) DAN
  deduplikasi hari-kamar `(kamar_id, tanggal)` supaya kontrak tumpang-tindih
  tidak membuat okupansi >100%. Tes disesuaikan (bukan "petunjuk-cocok").
- **#20 `berlaku_pau`:** fungsi memang tidak terpakai; klaim panik multibyte
  benar karena `[..7]` bisa memotong karakter. Fungsi dihapus.
- **Temuan tambahan saat tes #4:** `kebijakan_kos.nominal::int` menghasilkan
  INT4 yang tidak bisa di-decode ke `Option<i64>`; baru terlihat saat ada
  kebijakan denda nominal. Diganti `::bigint` di kedua kueri `tarif.rs`.
- **#5:** selain tiga insert yang disebut, insert baris pembalik
  (`pembayaran.rs`, `created_at`) memakai kolom naive yang sama dan ikut
  diperbaiki ke `now() AT TIME ZONE 'Asia/Jakarta'`. `now()` untuk kolom
  timestamptz dan token expiry TIDAK disentuh.
- **#8:** memakai opsi 2 (`workflow_run` completed dari CI), bukan memindah
  job. Kedua job dijaga `event == 'push'`, `conclusion == 'success'`,
  `head_branch == 'main'`, dan checkout memakai `workflow_run.head_sha`.
- **#6:** email kini juga di-lowercase saat disimpan di jalur penghuni dan
  pengelola, supaya `lower(email)` konsisten dengan data baru.
- **Duplikasi #20:** `konstan_sama` (kerusakan) diganti `sama_waktu`
  (gateway); `format_rp` kontrak memakai `tagihan::format_rp`; `catat` kamar
  dilebur ke `fasilitas::catat_entitas` (batch 2 memang menyentuh `kamar.rs`
  dan `fasilitas.rs`, jadi syarat "rapikan bila tersentuh" terpenuhi).
  Duplikasi `strval`/`selisih` dan `deteksi_mime` sengaja tidak dilebur:
  `deteksi_mime` kerusakan hanya menerima JPEG/PNG/WEBP sedangkan rekening
  juga GIF/BMP — peleburan akan mengubah perilaku, bukan merapikan.

---

## Audit ketiga (4 Des 2026, setelah `c1901ff` — report-only)

Fokus: diff dua commit perbaikan audit 2 (`c24e477`, `c1901ff`), jalur
uang/auth/email, plus `cargo audit` pertama kali dijalankan lewat workflow
`Audit` (dipicu manual — run 47336593695, **gagal**: lihat K1). Semua nomor
baris di bawah diverifikasi terhadap head `c1901ff`, tree bersih. Temuan
memakai awalan K supaya tidak tertukar dengan #1–#20 di atas. Aturan tetap
di bagian atas dokumen berlaku juga di sini (paritas Laravel, jangan ubah
tes agar lolos, gate fmt/clippy/tes, peringatan zona waktu #5).

Rencana eksekusi: K1–K4 sekaligus ke branch `perbaikan/audit-2` (PR #21);
K5 dirapikan hanya karena filenya memang tersentuh K3/K4. Saat audit
dilakukan, keempat check CI PR #21 hijau (API, Web, Semgrep, Smoke) — PR
tetap layak direview apa adanya; K1–K4 adalah laporan lanjutan, bukan
pembatalan.

### K1 (wajib) `cargo audit` merah: `libsqlite3-sys` 0.30.1 — RUSTSEC-2026-0459

- Lokasi: `api/Cargo.lock` (baris ±1269).
- Masalah: advisory medium 6.8 (CVE-2026-119375, SQLite). Crate ditarik
  `sqlx-sqlite` — dependensi opsional `sqlx` yang tidak pernah
  dikompilasi (hanya fitur `postgres` yang aktif di `Cargo.toml`), tapi
  `cargo audit` memindai seluruh lockfile. Ada sejak commit skeleton
  `522edf9` — bukan buatan PR #21. Workflow `Audit`
  (`.github/workflows/audit.yml`, Senin 13:00 WIB) akan merah tiap pekan
  sampai diperbaiki.
- Perbaikan: `cargo update -p libsqlite3-sys` saja — dry-run
  terverifikasi: 0.30.1 → 0.40.0, hanya 1 paket berubah, kompatibel.
  Nol perubahan kode.
- Warning audit lain (tidak menggagalkan CI; tanpa tindakan sekarang):
  chrono 0.4.45 "unmaintained" (belum ada pengganti), humantime via
  `object_store`, pin-project-lite 0.2.18 yanked.

### K2 (wajib) `mulai` bayar-daring mem-DELETE transaksi kedaluwarsa → settlement nyaris bersamaan hilang

- Lokasi: `api/src/gateway.rs:210-218` (cabang tautan mati pada reuse).
- Kode saat ini:
  ```rust
  // Tautan mati atau sisa kegagalan parsial: tidak ada yang bisa
  // membayarnya, dan ia menyita indeks satu-menunggu-per-tagihan.
  // Buang, buat baru.
  sqlx::query("DELETE FROM transaksi_gateway WHERE id = $1")
  ```
- Salah karena: penghuni membayar di detik terakhir (mis. menit ke-59),
  lalu membuka halaman lagi di menit ke-61 → baris `menunggu` yang
  kedaluwarsa di-DELETE → webhook settlement tiba beberapa detik
  kemudian → `order_id tidak dikenal` (`gateway.rs:440`) → dibalas 200,
  Midtrans berhenti mencoba ulang. Uang sudah dipotong Midtrans tapi
  tidak pernah tercatat; tagihan tetap belum lunas, tanpa jejak.
- Perbaikan terkecil: baris kedaluwarsa yang PUNYA `redirect_url`
  di-UPDATE `status = 'kedaluwarsa'` (nilai sah di CHECK constraint
  `0001_baseline.sql:1184`; status ini sudah dipakai jalur webhook
  `expire` di `gateway.rs:472`), JANGAN DELETE. Partial index
  `transaksi_gateway_satu_menunggu_per_tagihan` tetap terbebas karena
  hanya menghitung `menunggu`. DELETE tetap untuk baris kedaluwarsa
  tanpa redirect (sisa kegagalan parsial; tidak mungkin dibayar orang
  lain) — tes existing `masih.is_none()` (`api/tests/gateway.rs:441-446`)
  tidak boleh rusak. Sesuaikan komentar cabangnya supaya menjelaskan
  kenapa baris ber-tautan disimpan, bukan dibuang (jejak uang untuk
  settlement yang terlambat).
- Kenapa jalur webhook TIDAK perlu diubah (diverifikasi terhadap
  `c1901ff`): `catat_dibayar` idempoten hanya menolak
  `status_trx == "dibayar"` (`gateway.rs:530`), dan `tutup_transaksi`
  menutup dengan `WHERE ... status <> 'dibayar'` (`tagihan.rs:1505`) —
  baris `kedaluwarsa` tetap ditemukan lewat `order_id`, uang tercatat,
  status maju ke `dibayar`.
- Tes regresi (WAJIB) di `api/tests/gateway.rs` (helper `buat_transaksi`
  dan `notifikasi` sudah ada di berkas):
  1. `buat_transaksi` dengan redirect, lalu `UPDATE ... SET
     kedaluwarsa_pada = now() - interval '1 minute'` untuk baris itu.
  2. POST `/bayar-daring` lagi → transaksi baru dibuat DAN baris lama
     MASIH ADA berstatus `kedaluwarsa`.
  3. POST webhook `notifikasi(order_id_lama, gross, "settlement", None)`
     → 200 "Pembayaran tercatat." → pembayaran masuk tagihan dan
     transaksi lama menjadi `dibayar`.

### K3 (sebaiknya) perbandingan email `penghuni::ubah` masih case-sensitive

- Lokasi (4 titik — semua yang tersisa; input email memang sudah
  di-lowercase oleh `validasi`, `penghuni.rs:122` / `pengelola.rs:148`):
  - `api/src/penghuni.rs:290` — pre-check duplikat, satu-satunya lookup
    email yang belum ikut diperbaiki #6:
    ```rust
    "SELECT id FROM users WHERE email = $1 AND penghuni_id IS DISTINCT FROM $2",
    ```
  - `api/src/penghuni.rs:277` — gerbang 409 akun aktif: `email != *ue`.
  - `api/src/penghuni.rs:334` — `email_berubah`:
    `user_email.as_deref() != Some(email.as_str())`.
  - `api/src/pengelola.rs:379` — `email_lama != masukan.email` (pola
    `email_berubah` yang sama di modul pengelola).
- Salah karena: kolom dibandingkan exact-match terhadap input yang sudah
  di-lowercase. Data lama tersimpan kapital (`Ali@x.com`, persis skenario
  tes `lupa_sandi_menemukan_email_kapital`) → pre-check lolos untuk email
  yang sebenarnya sudah dipakai → dua akun beda kapital saja →
  login/lupa-sandi (`lower(email)` + `fetch_one`) menemukan 2 baris →
  500. Dua perbandingan teks kena kelas bug yang sama: akun tersimpan
  `Ali@x.com`, pengelola kirim `ali@x.com` (email sama, hanya beda
  kapital) → (a) 409 "Email akun yang sudah aktif tidak bisa diubah"
  padahal emailnya tidak diubah; (b) `email_berubah` palsu → aktivasi
  dibatalkan + tautan baru yang tidak pernah diminta.
- Perbaikan: pre-check menjadi `WHERE lower(email) = $1 AND ...` (satu
  kata; `$1` sudah lowercase). Tiga perbandingan teks (277, 334,
  pengelola 379) dibuat case-insensitive dengan `eq_ignore_ascii_case` —
  email tetap tersimpan lowercase dari input seperti sekarang.
- Tes regresi: user tersimpan `Ali@x.com` (insert SQL kapital) →
  (a) PUT penghuni dengan `ali@x.com` → 200, `tautan_aktivasi_terkirim`
  null (email tidak dianggap berubah), akun tersimpan lowercase;
  (b) user lain `Budi@x.com` → PUT penghuni dengan `budi@x.com` → 422
  "Email sudah dipakai akun lain."

### K4 (sebaiknya) SMTP tanpa timeout eksplisit

- Lokasi: `api/src/email.rs:94` (`let mut builder = builder.port(port);`).
- Salah karena: lettre ber-default 60 detik per perintah SMTP; hasil
  pengiriman ditunggu inline (masuk `tautan_aktivasi_terkirim` di
  respons). Server SMTP macet → POST/PUT penghuni dan `lupa-sandi`
  menggantung sampai menit-menit per email.
- Perbaikan: satu baris —
  `let mut builder = builder.port(port).timeout(Some(std::time::Duration::from_secs(10)));`
  — `AsyncSmtpTransportBuilder::timeout` tersedia di lettre 0.11.25
  (`async_transport.rs:416`). Jalur no-op (tanpa `SMTP_HOST`) tidak
  tersentuh.

### K5 (nice to have) baris mati — dirapikan karena filenya tersentuh K3/K4

- `api/src/penghuni.rs:374`: `let _ = email_lama;` — hapus beserta kolom
  `email` di SELECT `penghuni.rs:258` dan tipe tuple-nya; variabel tidak
  dipakai lagi.
- `api/src/email.rs:64`: `isi.clone()` — `isi` tidak dipakai lagi
  setelahnya; `singlepart(SinglePart::plain(isi))` langsung.

## Yang sudah benar hasil audit ketiga — jangan disentuh

- Urutan kunci gateway → tagihan di `catat_pembayaran` konsisten di semua
  pemanggil (tidak ada siklus deadlock baru).
- Status terminal webhook terlindungi + tes regresi (settlement tidak
  mundur ke `expire`, `gateway.rs:467`).
- Perbandingan MAC konstan-waktu (`sama_waktu`) di semua jalur.
- SMTP tanpa konfigurasi = no-op aman (tidak panic, tidak menunggu).
- Token mentah hanya dikirim setelah `tx.commit()`.

## Gate & catatan eksekusi (audit ketiga)

- Gate sama dengan bagian atas: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, seluruh tes API
  (`DATABASE_URL=postgres://huni:huni@localhost:5433/huni_test` +
  `APP_KEY`) dan tes web hijau. Setelah merge ke `main`, jalankan ulang
  workflow `Audit` (`gh workflow run Audit --ref main`) sampai hijau.
- Catat hasil eksekusi di bagian ini (tanggal, gate, temuan saat suite
  dijalankan — ditriase, bukan dipetunjuk-cocok).

**Not checked (audit ketiga):** e2e browser penuh untuk alur email
(t25/27/28 + Mailpit — hanya smoke SMTP manual `localhost:1025` yang
terverifikasi), `backup.rs` jalur object storage,
`notifikasi.rs`/`portal.rs`/`kebijakan.rs` (dibaca sekilas), Docker build
web, perilaku runtime Vercel. Rate limiter lintas-instance tetap
  pekerjaan terpisah (sudah tercatat sebagai shortcut di kode).

### Hasil eksekusi audit ketiga (4 Des 2026)

- **K1–K5 selesai lokal:** `cargo update -p libsqlite3-sys` mengubah hanya
  lockfile 0.30.1 → 0.40.0; gateway menyimpan transaksi ber-tautan sebagai
  `kedaluwarsa` tetapi tetap menghapus sisa tanpa tautan; email kini
  case-insensitive di pre-check/perbandingan legacy; SMTP timeout 10 detik;
  dua baris mati dihapus.
- Regresi ditambahkan di `api/tests/gateway.rs`, `api/tests/penghuni.rs`,
  dan `api/tests/pengelola.rs`.
- Gate lokal lulus: `cargo fmt --all -- --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all` (23 unit
  + seluruh integrasi), `npm run lint`, `npm run build`, dan
  `git diff --check`. `huni_test` di-reset memakai baseline + seed resmi;
  tes API memakai `APP_KEY` dari recipe README.
- `cargo audit` tidak tersedia lokal (subcommand belum terpasang).
  Lockfile sudah di-update; hasil advisory wajib divalidasi workflow
  `Audit` setelah push.
- Implementasi dipush ke branch `perbaikan/audit-2` sebagai commit `92ea913`
  (`fix(audit): close third audit findings`); dokumentasi status ada di
  `072ab0b`. CI PR #21 lengkap hijau pada head `072ab0b`: API, Web, Semgrep,
  API smoke, dan workflow Audit (`cargo audit`) semuanya pass. PR siap
  direview; menunggu persetujuan merge. E2E browser penuh alur email tetap
  belum dijalankan.

### Verifikasi lanjutan setelah CI (4 Des 2026)

- **Lulus penuh:** `asap-semua-halaman.mjs` 25/25, `e2e-t24.mjs` 43/43,
  dan `e2e-t28.mjs` 42/42. T24 mencakup aktivasi pengelola dan penegakan
  wewenang server; T28 mencakup gerbang PDP, anonimisasi, dan penghapusan
  identitas.
- **Lulus sebagian:** `e2e-t25.mjs` 22/30 (usulan tarif berhasil, tetapi
  notifikasi in-app/email usulan tidak muncul); `e2e-t27.mjs` 19/23 (token
  aktivasi/reset dan login lulus, beberapa pesan UI/format surat gagal);
  `e2e-t26.mjs` 23/32 (pengajuan dan jejak usulan ada, asersi antrean/approval
  gagal, lalu cleanup kedaluwarsa memanggil `docker compose` yang tidak ada);
  `e2e-r3.mjs` 46/50 (pembayaran/denda/simulasi perlu triase); dan
  `e2e-t9.mjs` 24/26 (angka denda dan satu pemeriksaan akses perlu triase).
  Tes tidak diubah agar lulus.
- **Backup:** `cargo test --test backup` lulus 1/1, mencakup secret, advisory
  lock, dump gagal/0-byte, unggah `file://`, dan retensi. Cabang S3 belum
  dapat dijalankan karena image MinIO tidak dapat di-pull dari Docker Hub
  maupun Quay pada environment ini (`pull access denied`/`401`).
- **Docker web:** `docker build -t huni-web ./web` lulus. Container standalone
  awalnya berhenti karena konfigurasi Nginx memang membutuhkan upstream
  `api-web`; setelah diberi network alias upstream, SPA menjawab HTTP 200.
- Temuan nyata yang dipisahkan ke audit keempat: jalur `usulan::ajukan`
  menulis usulan dan audit, tetapi tidak memanggil `notifikasi::kirim_in_app`;
  belum ada pengiriman email untuk event notifikasi (SMTP saat ini hanya
  mengirim tautan akun). Implementasinya tidak dimasukkan ke PR #21.
- **Tertunda:** audit penuh `portal.rs`/`kebijakan.rs` dan perbaikan audit
  keempat di branch terpisah; rate limiter lintas-instance; verifikasi
  runtime Vercel setelah merge/deploy. E2E yang memerlukan `docker compose`
  perlu harness/recipe lokal yang sesuai stack Rust ini.

### Hasil audit keempat — implementasi lokal (`perbaikan/audit-3`, 6 Des 2026)

- `api/src/tarif.rs`: usulan kini memilih pemilik saja; notifikasi in-app dan
  pembacaan preferensi email dilakukan dalam transaksi yang sama dengan usulan.
  Email yang diaktifkan dikirim setelah commit, sehingga kegagalan SMTP tidak
  membatalkan usulan. Preferensi email default `usulan.diajukan` tetap mengikuti
  paritas Laravel (aktif), dan preferensi tersimpan yang menonaktifkannya menang.
- `api/src/email.rs`: transport SMTP dipakai ulang untuk pesan domain polos dan
  tautan akun. URL publik tetap wajib untuk email, dan kegagalan transport
  ditangkap sebagai hasil `false`.
- Regresi `api/tests/tarif.rs` memeriksa notifikasi pemilik, judul, dan pesan
  berdasarkan ringkasan usulan yang tersimpan. SMTP nyata ke Mailpit juga
  dicoba (`localhost:1025`): email usulan diterima di Mailpit, alamat penerima
  adalah pemilik, dan email tautan akun tetap bekerja.
- Audit lanjutan pada `api/src/portal.rs` dan `api/src/kebijakan.rs` serta tes
  `portal`/`tarif` tidak menemukan temuan baru yang terkonfirmasi.
- `cargo fmt --all -- --check` dan `cargo clippy --all-targets -- -D warnings`
  lulus. Tes relevan `tarif`, `notifikasi`, dan `portal` lulus (5/5, 1/1,
  1/1); dengan SMTP Mailpit terkonfigurasi, `tarif` lulus 5/5.
- Gate semua tes API hijau setelah DB uji di-reset (`DROP SCHEMA public
  CASCADE` + `0001_baseline.sql` + `tests-e2e/seed.sql`): `cargo test --tests`
  EXIT=0, 19 suite / 74 tes lulus tanpa kegagalan. Kegagalan yang sempat
  terlihat pada `pembayaran::rekap_hunian_menghitung_hari_kamar_unik` dan
  `kerusakan::penghuni_tanpa_kontrak_ditolak_jelas` adalah polusi data
  antar-run di DB uji bersama (baris kontrak/laporan sisa run sebelumnya),
  bukan bug aplikasi — setelah reset bersih keduanya lulus tanpa perubahan
  tes. Tes selanjutnya perlu reset DB ulang karena tabelnya append-only.
- Commit audit keempat: `189bc0e`; dipush sebagai `perbaikan/audit-3` dan PR
  terpisah #22. PR #22 ditargetkan ke `perbaikan/audit-2` agar perubahan audit
  keempat baru masuk setelah PR #21; PR #21 tetap OPEN dan tidak di-merge.
- E2E T25 diulang dengan DB bersih dan harness lokal (API `:8080`, Vite `:5173`,
  Mailpit, Chrome CDP): **30/30 lulus**, termasuk notifikasi in-app, email
  pemilik, persistensi status terbaca, dan preferensi kanal.
- Triage E2E pada DB bersih dan harness lokal: T25 **30/30 lulus**; T26
  **32/32 asersi lulus**, proses berakhir 1 hanya karena cleanup kedaluwarsa
  memanggil `docker compose` yang tidak tersedia; T27 **22/23** (aktivasi,
  reset token, login, dan respons privasi lulus; satu asersi mengharapkan
  `HH:MM WIB`, sedangkan templat yang benar menyebut masa berlaku “60 menit”);
  R3 **50/50 lulus** dengan `DEMO_MODE=1`; T9 **25/26**, satu asersi mengharap
  `/api/tagihan` 403 untuk penghuni, sementara endpoint mengembalikan 200 berisi
  hanya tagihan miliknya. Endpoint terpisah `/api/penghuni/tagihan` juga hanya
  menampilkan data sendiri; tidak ada kebocoran data. Tes tidak diubah.
- Triase T26 menemukan bug aplikasi: respons antrean kehilangan `status_efektif`,
  `bisa_diputuskan`, `label_tipe`, `pengusul`, dan `pemutus` yang dipakai UI;
  ringkasan tarif juga tanpa pemisah ribuan. Serializer API sudah diperbaiki
  dan regresi ditambah di `api/tests/tarif.rs`. T26 diulang: seluruh 32 asersi
  lulus, termasuk lihat antrean, larangan pengelola memutuskan, approval,
  rejection, audit dan tarif sesudah approval. Cleanup expired tetap terblokir
  recipe Docker Compose lawas.
- CI PR #22 pada head `189bc0e` lulus: API fmt/clippy/test, Web, Semgrep, dan
  API smoke. Setelah perbaikan serializer T26, gate lokal bersih lulus:
  `cargo fmt --all -- --check`, Clippy `-D warnings`, `cargo test --tests`
  EXIT=0 (19 suite / 74 tes), dengan DB uji di-reset ke baseline + seed. Commit
  perubahan baru perlu dipush agar CI memvalidasi head terbaru.
- Jalur S3/MinIO tetap terblokir image pull; verifikasi produksi Vercel menunggu
  merge/deploy. Rate limiter lintas-instance belum dimulai.
- **Merge**: PR #21 (`perbaikan/audit-2`) lalu PR #22 (`perbaikan/audit-3`,
  setelah rebase ke main) keduanya di-merge ke `main` dengan CI GitHub hijau
  pada head `6d1a017` (API, Web, Semgrep, API smoke). Check "Vercel" merah pada
  PR berasal dari Git integration Vercel yang diaktifkan manual — repo
  menetapkan deploy hanya lewat CI (`deploy.yml` + `VERCEL_TOKEN`), dan
  `VERCEL_TOKEN` belum diatur GitHub sehingga deploy CI sengaja dilewati
  (lihat langkah Vercel di bawah).
- **Keputusan paritas T27** (riset `project_rpl`): blade Laravel
  `email/tautan-akun.blade.php` menyebut tenggat eksplisit
  `{{ berlakuSampai->timezone('Asia/Jakarta')->format('d/m/Y H:i') }} WIB`,
  bukan durasi. E2E benar, template Rust salah — `email.rs` diubah memakai
  helper `tenggat_wib()` + unit tes format. Menit mengikuti penulis token
  (aktivasi 7 hari, reset 60 menit).
- **Keputusan paritas T9** (riset `project_rpl`): `routes/api.php` menggembok
  `/tagihan` ke `pemilik,pengelola` via `PastikanPeran` (403 sengaja);
  daftar milik penghuni ada di endpoint terpisah `/penghuni/tagihan`. E2E
  benar, API Rust salah — `tagihan::index` kini memanggil `peran(&["pemilik",
  "pengelola"])?` + regresi `tagihan_index_menolak_penghuni` di
  `api/tests/skeleton.rs`.
- **Cleanup E2E**: recipe `sql()` `docker compose exec db` (Laravel lama,
  user `kos`) di `e2e-t26.mjs`/`e2e-t27.mjs` diganti `docker exec huni-test-db
  psql -U huni -d huni_test` — skrip keluar dengan kode benar setelah semua
  asersi lulus.

### Rerun final E2E dan merge PR #23 (7 Des 2026)

- **T27: 28/28 lulus.** Kegagalan `tunggu` sebelumnya adalah jeda tetap:
  langkah membaca halaman sebelum render selesai. Diganti `tungguSampai`
  (polling kondisi), tanpa mengubah asersi.
- **T26: 39/39 lulus** setelah sisa data `uji-t26%` dibersihkan. Kegagalan 422
  email duplikat sebelumnya adalah sisa rerun: cleanup tes hanya mencabut peran
  pengelola, baris `users` tetap ada. Kedua implementasi (Rust `pengelola.rs`,
  Laravel `PengelolaController::destroy`) paritas — tidak ada perubahan kode.
- **T9: 26/26 lulus.** Dua kegagalan ditriase:
  - `/api/tagihan` 403 untuk penghuni — bug aplikasi, sudah diperbaiki (lihat
    keputusan paritas T9 di atas).
  - "log menyebut aktor" — asersi tes keliru: `isiAudit.aktor.every(a => a ===
    namaPemilik)` mengklaim semua baris log milik pemilik, padahal `log_audit`
    append-only lintas run memuat aktor sah lain (pengelola T26 `Uji T26`).
    Paritas Laravel identik dan hanya lolos karena DB disemai ulang per run.
    Asersi diperketat, bukan dilonggarkan: baris "Tagihan diterbitkan" kini
    dipasangkan dengan aktornya (`barisTerbit.length > 0` dan semua aktornya
    nama pemilik).
- **Paritas 409 usulan kedaluwarsa** (`api/src/usulan.rs`): pesan disamakan
  dengan `UsulanTidakDiputuskan` di Laravel.
- Regresi `usulan_kedaluwarsa_ditolak_saat_diputuskan` (tarif.rs) asersinya
  diperbariki ke `contains("ditutup otomatis")` — tes lama mengharapkan kata
  "kedaluwarsa" yang memang tidak ada di pesan Laravel. Dijalankan dengan env
  `DATABASE_URL` (bukan skip) dan lulus.
- Catatan harness: setup T9 tidak idempoten (tanpa cleanup), sehingga setiap
  rerun perlu membersihkan data `T9-%`/`t9-%@kos.test` lebih dulu (aplikasi
  benar menolak "Nomor kamar sudah dipakai"); `log_audit` sengaja tidak
  dibersihkan karena jejak append-only.
- Status Vercel Git integration (check merah pada PR) dan blokir image MinIO
  belum berubah — keduanya ditangani setelah merge.

### Rate limiter lintas-instance + PR #23 merge (7–8 Des 2026)

- **CI PR #23 merah di `tarif.rs:577`**: pesan 409 kedaluwarsa paritas
  Laravel memang tidak memuat kata "kedaluwarsa" (tes salah, bukan kode).
  Asersi diganti `contains("ditutup otomatis")`; dijalankan dengan env
  `DATABASE_URL` (bukan skip) dan lulus. Tes lokal sebelumnya "lulus" hanya
  karena `app()` mengembalikan None tanpa env — reproduksi CI wajib env.
- Commit `21e7b1a` dipush; CI run `47865136457` **hijau penuh** (API, Web,
  Semgrep, API smoke). **PR #23 di-merge** (`781f87f`).
- **Rate limiter lintas-instance** (`perbaikan/rate-limiter-db`, paritas
  Laravel `CACHE_STORE=database`): dua limiter in-process (`akun.rs`
  PembatasAkun, `auth.rs` PembatasMasuk) dipindah ke modul `pembatas.rs`
  dengan hitungan di tabel `cache` Postgres (sudah ada di baseline, PK
  `key`, belum pernah dipakai). Semua instance API berbagi jatah: tautan
  3/jam per email, periksa-token 20/menit per IP, masuk 5/menit
  email+IP dan 20/jam per email. Login berhasil tetap hanya membersihkan
  lapis pasangan (paritas komentar Laravel). Kegagalan membersihkan tidak
  menggagalkan login.
- Regresi `pembatas_dibagi_lintas_instance`: dua router atas DB sama
  (dua instance) — panggilan ke-4 tautan dari instance B tetap 429, dan
  percobaan login ke-6 lintas instance juga 429.
- **Bug tanggal WIB ditemukan dan diperbaiki di 2 helper tes**
  (`tunggakan_ekspor.rs`, `audit_penyiapan.rs`): jatuh tempo dibuat dengan
  `CURRENT_DATE` DB yang berzona UTC, sedangkan aplikasi memakai hari WIB —
  antara 00:00–07:00 WIB offset bergeser satu hari dan tagihan pindah
  kelompok/denda meleset. Ini bug `main` murni (terbukti via stash: gagal
  tanpa perubahan apa pun), makin dipicu run larut malam. Helper kini
  mengikat tanggal ke hari WIB yang sama dengan aplikasi.
- Cleanup tes disempurnakan: `pemulihan_akun_dan_pdp` tidak lagi
  `DELETE FROM cache` (menghapus hitungan tes paralel) — hanya kunci
  `periksa-token:lokal` yang memang menumpuk antar-rerun lokal.
  `sandi_salah_dan_akun_lain` membersihkan kunci login pemilik seed.
- Gate lokal: fmt 0, clippy 0, `cargo test` penuh lulus (24 unit + semua
  suite integrasi, DB di-reset baseline+seed).
- shortcut: fixed-window sejak hit pertama (padanan RateLimiter Laravel),
  bukan sliding-window in-process yang lama.

### Verifikasi jalur S3 backup dengan MinIO (8 Des 2026)

- Blokir image teratasi: Docker Hub bisa dipull (`alpine` OK) — yang denied
  spesifik image `minio/minio` (Docker Hub, ECR Public, GHCR, tag eksplisit
  semuanya). Pemecah: image `bitnamilegacy/minio` di Docker Hub berhasil.
- Stack uji: `bitnamilegacy/minio server /bitnami/minio/data` (volume
  bernamed, port host 19000), bucket `uji` dibuat lewat `mc` di dalam
  container itu (entrypoint image `bitnamilegacy/minio-client` rusak —
  argumen pertama bukan subcommand `mc`).
- API sungguhan dijalankan (PORT=18080) dengan
  `BACKUP_ENDPOINT=http://localhost:19000` + kredensial MinIO; helper
  `pg_dump` palsu (`PG_DUMP_BIN`) menulis dump 39 byte.
- Hasil: `GET /api/cron/backup` → 200, objek `kos-20261208T020118.sql`
  terkonfirmasi di bucket via `mc ls`/`mc stat` (39B, ETag benar).
  Regresi kedua: objek berumur 20 hari (dibuat manual) dihapus oleh
  retensi; objek muda dipertahankan. Unggah + retensi jalur
  S3-sungguhan (`AmazonS3Builder` object_store) bekerja, bukan hanya
  `file://`.
- shortcut: verifikasi memakai helper pg_dump palsu, bukan `pg_dump`
  asli + DB produksi; upgrade bila menguji end-to-end penuh.

### Setup env produksi Vercel project `huni` (8 Des 2026)

- Project Vercel `huni` diverifikasi via CLI: Framework Preset
  **Container**, Root `.`, Git **Not connected** — deploy tetap hanya
  lewat CI (`deploy.yml`), sesuai keputusan awal. Link lokal `api/.vercel`
  diarahkan ke project `huni` (bukan `api` yang sempat salah terbuat);
  `api/.gitignore` menutup `.vercel` dan `.env*` agar tidak tercommit.
- Env Production diisi/diselaraskan dengan nama yang dibaca API Rust:
  `DATABASE_URL` (salinan `DB_URL` lama — hash identik), `DEMO_MODE=0`
  (bukan menyalin `APP_DEMO_MODE`; demo dimatikan sesuai keputusan pemilik),
  `PORT=8080` (nilai lama ter-sensor, dipaksa sesuai Dockerfile),
  `MIDTRANS_SERVER_KEY` + `MIDTRANS_IS_PRODUCTION=true` (keputusan
  pemilik: pakai produksi), `HUNI_LAMPIRAN_KUNCI` (32-byte acak baru),
  `HUNI_PUBLIC_URL=https://huni-gibran11.vercel.app`.
- Nilai `HUNI_PUBLIC_URL` sempat salah terisi `[SENSITIVE]` karena
  `env pull` menyensor `APP_URL` lama — diperbaiki ke URL aktual.
- SMTP Brevo dipasang setelah dua galat berurutan teratasi: kunci pertama
  yang dikirim bertipe API key (`xkeysib-`, 401/535), lalu kunci SMTP yang
  benar (`xsmtpsib-`) ditolak `525 Unauthorized IP` — IP blocking Brevo
  dimatikan oleh pemilik setelah didiagnosis. `AUTH LOGIN` ke
  `smtp-relay.brevo.com:587` membalas **235 Authentication succeeded**;
  enam env (`SMTP_HOST/PORT/TLS/USERNAME/PASSWORD`, `MAIL_FROM`) dipasang.
- Webhook Midtrans diisi pemilik di dashboard (Production):
  `https://huni-gibran11.vercel.app/api/webhook/midtrans`.
- Backup S3 **sengaja dilewati** (keputusan pemilik, layanan berbayar):
  cron `/api/cron/backup` akan membalas 503 "Backup belum dikonfigurasi"
  tiap malam tanpa efek lain. `CRON_SECRET` lama tetap terpasang.
- shortcut: nilai rahasia pernah melewati chat; rotasi SMTP key Brevo dan
  server key Midtrans dianjurkan setelah produksi stabil.

### Deploy produksi pertama yang benar (8 Des 2026)

- **Rantai perbaikan deploy** (semua ter-commit ke `main`):
  - `2118bf0`: hapus `--prebuilt` — `vercel build --prebuilt` tidak valid
    di CLI 68 (hanya `deploy --prebuilt`), dan Build Output API tidak
    mendukung image container.
  - `ada9b42`: cloud build + perbaikan Dockerfile — `cargo fetch` gagal
    karena manifest tanpa target saat hanya `Cargo.toml`/`Cargo.lock`
    yang tersalin; dibuat dummy `src/main.rs` lalu ditimpa sumber asli.
  - `846a56e`: deploy dikunci ke project `huni` via `VERCEL_ORG_ID`/
    `VERCEL_PROJECT_ID` — tanpa itu CLI membuat project baru per deploy;
    run `47933387176` sempat salah mendeploy ke project `api` (builder
    Rust, rustc 1.92, galat sqlx 0.9 butuh 1.94).
- **Insiden `DATABASE_URL=[SENSITIVE]`**: nilai env produksi berisi literal
  `[SENSITIVE]` — artefak sensor `vercel env pull` yang tersalin saat setup
  awal. Hash-check menyesatkan (dua nilai sensor identik). Runtime panic
  `Configuration(RelativeUrlWithoutBase)` di `src/lib.rs:77`. Pelajaran:
  jangan pernah salin nilai sensitive dari hasil `env pull`; Vercel API
  menolak decrypt nilai sensitive (`decrypt=true` → null).
- **Root cause koneksi Supabase**: host `db.*.supabase.co` hanya punya
  AAAA (IPv6) — runtime Vercel container tidak punya egress IPv6
  (`NetworkUnreachable` os error 101). Solusi: pooler Supabase
  `aws-1-ap-southeast-1.pooler.supabase.com` (IPv4, session mode 5432).
  Region ditemukan lewat geolocate AAAA record (Singapore) + brute-force
  auth psql lintas 23 region × aws-0/aws-1. Password DB direset pemilik
  (password lama ditolak); string baru diverifikasi konek: PostgreSQL
  17.12, 35 tabel di schema public.
- `27cec11` (redeploy env), `bfc1e5b` (DATABASE_URL pooler): deploy CI
  `47968560661` hijau — deployment `dpl_D2Akq2WJuu93aW9STmFUjwgYZ4WP`,
  container 45.62MB iad1, `/api/health` →
  `{"database":"ok","status":"ok","zona_waktu":"Asia/Jakarta"}`.
- **Deployment Protection dimatikan**: project sempat `ssoProtection:
  all_except_custom_domains` (halaman "Protected Deployment" menutup API
  publik). Direset via API `PATCH /v9/projects/:id` body
  `{"ssoProtection": null}`. `vercel promote` sukses — domain produksi
  `https://huni-gibran11.vercel.app` kini publik dan sehat.
- **Smoke test produksi** (`tests-e2e/smoke-produksi.sh`) menemukan 2 galat:
  1. Regex zona waktu script hanya cocok untuk JSON `json_encode` PHP
     (meng-escape `/`); `serde_json` tidak — pemeriksaan gagal pada
     respons yang benar. Pola diperbaiki `Asia\\?/Jakarta` (keduanya cocok).
  2. **Gap paritas Laravel nyata**: `SimulasiTanggal` Laravel selalu
     mengirim `X-Simulasi-Dipakai: true|false` (catatan repo
     `notes/pembayaran-verifikasi.md`), port Rust hanya mengirim saat demo
     aktif. `simulasi.rs` diperbaiki + regresi
     `header_simulasi_dipakai_selalu_dikirim` di `api/tests/skeleton.rs`.
     Commit `26bc1ad`; smoke test penuh hijau setelah redeploy.
- shortcut: pooler session mode (5432) dipakai untuk semua koneksi; bila
  muncul gejala prepared-statement/limit koneksi, naikkan ke transaction
  mode (6543) — tapi itu menuntut uji prepared statements sqlx ulang.
- **Uji email end-to-end produksi**: `POST /api/lupa-sandi` 200, tetapi
  log Vercel mencatat **`525 5.7.1 Unauthorized IP address`** — blocking
  IP untuk SMTP key Brevo aktif kembali; IP egress Vercel (container,
  NAT bersama, tidak statis) tidak terdaftar. Solusi di tangan pemilik:
  Brevo → Settings → Security → Authorized IPs → baris SMTP keys →
  **Deactivate blocking** (whitelisting IP tidak praktis untuk NAT
  Vercel; dokumentasi Brevo sendiri memperingatkan kasus containerized
  workload). Setelah dimatikan, ulangi lupa-sandi dan pastikan log bersih.
  **TERATASI audit ulang (8 Des):** email terkirim — lihat bagian audit ulang
  di bawah.
- shortcut: password SMTP pernah dikirim via chat dan ter-redaksi di
  catatan; nilai di Vercel tetap yang asli (AUTH 235 terverifikasi lebih
  awal). Rotasi SMTP key dianjurkan setelah produksi stabil.

### Audit ulang 8 Des 2026 (Brevo fixed, region sin1, produksi = `main`)

Audit penuh ulang setelah pemilik menonaktifkan IP blocking Brevo. Semua
verifikasi nyata, dijalankan terhadap produksi `https://huni-gibran11.vercel.app`.

- **Email produksi terkirim (525 teratasi)**: `POST /api/lupa-sandi` → 200.
  Log Vercel permintaan baru (requestId `qjh2c`, deployment `8579e55`) hanya
  level INFO tanpa warning SMTP — kode `email.rs` hanya log warning saat gagal,
  sukses diam. Percobaan ulang beberapa menit kemudian dibalas **429 rate
  limit** ("Coba lagi dalam 38 menit") — rate limiter mencatat permintaan
  pertama benar-benar dieksekusi, bukan sekadar respons sopan. Pemicu: pemilik
  mematikan Authorized-IP blocking pada SMTP key Brevo.
- **Region container sin1** (`5b64c3e`): temuan audit — container runtime
  Vercel default `iad1` (Washington DC) sementara pooler DB Supabase ada di
  `ap-southeast-1` (Singapura); tiap query membayar round-trip lintas benua.
  Hobby plan satu region: `"regions": ["sin1"]` di `api/vercel.json`. Boot log
  deployment baru `huni-bm6uxcyut` mencatat `"region":"sin1"` — terkonfirmasi.
- **Produksi = `main`**: CI + Deploy hijau untuk `26bc1ad`, `8579e55`, `5b64c3e`.
  Promote dua tahap: `dpl_HYHU51oXLUPNS6qisUFv5jwMg1ZC` (`8579e55`) lalu
  `dpl_DwnJfc8dpXkcHp2tNXwCpoPxoRAq` (`5b64c3e`, `huni-bm6uxcyut` — sin1).
  Smoke gate dijalankan sebelum tiap promote.
- **Smoke 10/10 LULUS** (`tests-e2e/smoke-produksi.sh`): health + DB ok + zona
  waktu, tiga akun demo ditolak (401), `X-Simulasi-Dipakai: false`, header
  simulasi tanggal tidak ada, CORS menolak origin asing. Dijalankan 3× (domain
  produksi, URL deployment sin1, domain produksi setelah promote `5b64c3e`).
- **Root `/` di domain Vercel 404 — sesuai rancangan, bukan bug**: hanya API
  yang dideploy di Vercel. SPA sengaja manual deploy di host target
  (`docker build -t huni-web ./web`, proxy same-origin nginx → CORS bebas),
  sesuai README §Deploy; job `web` di CI tetap membangun image sebagai gerbang.
- **Dokumen basi diperbaiki** (`5b64c3e`): README §Deploy dan `technical.md` §5
  masih menyebut `vercel build --prebuilt` (sudah dihapus dari workflow) —
  diperbarui ke alur aktual: cloud build + `--skip-domain` + promote setelah
  smoke. Tabel env README kini mencatat pooler IPv4 wajib untuk
  `DATABASE_URL` produksi (host `db.*` IPv6-only, Vercel tanpa egress IPv6).
- **Cron backup 503 tiap malam (19:00 UTC)**: disengaja — backup S3 dilewati
  sesuai keputusan (cron kontrak 17:05 & tagihan 17:10 tetap normal, tak ada
  efek lain).
- **Sisa tindakan pemilik** (di luar kode): rotasi password DB, SMTP key Brevo,
  Midtrans server key (semuanya pernah melewati chat); hapus project Vercel
  `api` yang salah buat (`prj_fF6n...`, tidak dipakai deploy mana pun).

### Tanam SPA ke container produksi (8 Des 2026)

Laporan pemilik: `https://huni-gibran11.vercel.app/` menjawab 404. Diagnosis:
deployment produksi memang hanya API (job deploy hanya `api/`), SPA tidak
pernah dipublikasikan (README lama: "publishing the SPA is still manual").
Tautan email `atur-sandi` (HUNI_PUBLIC_URL) ikut 404. Fakta tambahan: domain
Laravel lama `kos-kosan-rosy.vercel.app` kini juga menjawab API Rust (project
Vercel sama, deploy Rust menggantikan deployment Laravel 25 Nov) - ciri chrono
nanodetik di `/api/health`.

Perbaikan (pola Dockerfile.vercel Laravel - satu origin, tanpa CORS):

- `Dockerfile` baru di akar repo: tahap node bangun SPA + tahap rust bangun
  API, image akhir memuat keduanya; `HUNI_WEB_DIST=/app/web-dist`.
- `api/src/lib.rs`: `fallback_service(ServeDir + ServeFile index.html)` untuk
  SPA; tangkap `/api` dan `/api/{*sisa}` ke JSON 404 supaya rute API tak
  dikenal tidak jatuh ke index.html. Regresi
  `api_tak_dikenal_tetap_json_404` di `tests/skeleton.rs`.
- `vercel.json` pindah dari `api/` ke akar (deploy kini dari akar repo);
  `.vercelignore` baru mengecualikan `md-files`, `tests-e2e`, `api/target`,
  `**/node_modules`; `deploy.yml` tanpa `working-directory: api`.
- Terverifikasi lokal: `cargo test` hijau penuh; image dibangun; container
  uji menjawab `/` 200 HTML, `/api/health` 200 JSON, `/api/hamil-balik` 404
  JSON, `/atur-sandi` 200 HTML.


### Penyelesaian deploy: rename `api/` -> `server/` + promote (8 Des 2026)

Deploy pertama SPA-in-container (`b08124b`) gagal dua lapis:

- **VERCEL_TOKEN di GitHub secrets invalid** -> workflow Deploy gagal sebelum
  membangun apapun. Deploy CI mati sampai pemilik membuat token baru
  (dashboard Vercel -> Settings -> Tokens -> `gh secret set VERCEL_TOKEN`).
  Solusi sementara: deploy dari laptop (login CLI `gibranryvan2-4342`).
- **Deploy lokal dari akar repo: BUILD_FAILED** (`dpl_6SZ2iqdxBvZ...`,
  `huni-b1ttouxiz`). Image Docker sukses dibangun dan ter-push ke VCR, tapi
  setelahnya Vercel menjalankan `cargo build --bin akun --quiet --release`
  di `/vercel/path0` (tanpa Cargo.toml). Root cause: folder `api/` di akar
  deployment otomatis dibangun Vercel sebagai **serverless functions
  runtime Rust**; `akun.rs` alfabetis pertama jadi target biner. Deploy lama
  dari `api/` tak pernah kena karena `api/` adalah root deployment.

Fix (commit `5c2d88a`): rename `api/` -> `server/` (Vercel hanya menganggap
`api/` dan `public/` istimewa di akar). URL `/api/*` TIDAK berubah — routing
ada di dalam aplikasi axum. Menyentuh: Dockerfile (COPY path), ci.yml +
deploy.yml (working-directory, workspaces, path migrations), `.vercelignore`,
README. Terverifikasi lokal: `cargo test --test skeleton` 8 passed; image
dibangun; container uji `/` 200 HTML, `/api/health` 200 JSON,
`/api/hamil-balik` 404 JSON, `/atur-sandi` 200 HTML.

Hasil: deployment `huni-be5odmu8y` (`dpl_9i8GDCGLY...`) READY, smoke test
`tests-e2e/smoke-produksi.sh` LULUS 9/9 (health, zona waktu, demo mati,
simulasi tanggal, CORS), promote ke domain produksi sukses.
`https://huni-gibran11.vercel.app/` kini 200 HTML SPA (title "Huni -
Sistem Informasi Operasional"), `/api/health` 200 JSON database ok,
`/api/hamil-balik` 404 JSON, `/atur-sandi` 200 HTML. 404 selesai.

Sisa tindakan pemilik: buat token Vercel baru -> `gh secret set VERCEL_TOKEN
--repo ryry55/huni` supaya deploy CI hidup lagi (deploy laptop hanya
sementara).
