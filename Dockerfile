# syntax=docker/dockerfile:1
FROM rust:1-trixie AS builder

RUN apt-get update && \
    apt-get install -y --no-install-recommends cmake && \
    rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Cache dependency compilation
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && \
    touch src/lib.rs && \
    echo "fn main() {}" > src/main.rs && \
    cargo build --release --locked && \
    rm -rf src

# Build final statically-templated binary
COPY src ./src
COPY templates ./templates
COPY static ./static
RUN touch src/lib.rs src/main.rs && cargo build --release --locked --bin blip

FROM gcr.io/distroless/cc-debian13:nonroot

COPY --from=builder /app/target/release/blip /usr/local/bin/blip

USER 65532:65532
EXPOSE 8080

ENV BIND_ADDR=0.0.0.0:8080 \
    LOG_FORMAT=json

ENTRYPOINT ["/usr/local/bin/blip"]
