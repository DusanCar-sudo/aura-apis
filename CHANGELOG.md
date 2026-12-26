# Changelog

All notable changes to AURA APIS are recorded here.

## Unreleased

- Added GitHub Actions CI (`cargo fmt --check`, `cargo check`, `cargo test`, `cargo clippy -- -D warnings`).
- Added Dependabot configuration for weekly Cargo updates and `rustfmt.toml`.
- Added unit tests for OSC 7501 status parsing (`aura-core`) and frame bounds/EOF handling (`aura-holder`).
- Replaced the hardcoded local `harness-app` path dependency in `aura-app` with an in-tree stub so the workspace builds from a fresh clone.
- Added multi-stage `Dockerfile`, `docker-compose.yml`, and `.dockerignore` for the headless `aura-core` + `aura-holder` + `apis` stack.
- Redesigned `README.md` and added `CONTRIBUTING.md` and `CHANGELOG.md`.

## 0.3.0

- Added embedded Aura Harness view and `File -> Launch Aura Harness`.
- Added Observer sidebar chat, OSD/Telegram notifications, gateway stats integration, and NVIDIA NIM preset.
