FROM rust:1-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --home-dir /var/lib/grok-nextcloud grok
COPY --from=builder /src/target/release/grok-nextcloud /usr/local/bin/grok-nextcloud
USER grok
ENV GROK_NEXTCLOUD_HOME=/var/lib/grok-nextcloud
EXPOSE 17375
ENTRYPOINT ["grok-nextcloud"]
CMD ["serve", "--bind", "0.0.0.0", "--port", "17375"]
