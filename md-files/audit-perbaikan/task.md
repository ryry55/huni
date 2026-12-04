# PR — Perbaikan hasil audit menyeluruh (3 Des 2026)

Status: **diimplementasi** di branch `perbaikan/audit` (satu PR, permintaan pemilik).

Audit menyeluruh 3 Des 2026 (report-only) menemukan 14 hal pada API, E2E, CI,
plus satu temuan web (`vite` bind semua antarmuka). PR ini menutup semuanya
tanpa mengubah bentuk respons atau pesan validasi Laravel — paritas tetap.

## Daftar perbaikan

### Jalur uang & keamanan

1. **`HUNI_LAMPIRAN_KUNCI` tidak lagi punya nilai cadangan publik.** Kunci HMAC
   kosong → 503 `"Endpoint lampiran belum dikonfigurasi. Setel HUNI_LAMPIRAN_KUNCI."`
   (pola `CRON_SECRET`). `hitung_sig`/`url_lampiran` kini fallible; tes unit
   membuktikan penolakannya.
2. **Satu jam WIB.** `tagihan::hari_ini()` mengembalikan tanggal Asia/Jakarta;
   salinan pribadi `hari_ini_wib()` di gateway/pembayaran/portal/tunggakan dan
   `Local::now()` di kontrak (2 titik) dihapus — semua memakai satu sumber.
3. **Token login kedaluwarsa.** Login menulis `expires_at = now() + 30 hari`;
   extractor menolak token lewat masa berlaku. Tes: token yang sudah lewat → 401.
4. **Limiter login tidak bocor.** Antrean kosong dibuang dari peta; saat peta
   >4096 kunci, entri yang seluruh kegagalannya sudah basi (1 jam) disapu.

### E2E & operasional

5. **`seed.sql` bergerbang.** `DO $$ ... RAISE EXCEPTION` kecuali nama database
   mengandung `test|demo|e2e` — menolak database produksi.
6. **Suite E2E bisa jalan.** Tangkapan layar ke `tests-e2e/tangkapan/` (dibuat
   rekursif, gitignored); pemanggil langsung memakai `simpanTangkapan()`.
7. **SPA punya jalur deploy.** Job `web` di `deploy.yml` membangun
   `web/Dockerfile` sebagai gerbang; README menyatakan deploy SPA masih manual.
8. **Aksi & izin CI.** Bump Dependabot `checkout` 7.0.1 dan `setup-node` 7.1.0
   dibawa ke PR ini; `permissions: contents: read` di tiga workflow.
9. **Deploy tidak senyap.** `$GITHUB_STEP_SUMMARY` mencatat alasan saat
   `VERCEL_TOKEN` kosong.
10. **`X-Forwarded-For` tidak dipercaya buta.** Hanya dibaca bila
    `HUNI_PERCAYA_PROXY` diset (produksi di belakang Vercel wajib menyetelnya).
    Tanpa env: IP dicatat "lokal" (perilaku Laravel TrustProxies default).
11. **Satu client HTTP.** `reqwest::Client` statis (`LazyLock`) di gateway,
    bukan satu pool+TLS baru per klik bayar-daring.
12. **Ekspor mati dihapus** dari `_cdp.mjs`: `teksCocok`, `bersihkanSurat`,
    `lapor`, `langkahModul`, `selesaiModul` (nol pemakai di 35 skrip).
13. **`cargo-audit` tidak dipasang ulang tiap Senin.** `audit.yml` memakai
    `Swatinem/rust-cache` (sudah dipin di `ci.yml`); install hanya bila binary
    tidak ada di cache.
14. **README E2E versi repo ini.** Prasyarat: API + web + database uji ber-seed
    + Chrome CDP + Mailpit — bukan `periksa.ps1`/`migrate:fresh`/compose Laravel.
15. **Vite tidak bind semua antarmuka secara bawaan.** Default `localhost`;
    demo LAN lewat `VITE_HOST=0.0.0.0`.

## Aturan tetap

- Pesan respons/validasi verbatim Laravel — tidak ada perubahan bentuk JSON.
- `cargo fmt --check`, `clippy -D warnings`, seluruh tes API + 19 tes web hijau.
- E2E: semua skrip dijalankan; kegagalan ditriase (skrip surat gagal karena
  SMTP belum ada — D9 `akun.rs`), bukan dipetunjuk-cocokkan.

## Verifikasi

- Tes baru: kunci lampiran kosong → 503; token kedaluwarsa → 401; perilaku
  limiter dan jam WIB tercakup tes yang ada.
- E2E lokal dijalankan pada stack: database uji ber-seed + API + Vite (proxy
  same-origin) + Chrome CDP + Mailpit.

## Hasil verifikasi E2E (4 Des 2026)

Setiap skrip diawali reset skema + seed dan proses API baru; profil browser
dibersihkan (localStorage/simulasi) antar-skrip.

- **Lulus penuh (26 skrip):** t1–t7, t18, t19, t20, aksesibilitas,
  anniversary, fase35, kerusakan, nama-kos, perangkat, api-skeleton,
  balapan-t4, balapan-t5, galat-muat, kartu-tabel, pembalik, qris,
  tata-letak, tiga-peran — dan **uji-pwa 26/26** terhadap `vite preview`
  (service worker hanya ada di build produksi).
- **Terhenti di kotak surat (8 skrip):** asap, r3, t9, t24, t25, t26, t27,
  t28. Seluruh langkah sebelum email lulus; aktivasi akun butuh SMTP yang
  belum diimplementasikan (D9). Bukan regresi kode.
- **Sebagian (1 skrip):** uji-proxy 3/5 — pemeriksaan pembatas IP lulus;
  dua pemeriksaan membaca log lewat `docker compose logs`, infrastruktur yang
  tidak ada di repo ini (API Rust juga belum menulis entri `permintaan.gagal`
  ala Laravel). Dicatat sebagai utang lingkungan.
- **CI smoke** (`uji-api-skeleton`) lolos lokal terhadap seed baru setelah
  ekspektasi `hari_denda` diselaraskan dengan R-03 (tenggang 7 → 3 hari
  denda dari 10 hari terlambat).

## Temuan saat suite E2E dijalankan (ditriase, bukan dipetunjuk-cocok)

Menjalankan seluruh skrip menemukan empat beda nyata; yang diperbaiki adalah
aplikasi/harness, bukan tesnya:

1. **`GET /kebijakan meta.kurang` menghitung tipe opsional.** `tarif.rs`
   melaporkan semua tipe, padahal gerbang penerbitan (`tagihan.rs`) dan audit
   penyiapan (`audit.rs`) hanya menuntut tiga: satuan_sewa, jatuh_tempo,
   denda. `pola_tagihan`/`tanggal_terbit` punya nilai cadangan (`billing.rs`).
   Kini `kurang`/`lengkap` = tiga tipe itu.
2. **Nama parameter URL lampiran.** Aplikasi memakai `exp`/`sig`, suite
   menuntut `expires`/`signature` (bentuk `temporarySignedRoute` Laravel).
   Diubah di `kerusakan.rs` — kontrak paritas menang atas catatan D3 lama.
3. **Foto tidak punya URL di daftar laporan.** `index` pemilik dan
   `index_penghuni` mengembalikan foto tanpa `url`, sehingga `<img :src>` di
   portal tidak punya sumber. Kini setiap item diberi URL bertanda tangan.
4. **Harness:** `uji-aksesibilitas` menghitung akar repo dua tingkat (warisan
   `docs/uji/`), fixture `qris-uji.png` tidak ikut pindah (dibuat ulang dengan
   segno), dan env E2E perlu `HUNI_PERCAYA_PROXY=1` serta `API_URL` lewat proxy
   same-origin (API tidak punya CORS).

Kegagalan yang memang lingkungan, bukan kode: skrip surat (`e2e-t25/t27/t28`
dan alur aktivasi di `e2e-t9/t24/t26/asap/r3`) tidak bisa lulus sampai SMTP
ada (D9), `uji-pwa` butuh build produksi (service worker), dan `uji-proxy`
membaca log lewat `docker compose logs` yang tidak ada di repo ini.

### Temuan lanjutan dari putaran kedua (juga diperbaiki di aplikasi)

5. **`X-Simulasi-Tanggal` belum diimplementasi.** SPA dan suite sudah memakai
   mode demo, tetapi API menulis `meta.simulasi: false` di semua respons.
   Modul `simulasi.rs` menambahkan task-local + middleware: hanya aktif bila
   `DEMO_MODE=1`, mengisi `meta.simulasi`/`tanggal_acuan`, dan mengirim
   `X-Simulasi-Dipakai: true` serta `X-Tanggal-Sistem`. SPA kini mengirim
   header itu di setiap permintaan lewat `sesi.panggil`.
6. **Filter `/tagihan` 500.** `WHERE 1=1` diikuti syarat tanpa `AND`
   (`syntax error at or near "t"`), sehingga semua daftar berfilter
   (`kontrak_id`, `periode`) kosong — termasuk isolasi penghuni.
7. **Seed demo tidak lengkap/keliru.** Dump hanya memuat 5 tabel; `fasilitas`
   (6) dan `aturan_kos` (4) tidak ada, denda tersimpan 50%/tenggang 3
   (padahal R-03 30%/7), dan `nama_kos` sudah terisi di tanggal yang sama
   sehingga tidak bisa ditimpa suite. Seed diperbaiki.
8. **Foto laporan di daftar kamar tanpa URL.** `kamar.rs` mengirim
   `laporan_terbuka.foto` sebagai `[]`; kini lampiran sebenarnya diagregasi
   dan diberi URL bertanda tangan seperti endpoint laporan.
9. **Balapan pembayaran (uang).** `SUM(jumlah)` dihitung di dalam SELECT yang
   sama dengan `FOR UPDATE`, sehingga snapshot-nya diambil sebelum lock
   menunggu — dua pembayaran serentak sama-sama melihat nol dan keduanya
   diterima. Jumlah kini dibaca di statement terpisah setelah lock didapat.
10. **A11y:** `.galat-bidang` (galat per medan) belum ber-`role="alert"`.
11. **Layar Kebijakan** menampilkan kode `tanggal_terbit` tanpa kalimat
    "Tagihan terbit tanggal N tiap bulan".
