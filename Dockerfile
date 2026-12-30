# syntax=docker/dockerfile:1
FROM ghcr.io/jdx/mise:debian AS frontend

WORKDIR /app

COPY mise.toml package.json ./
RUN mise trust && mise install node pnpm

COPY pnpm-lock.yaml ./
RUN --mount=type=cache,target=/root/.local/share/pnpm/store pnpm install --frozen-lockfile

COPY vite.config.ts tsconfig.json ./
COPY web ./web
RUN pnpm run build

FROM rust:1-trixie AS builder
ARG TARGETARCH

RUN apt-get update && \
    apt-get install -y --no-install-recommends cmake && \
    rm -rf /var/lib/apt/lists/*

WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY src ./src
COPY --from=frontend /app/dist ./dist

RUN --mount=type=cache,id=cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=cargo-git,target=/usr/local/cargo/git/db,sharing=locked \
    --mount=type=cache,id=cargo-target-${TARGETARCH},target=/app/target,sharing=locked \
    cargo build --release --locked --bin blip && \
    cp /app/target/release/blip /usr/local/bin/blip

FROM gcr.io/distroless/cc-debian13:nonroot

COPY --from=builder /usr/local/bin/blip /usr/local/bin/blip

USER 65532:65532
EXPOSE 8080

ENV BIND_ADDR=0.0.0.0:8080 \
    LOG_FORMAT=json

ENTRYPOINT ["/usr/local/bin/blip"]
