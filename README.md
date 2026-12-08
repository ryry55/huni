# Huni

Kos management app — Rust (axum) API, Vue 3 SPA, PostgreSQL. Full parity with the
Laravel original (`project_rpl`): same database schema, same API paths and payloads,
same 101 endpoints, one kos per installation.

Huni is for the owner (and optional managers with eight per-capability grants) and
their tenants: rooms, facilities, damage reports, tenants, contracts, rates, policy,
invoices, payments, arrears, online payment, notifications, audit and the PDP portal.
The specs live in `md-files/` and are final: `requirement.md` → `functional.md` →
`technical.md` → `uix.md`, plus one `task.md` per feature with its decisions and
acceptance.

## Features

- Setup checklist (`/penyiapan`) that names what is still missing and what comes first.
- Rooms, facilities, damage reports with photo attachments (signed, time-limited URLs).
- Tenants and contracts; scheduled contracts become active daily at 00:05 WIB.
- Rates, cost components and policy: append-only history; managers propose, the owner
  approves or rejects within 7 days. Penalty preview uses the same calculator as invoices.
- Invoices: prorata first month, penalty (grace, cap), waive with reason, bulk publish,
  cancel. One invoice per contract+period, enforced by a partial unique index.
- Payments: cash/transfer/QRIS, verification as a note, reversing rows, arrears aging and
  CSV export. Status is always derived from `SUM(payments)`.
- Online payment via Midtrans Snap: one pending transaction per invoice, SHA512-checked
  webhook, money recorded only on settlement.
- Manager accounts and the closed list of eight capabilities; the owner alone decides
  rates, policy, bank accounts and penalties.
- Audit log (append-only at DB level), in-app notifications with per-channel settings,
  PDP consent, data view and account deletion that keeps the money records.
- Daily jobs (Asia/Jakarta): contracts 00:05, invoices 00:10, database backup 02:00.
  The backup is a deliberate improvement over the original: it goes to object storage
  (Cloudflare R2), not a container disk that disappears on restart.
- Installable PWA shell for the tenant portal.

## Run (local, verified recipe)

```
# 1. Database (one-off): fresh Postgres + baseline schema + demo seed
docker run -d --name huni-db -p 5433:5432 `
  -e POSTGRES_USER=huni -e POSTGRES_PASSWORD=huni -e POSTGRES_DB=huni_test `
  postgres:16-alpine
docker cp api/migrations/0001_baseline.sql huni-db:/baseline.sql
docker cp tests-e2e/seed.sql huni-db:/seed.sql
docker exec huni-db psql -U huni -d huni_test -v ON_ERROR_STOP=1 -f /baseline.sql
docker exec huni-db psql -U huni -d huni_test -v ON_ERROR_STOP=1 -f /seed.sql

# 2. API (listens on :8080)
cd api
$env:DATABASE_URL = "postgres://huni:huni@localhost:5433/huni_test"   # PowerShell
$env:APP_KEY = "base64:MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY="
cargo run

# 3. Web (listens on :5173, proxies /api to :8080)
cd web && npm install && npm run dev
```

Demo login: `pemilik@kos.test`, `pengelola@kos.test`, `penghuni@kos.test` —
password `password` for all (documented demo accounts, see SPEC). Set
`VITE_MODE_DEMO=true` to show the demo hint on the login screen.

## Environment

| Variable | Required | Purpose |
|---|---|---|
| `DATABASE_URL` | yes | PostgreSQL connection string. Production on Vercel must use the Supabase **IPv4 pooler** (`...pooler.supabase.com:5432`); the `db.*` hosts are IPv6-only and Vercel containers have no IPv6 egress |
| `APP_KEY` | yes | AES key for encrypted device credentials (`base64:` + 32 bytes) |
| `HUNI_LAMPIRAN_KUNCI` | production | HMAC key for damage-report photo URLs; empty means 503 |
| `HUNI_PERCAYA_PROXY` | behind proxy | set to `1` so `X-Forwarded-For` is trusted for login limiting; unset counts every caller as "lokal" |
| `PORT` | no | API port, default 8080 |
| `DEMO_MODE` | no | `1` exposes the demo date shift (`X-Simulasi-Tanggal`) |
| `CRON_SECRET` | deploy | Bearer secret for `/api/cron/*`; empty means 503 |
| `MIDTRANS_SERVER_KEY` | online pay | Midtrans server key; empty means 503 with an explanation |
| `MIDTRANS_IS_PRODUCTION` | no | `true` uses the production Snap host |
| `MIDTRANS_SNAP_URL` | no | override the Snap endpoint |
| `MIDTRANS_KEDALUWARSA_MENIT` | no | payment link lifetime, default 1440 |
| `SMTP_HOST` / `SMTP_PORT` | account email | SMTP server and port; default port 587 |
| `SMTP_TLS` | no | `starttls` (default), `tls`, or `none` for local Mailpit |
| `SMTP_USERNAME` / `SMTP_PASSWORD` | no | SMTP credentials; omit for unauthenticated SMTP |
| `MAIL_FROM` | account email | Sender mailbox, for example `Huni <noreply@example.com>` |
| `HUNI_PUBLIC_URL` | account email | Required public web URL used in activation/reset links |
| `BACKUP_BUCKET` / `BACKUP_ENDPOINT` | backup | S3-compatible bucket and endpoint (R2) |
| `BACKUP_ACCESS_KEY_ID` / `BACKUP_SECRET_ACCESS_KEY` | backup | R2 credentials |
| `BACKUP_REGION` | no | default `auto` |
| `BACKUP_SIMPAN_HARI` | no | retention in days, default 14 |
| `PG_DUMP_BIN` | no | `pg_dump` path; the API image installs `postgresql-client` |

## Tests

```
# API: unit + integration (needs DATABASE_URL and the loaded baseline+seed)
cd api && cargo test

# Web: eslint, vitest, production build
cd web && npm run lint && npm run test -- --run && npm run build

# API smoke against a running server
node tests-e2e/uji-api-skeleton.mjs        # API_URL=http://localhost:8080
```

`tests-e2e/` also holds the CDP browser scripts. They expect the SPA and API
running, a seeded test database, a local Chrome on port 9222, and Mailpit for the
email scripts — see `tests-e2e/README.md`. CI runs the API smoke, not the browser
suite.

## Deploy

CI (`.github/workflows/ci.yml`) is the only gate; `main` requires it green. Deploy
runs on push to `main` (`.github/workflows/deploy.yml`): Vercel cloud-builds the
**root `Dockerfile`** — one container that embeds the SPA (`/app/web-dist`, served
by axum's `ServeDir` fallback) and the API — with `vercel deploy --prod
--skip-domain`, pinned to the `huni` project, and prints the
new deployment URL. One origin, no CORS, and email links (`HUNI_PUBLIC_URL`)
point at a domain that serves the SPA too. The production domain only moves
after `npx vercel promote <url>` — run `tests-e2e/smoke-produksi.sh <url>` first;
that script is the promote gate. Set `VERCEL_TOKEN` to activate deploys; Vercel
cron reads the root `vercel.json`:

| Route | WIB | UTC |
|---|---|---|
| `/api/cron/kontrak` | 00:05 | `5 17 * * *` |
| `/api/cron/tagihan` | 00:10 | `10 17 * * *` |
| `/api/cron/backup` | 02:00 | `0 19 * * *` |

The SPA still builds standalone with `web/Dockerfile` (Vite → nginx, proxies
`/api`) for local demo use; production no longer needs it.

## Layout

```
md-files/            final specs + per-feature task.md (decisions, acceptance)
api/                 Rust (axum): routes, domain modules, tests, Dockerfile, vercel.json
web/                 Vue 3 SPA (views, komponen, style.css, PWA)
tests-e2e/           35 CDP browser scripts + _cdp.mjs harness + demo seed
.github/workflows/   ci.yml (gate), deploy.yml (Vercel), audit.yml (weekly)
```

Database tables and columns are Indonesian (they follow the original DFD); code and
specs are English. Money is whole rupiah (`numeric(14,0)` ↔ `i64`), integer arithmetic
only. "Today" comes from one clock that honours `DEMO_MODE`.
