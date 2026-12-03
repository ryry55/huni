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

Kegagalan yang memang lingkungan, bukan kode: skrip surat (`e2e-t25/t27/t28`)
tidak bisa lulus sampai SMTP ada (D9), dan `uji-pwa` butuh build produksi
(service worker) — dijalankan terpisah terhadap `vite preview`.
