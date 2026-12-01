# Huni

Kos management app — Rust (axum) rewrite of the Laravel original (`project_rpl`),
same product, same database schema, same 34 E2E scripts. Specs live in `md-files/`
(requirement → functional → technical → uix; one `task.md` per feature).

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
cargo run

# 3. Web (listens on :5173, proxies /api to :8080)
cd web && npm install && npm run dev
```

Demo login: `pemilik@kos.test`, `pengelola@kos.test`, `penghuni@kos.test` —
password `password` for all (documented demo accounts, see SPEC).

Tests: `cargo test` in `api/` with `DATABASE_URL` set; `npm run periksa` in `web/`;
API smoke: `node tests-e2e/uji-api-skeleton.mjs` with the API running.

## Layout

```
md-files/            specs + per-feature task.md
api/                 Rust (axum) — health, identitas-kos, login/logout/me so far
web/                 Vue 3 SPA, moved as-is from project_rpl
tests-e2e/           34 CDP browser scripts + _cdp.mjs harness + demo seed
.github/workflows/   ci.yml (gate), deploy.yml (deploy), audit.yml (weekly)
```

## CI/CD

`main` is protected: the four CI jobs (API, Web, Semgrep, API smoke) must pass.
Deploy runs on every push to `main` but skips with a message until the
`VERCEL_TOKEN` secret exists — `gh secret set VERCEL_TOKEN` activates it.
Dependabot updates weekly (cargo, npm, actions) with a 7-day cooldown.

Status: walking skeleton done (PR #2). The 101-endpoint parity work starts next —
one `task.md` per feature, one PR per `task.md`.
