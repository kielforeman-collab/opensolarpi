FROM rust:1-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY edge/ edge/
COPY relay/ relay/
COPY simulators/ simulators/
COPY cli/ cli/
RUN cargo build --release --bin opensolar-relay

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /src/target/release/opensolar-relay /usr/local/bin/opensolar-relay
VOLUME ["/data"]
EXPOSE 8443
ENV RELAY_BIND=0.0.0.0:8443
ENV RELAY_DB=/data/relay.db
ENTRYPOINT ["/usr/local/bin/opensolar-relay"]
