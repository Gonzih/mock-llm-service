FROM rust:latest AS builder

WORKDIR /app

RUN apt-get update && apt-get install -y pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./

# Cache dependencies
RUN mkdir src && echo "fn main() {}" > src/main.rs
RUN cargo build --release
RUN rm -rf src

COPY src ./src

RUN touch src/main.rs && cargo build --release

# Runtime image
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*

WORKDIR /app

COPY --from=builder /app/target/release/mock-llm-service /app/mock-llm-service

ENV HOST=0.0.0.0
ENV PORT=8081
ENV DATA_DIR=/mnt/storage
ENV RUST_LOG=mock_llm_service=info,tower_http=info

EXPOSE 8081

CMD ["/app/mock-llm-service"]
