# syntax=docker/dockerfile:1
FROM rust:1-slim AS builder
WORKDIR /app

# Cache dependency compilation separately from the app's own source, so
# editing src/ doesn't force every dependency to rebuild.
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo "fn main() {}" > src/main.rs
RUN cargo build --release && rm -rf src

COPY migrations ./migrations
COPY src ./src
# Touch main.rs so cargo doesn't skip it due to the dummy build's mtime.
RUN touch src/main.rs && cargo build --release

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /app/target/release/treasury-router ./treasury-router
COPY migrations ./migrations

EXPOSE 8080
# SIGTERM (what `docker stop` sends) is handled for graceful shutdown -
# see shutdown_signal() in src/main.rs.
ENTRYPOINT ["./treasury-router"]
