# Huni

Operational information system for small kos (boarding houses, 5–30 rooms):
rent billing with correct prorata, capped late penalties, and monitored arrears — rebuilt in Rust.

- **Language:** Bahasa Indonesia (UI, docs written for the owner) · English (code, specs)
- **Stack:** Rust (axum) API · Vue 3 SPA · PostgreSQL (Supabase)
- **Method:** specs are living docs (`md-files/`), one `task.md` per feature, one PR per task
- **Docs map:** `md-files/requirement.md` → `functional.md` / `technical.md` / `uix.md` → `md-files/<feature>/task.md`

This is the successor of [`project_rpl`](https://github.com/ryry555/project_rpl)
(the Laravel original). The Laravel app stays live and serving users until this
rewrite reaches full parity (101 endpoints), then takes over.

**Status:** bootstrapping. PR #1 = `md-files/` baseline only, no code yet.
