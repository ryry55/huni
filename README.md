# Huni

Kos management app — Rust (axum) rewrite of the Laravel original (`project_rpl`),
same product, same database schema, same 34 E2E scripts. Specs live in `md-files/`
(requirement → functional → technical → uix; one `task.md` per feature).

## Run (local)

```
# 1. Database: the old project's Postgres container, or any Postgres with the baseline schema
docker start kos-kosan-db-1                      # has schema + data from Laravel dev
psql "$DATABASE_URL" -f api/migrations/0001_baseline.sql   # fresh DB: schema only

# 2. API
cd api && DATABASE_URL="postgres://kos:kos@localhost:5432/kos" cargo run

# 3. Web
cd web && npm install && npm run dev             # /api proxied to localhost:8080

# 4. E2E
cd tests-e2e && node e2e-t27.mjs                 # login/activation script
```

## Layout

```
md-files/            specs + per-feature task.md
api/                 Rust (axum) — health, identitas-kos, login/logout/me so far
web/                 Vue 3 SPA, moved as-is from project_rpl
tests-e2e/           34 CDP browser scripts + _cdp.mjs harness
.github/workflows/   ci.yml (gate), deploy.yml (deploy)
```

Status: walking skeleton (PR #2). The 101-endpoint parity work starts after this.
