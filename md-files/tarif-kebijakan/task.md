# Task: Tarif, komponen biaya, kebijakan & usulan (PR #5)

Jalan uang: append-only rates/policies with the owner/manager dual-path (201
tetap langsung / 202 usulan), the 7-day approval queue, and denda preview.
Drafted: 2026-12-01 · Contract: `6_TOOLS_CONTRACTS.md` §4.2, §4.3, §11 (usulan)

## Goal

Pemilik menetapkan tarif/kebijakan/komponen (201); pengelola yang sama
endpoint-nya menghasilkan usulan (202) yang masuk antrean 7-hari; pemilik
menyetujui/menolak (alasan wajib). Pratinjau denda memakai kalkulator yang sama
dengan tagihan. Notifikasi (Surat) ditangguhkan ke PR notifikasi — baris
`notifications` ditulis bentuknya, pengiriman email menyusul.

Endpoint (10):

- `GET /api/tarif?kamar_id=` · `POST /api/tarif` — read peran, tulis wewenang `ubah_tarif`
- `GET /api/komponen-biaya?kamar_id=&berlaku_pada=` · `POST /api/komponen-biaya` — sama
- `GET /api/kebijakan?berlaku_pada=&kamar_id=` · `POST /api/kebijakan` — read peran, tulis `ubah_kebijakan`
- `GET /api/kebijakan/pratinjau-denda?pokok=&hari_terlambat=&berlaku_pada?=` — read peran
- `GET /api/usulan?status=` — peran pemilik|pengelola (pengelola hanya miliknya)
- `POST /api/usulan/{usulan}/setujui` · `POST /api/usulan/{usulan}/tolak` — **peran:pemilik** (yang boleh mengusulkan tidak boleh memutuskan usulannya sendiri)
- (`GET /api/kamar/{kamar}/tarif-berlaku` sudah ada dari PR #15; `periode=` param ditambahkan di sini)

## Decisions

Delegasi berdiri. Rekomendasi:

| # | Question | Recommendation | Why |
|---|---|---|---|
| D1 | Dual-path 201/202 di mana? | Satu handler per endpoint: `if peran == pemilik → tulis baris 201; else → tulis usulan 202` — persis Laravel | Niatnya satu endpoint; memisahkan = dua jalan ke angka uang, satu pasti lupa diperiksa |
| D2 | Kedaluwarsa usulan? | `kedaluwarsa_pada = now() + 7 hari` saat diajukan; diperiksa **saat diputuskan**, bukan cron; sudah-diputuskan/kedaluwarsa → **409** (bukan 422 — kiriman benar, keadaan berubah) | PemutusUsulan |
| D3 | Setujui gagal 23505? | 409 pesan Laravel, usulan **tetap menunggu** (tidak ditutup) — pengelola mengajukan ulang | PemutusUsulan #2 |
| D4 | Menyetujui = menulis baris lewat jalur yang sama dengan pemilik langsung, tapi aksi audit `*.setujui` | `tarif.setujui`, `kebijakan.setujui`, `komponen.setujui`; usul tercatat `*.usul` saat diajukan | JenisUsulan |
| D5 | Antrean pengelola? | `diajukan_oleh = user` filter; `jumlah_menunggu` dari cakupan sama (bukan seluruh tabel — bocor rekan) | UsulanController::index |
| D6 | Matriks kolom wajib kebijakan? | Hardcode dari `PilihanKebijakan::kolomAngka` (wajib + terlarang per tipe+nilai) dan kirim `meta.pilihan`, `meta.kolom`, `meta.label_tipe`, `meta.tipe_global`, `meta.tipe_teks`, `meta.maks_teks`, `meta.boleh_menetapkan` | Layar memakai meta ini; kolom tak relevan yang tetap dikirim → 422 |
| D7 | Pratinjau denda? | Port `Kalkulator` (4 bentuk denda, half-up, plafon, tenggang) ke `api/src/billing.rs` — dipakai R-01 nanti | Satu sumber angka; salinan JS dilarang |
| D8 | Notifikasi? | Tulis baris `notifications` (judul/pesan/tautan/penerima) dalam tx; **pengiriman email deferred** ke PR notifikasi | Pemberitahu::dalamTransaksi vs setelahTransaksi |
| D9 | `periode=` tarif-berlaku? | `date_format:Y-m-d`, `startOfMonth`, 404 pesan Laravel bila tak ada | TarifController::berlaku |
| D10 | Tipe usulan? | `tarif`, `kebijakan`, `komponen` — CHECK database | UsulanPerubahan |

## Steps

1. `api/src/kebijakan.rs` — PilihanKebijakan port (menu, kolomAngka, label).
2. `api/src/billing.rs` — Kalkulator denda (pratinjau + fondasi R-01).
3. `api/src/usulan.rs` — PengajuUsulan + PemutusUsulan port (FOR UPDATE, 409).
4. `api/src/tarif.rs` + `komponen.rs` + `kebijakan.rs` handlers (dual-path).
5. Router + tes + smoke + CDP (layar Kebijakan/Tarif/Persetujuan).

## Acceptance

- Pemilik `POST /tarif` → 201 `meta.diajukan=false`; pengelola → 202 `meta.diajukan=true` + baris usulan + audit `tarif.usul`; 23505 → 422 pesan Laravel.
- `GET /usulan` pengelola hanya miliknya; `jumlah_menunggu` cakupan sama.
- `setujui` menulis baris + `*.setujui` + usulan `disetujui`; kedaluwarsa/diputuskan → 409; `tolak` tanpa alasan → 422.
- Pratinjau denda: 4 bentuk, plafon null untuk nominal tetap, kebijakan belum ada → `data:null meta.alasan`.
- Kebijakan: kolom tak relevan dikirim → 422; `meta` lengkap; tipe global menolak `kamar_id`.
- CI hijau di PR (base: fitur/kamar-kerusakan).
