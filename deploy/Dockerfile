# Multi-stage build for Raspberry Pi (linux/arm64) & linux/amd64
FROM node:22-slim AS web-builder
WORKDIR /src/web
COPY web/package.json web/package-lock.json* ./
RUN npm install
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS rust-builder
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY edge/ edge/
COPY relay/ relay/
COPY simulators/ simulators/
COPY cli/ cli/
RUN cargo build --release --bin opensolarpi --bin oscli --bin opensolar-sim

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /opt/opensolarpi
COPY --from=rust-builder /src/target/release/opensolarpi /usr/local/bin/opensolarpi
COPY --from=rust-builder /src/target/release/oscli /usr/local/bin/oscli
COPY --from=rust-builder /src/target/release/opensolar-sim /usr/local/bin/opensolar-sim
COPY --from=web-builder /src/web/build /opt/opensolarpi/web/build
COPY edge/profiles /opt/opensolarpi/profiles

ENV OPENSOLAR_BIND=0.0.0.0:8080
ENV OPENSOLAR_DB=/data/opensolarpi.db
ENV OPENSOLAR_PROFILES_DIR=/opt/opensolarpi/profiles
ENV OPENSOLAR_WEB_DIR=/opt/opensolarpi/web/build

VOLUME ["/data"]
EXPOSE 8080
ENTRYPOINT ["opensolarpi"]
