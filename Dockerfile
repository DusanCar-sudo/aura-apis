FROM rust:1.89-bookworm AS builder

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/aura-core crates/aura-core
COPY crates/aura-holder crates/aura-holder
COPY crates/aura-cli crates/aura-cli
COPY crates/aura-theme crates/aura-theme
COPY crates/aura-app/Cargo.toml crates/aura-app/Cargo.toml

# Build only the headless daemon, holder, and CLI binaries.
# The GUI client (aura-app) requires a display server (X11/Wayland) and GPU.
RUN mkdir -p crates/aura-app/src && printf 'fn main() {}\n' > crates/aura-app/src/main.rs \
    && cargo build --release -p aura-core -p aura-holder -p aura-cli

FROM debian:bookworm-slim AS runtime

RUN useradd --create-home --shell /bin/sh aura \
    && mkdir -p /run/aura-apis \
    && chown aura:aura /run/aura-apis \
    && chmod 0700 /run/aura-apis

COPY --from=builder /src/target/release/aura-core /usr/local/bin/aura-core
COPY --from=builder /src/target/release/aura-holder /usr/local/bin/aura-holder
COPY --from=builder /src/target/release/apis /usr/local/bin/apis

ENV AURA_APIS_RUNTIME=/run/aura-apis
USER aura
WORKDIR /home/aura

CMD ["aura-core"]
