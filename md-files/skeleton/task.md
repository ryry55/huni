# Task: Walking skeleton (PR #2)

First code in the repo: a thin end-to-end slice that runs, deploys, and gates —
proving the stack before the 101 endpoints.
Drafted: 2026-12-01 · Spec: `functional.md` · Ask: `requirement.md` poin 1–2, 29, 37

## Goal

Everything a feature needs already exists by the time the first real feature lands:
an axum server answering `/api/health` and `/api/identitas-kos`, login for two roles
(pemilik, penghuni) reading the existing schema, the Vue SPA moved in and pointed at
the Rust API, the 34 E2E scripts in place, and CI + deploy pipelines that run them.

Not in this PR: any billing logic, prorata, penalties, proposals, payments. One screen
per role is enough to prove the shell.

## Decisions

The owner delegated these decisions to the implementer's recommendation (2026-12-01,
"saya ikuti saja saran anda"). Each row records what was chosen and why.

| # | Question | Decision | Why |
|---|---|---|---|
| D1 | Test database: Supabase vs local container? | Local Docker container for dev + GitHub Actions Postgres service container; Supabase stays production-only | Laravel dev already ran on a local `postgres:16-alpine` container — same pattern; no secrets in CI; `DB_HOST=db` in the old `.env` confirms local dev never touched Supabase |
| D2 | Baseline schema dump source? | `pg_dump --schema-only` from the old project's container (`kos-kosan_db-1`, volume `kos-kosan_db-data`) → `api/migrations/0001_baseline.sql` | The live dev DB has the real 26 tables + 48 migrations + triggers; guarantees sqlx checks against the truth |
| D3 | Rust toolchain | rustup + stable, installed via winget | None present on the machine; standard Windows path |
| D4 | E2E in this PR | Move scripts + `_cdp.mjs` as-is; run only the login-related scripts in CI; the full 34 stay a later PR's gate | The full suite needs most endpoints to exist; running all 34 on a skeleton would be permanently red |
| D5 | What the skeleton proves | `/api/health` 200, `/api/identitas-kos` from DB, login as pemilik + penghuni (real bcrypt check against `users` table), SPA served, one screen per role | Auth touches schema + roles + SPA + E2E — the thinnest slice that crosses every layer |
| D6 | Branch protection | Add after `ci.yml` is green once on main | Protection without a working gate locks main with no merge path |
| D7 | Vercel project | Create at deploy time, same path as Laravel original, git integration OFF | Only CI deploys — strangler discipline |

## Steps

1. Rust scaffold: `api/` cargo project, axum, `/api/health`, sqlx pool against the
   baseline schema (D1/D2/D3). [done]
2. Move `web/` from `project_rpl` as-is; point its API base at the Rust server. [done]
3. Move `tests-e2e/` (34 scripts + `_cdp.mjs` + `skrip/` helpers) as-is (D4). [done]
4. `login` + `logout` + `/me` with bcrypt against the real `users` table; two demo
   accounts exist in the baseline seed. [done — Sanctum-compatible tokens (`id|random`,
   sha256 of the random part), Laravel response shapes, two-layer failure rate limiter]
5. CI: `.github/workflows/ci.yml` (fmt, clippy, test with Postgres service, eslint,
   vitest, build, semgrep) and `deploy.yml` (vercel build+deploy on main).
   [done — deploy skips cleanly until VERCEL_TOKEN exists; the CI "smoke" job runs
   `tests-e2e/uji-api-skeleton.mjs` instead of CDP scripts (D4); CDP-in-CI belongs to
   the E2E-parity PR]
6. Docs: README updated with run instructions. [done]

Deferred (deliberate, picked up by their feature PRs): login rate-limiter persists
across restarts (currently in-process), sqlx compile-time checked macros, session
cap (max 3 per account).


## Acceptance

- `cargo test` green with a Postgres container running the baseline schema. [4/4 green]
- `/api/health` → Laravel-shaped body, 503 + reason when DB down; `/api/identitas-kos`
  → kos name from policy ("Kos Melati" in the seed). [green locally + CI]
- Login as both demo roles through the SPA; one screen each. [proven in Chrome CDP:
  pemilik → /pemilik/kamar, penghuni → /penghuni, token stored, kos name rendered]
- `ci.yml` green on the PR; deploy workflow exists (first deploy may be wired later).
  [CI green on main 9f99437: API, Web, Semgrep, API smoke; deploy green-skip until
  VERCEL_TOKEN; branch protection active — the four jobs are required checks]
- No billing logic exists yet — proving that is this PR's job, not building it. [true]

Night notes (1 Dec 2026): Laravel's login response shapes were copied exactly from
`AuthController` + `UserResource` + `sesi.js` (data.token/data.user, meta gates,
`wewenang` list); tokens are Sanctum-compatible (`id|random`, sha256 of the random
part) so Laravel-issued tokens keep working after cutover. CI semgrep taught three
lessons, all applied: pin actions to SHAs, dependabot needs a cooldown, and demo-seed
bcrypt hashes (password "password") are not secrets — each justified in `.semgrepignore`.
