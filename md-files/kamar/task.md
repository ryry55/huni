# Task: Kamar (PR #3)

First parity feature: the kamar master-data slice — CRUD kamar, read paths for
tarif/fasilitas context, and the audit trail Laravel writes on every change.
Drafted: 2026-12-01 · Spec: `functional.md` §kamar · Ask: `requirement.md` poin 3, 12 ·
Contract: `project_rpl/docs/produk/6_TOOLS_CONTRACTS.md` §4.1

## Goal

`/pemilik/kamar` becomes a real screen: the list loads from the Rust API, rooms can be
added and edited, duplicate numbers rejected with Laravel's wording, and every write
lands in `log_audit`. This is the pattern-setter for the remaining ~95 endpoints:
auth-extractor, peran/wewenang gates, KamarResource-shaped responses, audit in the same
transaction.

In scope (5 of the 14 "kamar & kerusakan" endpoints):

- `GET /api/kamar` — `peran:pemilik,pengelola`
- `GET /api/kamar/{kamar}` — `peran:pemilik,pengelola`
- `POST /api/kamar` — `wewenang:kelola_kamar`
- `PUT /api/kamar/{kamar}` — `wewenang:kelola_kamar`
- `GET /api/kamar/{kamar}/tarif-berlaku` — `peran:pemilik,pengelola`

Out of scope (their own PRs, same contract table): `/fasilitas` CRUD + `PUT
/kamar/{k}/fasilitas`, `/laporan-kerusakan*`, `/lampiran-kerusakan/{id}` (needs signed
URLs), `/tarif` + `/komponen-biaya` writes (usulan flow).

## Decisions

Drafted by the implementer on 2026-12-01, same standing delegation as the skeleton
("saya ikuti saja saran anda"). Any row can be overridden before merge.

| # | Question | Recommendation | Why |
|---|---|---|---|
| D1 | Gate implementation: middleware vs extractor? | One axum extractor `Pengguna` (resolves token → user, returns 401/403/403-wajib_ganti_sandi Laravel-shaped) + two helper fns `peran()`/`wewenang()` called at handler top | Laravel chains 3 middleware on every route; in axum one extractor is the idiomatic equivalent, and every future endpoint reuses it |
| D2 | Response shape source? | Hand-derive from `KamarResource.php` — each row carries `id, nomor, tipe, status_huni, catatan, penghuni, tarif_terakhir, fasilitas[], laporan_terbuka` with `whenLoaded` fields always present (SPA reads `k.laporan_terbuka` and `k.tarif_terakhir.nilai` directly) | The SPA is the parity gate and already reads these keys; a `null` value where Laravel sends an object breaks the screen silently |
| D3 | Validation errors shape? | `{ message, errors: { nomor: ["Nomor kamar sudah dipakai."] } }` 422, exactly `SimpanKamarRequest` messages + `23505` unique violation mapped to the same shape | SPA shows `galatPerBidang(e)` in the form; wording parity is the contract |
| D4 | Audit rows? | Yes, inside the same transaction: `kamar.tambah`/`kamar.ubah` with `nilai_baru` = the four fillable columns, diff-only `nilai_lama` on update | REV-DAT-05; the schema has `log_audit` and the parity contract includes `baca_audit` later |
| D5 | `PUT` with an open kerusakan report? | Yes: reject `status_huni` change with 422 "Kamar ini sedang diperbaiki…" (Laravel KamarController line 92) | Not our call — parity |
| D6 | `status_huni` allowed values on write? | `sometimes` + `in:kosong,terisi` (Laravel); `perbaikan` only set via the laporan-kerusakan flow, not by hand | Parity + the CHECK constraint in the baseline |
| D7 | Order of the list? | `ORDER BY nomor` (Laravel index()) | The SPA relies on it implicitly |
| D8 | Tests? | cargo integration tests (index shape, store+audit row, duplicate 422, put+diff audit, gate 401/403) + smoke script `uji-api-kamar.mjs` added to the CI smoke job | Same gate as the skeleton — API smoke in CI, CDP later |
| D9 | Branch? | `fitur/kamar` PR, merge by owner | Contract: one task.md = one PR, owner merges |

## Steps

1. `api/src/pengguna.rs` — the extractor + gates (D1). 
2. `api/src/kamar.rs` — 5 handlers, one SQL per handler, no ORM (D2, D3, D7). 
3. Audit insert inside the same tx (D4, D5, D6). 
4. `tests/kamar.rs` + extend `uji-api-skeleton.mjs` → renamed/added `uji-api-kamar.mjs` in CI smoke (D8). 
5. Prove the SPA screen: local stack + CDP check that the list renders and add-room works end-to-end. 

## Acceptance

- `cargo test` green, including new kamar tests, against the baseline schema.
- Smoke: login pemilik → `GET /kamar` 200 `data[]`; `POST /kamar` 201 + row in
  `log_audit`; duplicate → 422 "Nomor kamar sudah dipakai."; penghuni token → 403
  wording Laravel's; `PUT` diff audit only changed columns.
- SPA `/pemilik/kamar` renders the room list from the Rust API and "Tambah kamar"
  persists (proven in Chrome CDP).
- CI green on the PR.
