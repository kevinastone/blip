# syntax=docker/dockerfile:1
FROM rust:1-bookworm AS builder

WORKDIR /app

# Cache dependency compilation
COPY Cargo.toml Cargo.lock* ./
RUN mkdir -p src && \
    echo "fn main() {}" > src/main.rs && \
    cargo build --release && \
    rm -rf src

# Build final statically-templated binary
COPY src ./src
COPY templates ./templates
COPY static ./static
RUN touch src/main.rs && cargo build --release --locked || cargo build --release

FROM gcr.io/distroless/cc-debian12:nonroot

COPY --from=builder /app/target/release/blip /usr/local/bin/blip

USER 65532:65532
EXPOSE 8080

ENV BIND_ADDR=0.0.0.0:8080 \
    LOG_FORMAT=json

ENTRYPOINT ["/usr/local/bin/blip"]
