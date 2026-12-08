# ---------------------------------------------------------------------------
# SATU layanan produksi: API Rust + SPA Vue dalam satu container.
#
# Pola yang sama dengan Dockerfile.vercel Laravel (satu origin, /api dan
# halaman dilayani satu proses): tanpa CORS, tanpa dua cold start, tautan
# email (HUNI_PUBLIC_URL) menunjuk domain yang juga memuat SPA.
#
# Deploy Vercel dari AKAR repo (deploy.yml): context memuat server/ dan web/.
# ---------------------------------------------------------------------------

# --- Tahap 1: bangun SPA -----------------------------------------------------
FROM node:22-alpine AS spa

WORKDIR /app

# VITE_MODE_DEMO kosong (= produksi): petunjuk akun demo tidak dikirim.
COPY web/package.json web/package-lock.json* ./
RUN npm install --no-audit --no-fund

COPY web/ ./
RUN npm run build

# --- Tahap 2: bangun API ------------------------------------------------------
# Folder sumber bernama server/ (bukan api/): folder api/ di akar deployment
# otomatis dibangun Vercel sebagai serverless functions runtime Rust, dan
# gagal karena Cargo.toml tidak ada di akar (deploy #b08124b).
FROM rust:1.100-bookworm AS build

WORKDIR /app
# Manifest butuh target agar cargo fetch bisa parsing: dummy file + override.
COPY server/Cargo.toml server/Cargo.lock ./
RUN mkdir -p src && echo 'fn main() {}' > src/main.rs \
    && cargo fetch \
    && rm -rf src
COPY server/src ./src
RUN touch src/main.rs && cargo build --release

# --- Tahap 3: image akhir ----------------------------------------------------
FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates postgresql-client \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /app/target/release/huni-api /usr/local/bin/huni-api
COPY --from=spa /app/dist /app/web-dist

RUN useradd --system --uid 10001 --create-home huni
ENV PORT=8080 HUNI_WEB_DIST=/app/web-dist
EXPOSE 8080
USER huni
CMD ["huni-api"]
