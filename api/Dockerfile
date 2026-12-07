FROM rust:1.100-bookworm AS build
WORKDIR /app
# Manifest butuh target agar cargo fetch bisa parsing: dummy file + override.
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo 'fn main() {}' > src/main.rs \
    && cargo fetch \
    && rm -rf src
COPY src ./src
RUN touch src/main.rs && cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates postgresql-client \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /app/target/release/huni-api /usr/local/bin/huni-api
RUN useradd --system --uid 10001 --create-home huni
ENV PORT=8080
EXPOSE 8080
USER huni
CMD ["huni-api"]
