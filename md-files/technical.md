# Technical Spec

How Huni (Rust rewrite) is built and deployed.
Last updated: 2026-12-03 · What it does: `functional.md` · Look and feel: `uix.md`

## 1. Stack

| Part | Choice |
|---|---|
| Database | PostgreSQL (Supabase) — the same database the Laravel original uses; schema reused via baseline dump, not rewritten |
| API | Rust + axum; sqlx for queries, compile-time checked against the live schema |
| Web app | Vue 3 SPA — moved as-is from the Laravel original, pointed at the Rust API |
| Auth | bearer tokens, three roles (pemilik / pengelola / penghuni) |
| E2E tests | the 34 CDP browser scripts moved as-is; `APP_URL`/`API_URL` point them at Rust |
| Deploy | Vercel container runtime, region sin1, same path as the Laravel original |
| CI | GitHub Actions — see §5 |

The rewrite implements the full 101-endpoint surface. The Laravel original
(`project_rpl`) stays live and serving users until the cutover, then is retired.

## 2. Repository

```
md-files/            requirement.md, functional.md, technical.md, uix.md;
                     <feature>/task.md for work in progress
api/                 Rust (axum): routes, extractors, domain, queries, tests
web/                 Vue 3 SPA (moved from project_rpl): views, komponen, style.css
tests-e2e/           34 CDP browser scripts + _cdp.mjs harness (moved as-is)
.github/workflows/   ci.yml (gate), deploy.yml (deploy after gate)
```

## 3. Database

**Reuse, don't rewrite.** The schema (26 tables, 48 migrations, 7 append-only triggers)
already guards the money rules at the DB level — unique indexes (R-02), append-only
triggers (R-06, R-07), CHECK constraints (policy shapes, payment sign/reversal).
The Rust rewrite connects to the same schema. `sqlx` prepare-time checking binds
queries to the real schema; a baseline dump (`api/migrations/0001_baseline.sql`)
recreates it for fresh test databases.

Tables and column names stay Indonesian (they follow the DFD the academic docs use):
`tagihan`, `pokok`, `denda`, `tunggakan`, `penghuni`, `kontrak`, `tarif_sewa`,
`kebijakan_kos`, `pembayaran`, `log_audit`, `perangkat`, ... Money columns are
`numeric(14,0)` mapped to Rust `i64` through the database type.

Derived, never stored: `denda` and `sisa` are computed from the frozen principal,
due date, frozen parameters and `SUM(pembayaran.jumlah)` at read time.

## 4. API surface

Full parity: the 101 endpoints of the Laravel original (`project_rpl` §7 and
`docs/produk/6_TOOLS_CONTRACTS.md`), same paths, same shapes, same status codes
(409 duplicate period, 422 named-missing-dimension, 404 for other people's data —
never 403, 202 for manager proposals, 401 without a word on bad webhook signatures).
That includes the setup checklist (`/penyiapan`), manager proposals, payment
verification, online payment and its webhook, and the cron entry route.

Layering mirrors the original's one rule: routes only translate (extract, call one
domain function, map to JSON); all rules live in domain modules — `Kalkulator`
(prorata) and `PenghitungDenda` (penalty) each exist in exactly one place.

Money in Rust: `i64` rupiah everywhere, integer arithmetic (`div_rem`), half-up
rounding explicit; no floats anywhere in a money path. Time: `Asia/Jakarta`,
`date` columns are plain dates, "today" comes from one `WaktuSistem` source that
honours `X-Simulasi-Tanggal` in demo mode.

Scheduled work (daily, Asia/Jakarta, order matters): contracts whose move-in date
has arrived become active at 00:05; publishing runs at 00:10; the backup runs at
02:00. The original ran two schedulers — an in-container `schedule:work` and
Vercel cron; the rewrite keeps one mechanism: Vercel cron calling a
secret-guarded route, the pattern the original's `vercel.json` already uses.
The backup is a deliberate improvement, not parity (owner decision, 1 Dec 2026):
the original wrote it to the container's own disk, where it evaporated on
restart; the rewrite writes to Cloudflare R2 (`backup/task.md` B1), 14-day
retention. `api/Dockerfile` installs `postgresql-client` so `pg_dump` exists in
the deploy image. A zero-byte dump is a failure, never an upload.

## 5. CI/CD

Strangler discipline: **nothing bypasses the gate.** Vercel git integration stays
off; only CI deploys.

- **PR gate** (`ci.yml`): rustfmt --check, clippy -D warnings, `cargo test` against
  a Postgres service container (baseline schema), eslint + vitest + build of `web/`,
  semgrep (security rules + secret detection), then the API smoke script against a
  locally-run Rust build. The 34 CDP scripts need a browser plus the SPA and stay a
  manual/cutover gate. Merge to `main` requires the CI jobs green.
- **Deploy** (`deploy.yml`): on push to `main`, after the same gate: Vercel cloud
  builds the API container (`vercel deploy --prod --skip-domain`, pinned to project
  `huni` via `VERCEL_ORG_ID`/`VERCEL_PROJECT_ID` — prebuilt local builds don't
  support container images). The production domain only moves on `vercel promote`
  after `tests-e2e/smoke-produksi.sh` passes. No other deploy path exists.
- **Weekly:** Dependabot (cargo, npm, actions) + scheduled `cargo audit`.
- Commit style: conventional (`feat:`, `fix:`, `docs:`). One `task.md` = one PR.

## 6. Conventions carried over

- Append-only tables are guarded by triggers, not by app discipline; the audit log
  may only be touched by the one PDP-anonymisation exception (`SET LOCAL`, one
  transaction, actor columns only).
- Isolation is a query filter at the source, not a frontend filter.
- Snapshot-at-publish beats references for anything an invoice was built from.
- Error mapping is part of the contract: `23505` → 409, `23514` → 422, missing
  row → 404, no-permission → 403.
- One kos per installation. English code, Indonesian domain vocabulary, one
  `WaktuSistem` for "today".
