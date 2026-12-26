# Contributing to AURA APIS

Thanks for contributing. AURA APIS is a Rust workspace (`aura-core`, `aura-holder`, `aura-cli`, `aura-theme`, `aura-app`).

## Before Opening a PR

Run these checks locally:

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

On Unix hosts that allow Unix-domain socket binding, also run the daemon crash-and-reattach integration test:

```sh
cargo test -p aura-cli --test restart -- --ignored
```

## Guidelines

- Keep commits small and focused.
- Pair behavior changes in protocol, framing, or OSC parsing with unit tests.
- Avoid hardcoded machine-specific paths in `Cargo.toml` or source code.
- Never commit API keys or `.env` files.
