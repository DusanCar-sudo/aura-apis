# AURA APIS

[![CI](https://github.com/DusanCar-sudo/aura-apis/actions/workflows/ci.yml/badge.svg)](https://github.com/DusanCar-sudo/aura-apis/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

AURA APIS is a Rust desktop terminal workspace combining a native GPU-accelerated GUI (`egui`/`wgpu`) with a persistent Unix PTY holder, local JSON-RPC daemon, and scripting CLI.

## Architecture

| Crate | Role |
|---|---|
| `aura-holder` | Owns one PTY and its child process. Queues input with credit-based flow control and retains a bounded 2 MiB binary ring buffer. |
| `aura-core` | Local JSON-RPC daemon, tile metadata, and incremental OSC 7501 agent status parser. |
| `aura-cli` | Provides the `apis` scripting binary for creating, listing, writing to, and reading tiles. |
| `aura-theme` | Reserved for declarative theme manifests, style resolution, and registry client. |
| `aura-app` | Native desktop client (`eframe`/`egui`) with split panes, tabs, agent detection, Observer, inline images, and Theme Studio. |

```text
aura-app (desktop GUI)      aura-cli (`apis`)
         \                       /
          \____ aura-core ______/
                (JSON-RPC)
                    |
               aura-holder
              (PTY + 2 MiB ring)
```

## Screenshots

![AURA APIS terminal workspace with four panes](docs/images/terminal-workspace.png)

![Agent sidebar showing Codex, Antigravity, Hermes and Aura](docs/images/agent-sidebar.png)

## Quick Start

### Prerequisites

- Rust 1.89 or newer
- On Linux: `libxkbcommon-dev`, `libwayland-dev`, `libxcb-render0-dev`, `libxcb-shape0-dev`, `libxcb-xfixes0-dev`, `libgtk-3-dev`, `libssl-dev`, `pkg-config`

### Build & Test

```sh
cargo build --workspace
cargo test --workspace
```

To run the Unix-socket crash-and-reattach integration test:

```sh
cargo test -p aura-cli --test restart -- --ignored
```

### Run the Desktop App

```sh
cargo run -p aura-app
```

On Windows x64, run `AURA-APIS.exe` to start local Command Prompt panes via ConPTY.

### Run the Daemon & CLI

Start the daemon in one terminal:

```sh
target/debug/aura-core
```

Script tiles from another terminal:

```sh
target/debug/apis --skill
target/debug/apis tile create "$PWD" default shell
target/debug/apis tile list
target/debug/apis run TILE 'printf "hello\n"'
target/debug/apis read TILE
```

Replace `TILE` with the ID returned by `tile create`. Each read returns up to 64 KiB and prints byte offsets on stderr for incremental readers. Restarting `aura-core` in the same runtime directory reattaches to running holders.

## Configuration & Environment Variables

| Variable | Default | Description |
|---|---|---|
| `AURA_APIS_RUNTIME` | `$XDG_RUNTIME_DIR/aura-apis` | Runtime directory for daemon/holder Unix sockets (use a short, private, absolute path when `XDG_RUNTIME_DIR` is unavailable). |
| `AURA_APIS_KEYBINDINGS` | `$XDG_CONFIG_HOME/aura-apis/keybindings.toml` (Linux) / `%APPDATA%\aura-apis\keybindings.toml` (Windows) | Override path to the keybindings TOML file. |

Observer settings are stored in `$XDG_CONFIG_HOME/aura-apis/observer.toml` with owner-only (`0600`) permissions.

## Desktop Terminal Features

- **Panes & Layout:** Click a pane to type; right-click to split, zoom, rename, copy output, customize, or close. Restart exited shells directly from the pane menu.
- **Themes & Wallpapers:** Default Aura Signature palette with ten built-in palettes, label color presets with automatic contrast, **Theme Studio** for per-pane colors/fonts/backgrounds, and workspace wallpaper via **File → Workspace wallpaper**.
- **Active Agents:** Lower rail detects known agent programs (`claude`, `codex`, `aura`, `opencode`, `gemini`, `aider`, and others) on Linux and tracks OSC 7501 state updates (`working`, `blocked`, `done`, `idle`).
- **Observer:** Optional background summarizer that reads an agent pane once output pauses and posts a 1–2 sentence note. Supports local providers (Ollama, LM Studio) and cloud presets (OpenAI, Anthropic, Google Gemini, Kilo free cloud, or any OpenAI-compatible Custom endpoint).
- **Inline Images:** Accepts iTerm2 OSC 1337 inline images (PNG, JPEG, WebP) in normal shell screens. Install the helper with `install -Dm755 scripts/apis-image ~/.local/bin/apis-image` and run `apis-image /path/to/image.png`.
- **Clipboard & Drag-and-Drop:** Drag to select/copy, middle-click or `Ctrl+V`/`Ctrl+Shift+V` to paste text or images (images save to `~/.cache/aura-apis/pasted/` and insert their quoted path). Drop files onto a pane to insert their quoted path without executing. **Edit → Copy terminal output (all history)** copies the full scrollback.
- **Scroll & Keys:** Mouse wheel or `Shift+PageUp`/`Shift+PageDown` scrolls history (hold `Shift` in full-screen TUIs). `Alt+key`, `Ctrl+Left`/`Ctrl+Right`, and modified arrows follow standard terminal escape sequences.

Default keybindings (`keybindings.toml`, set to `""` to disable; reload with **Edit → Reload keybindings**):

```toml
[terminal]
new_tile = "Ctrl+Shift+N"
new_tab = "Ctrl+Shift+T"
copy = "Ctrl+Shift+C"
paste = "Ctrl+V"
split_right = "Ctrl+Shift+Right"
split_down = "Ctrl+Shift+Down"
zoom = "Ctrl+Shift+Z"
rename = "Ctrl+Shift+R"
close = "Ctrl+Shift+W"
```

## Install on Linux

### Systemd User Service (Arch Linux / AURA ADOS)

```sh
cargo build --release --workspace
install -Dm755 target/release/aura-core ~/.local/libexec/aura-apis/aura-core
install -Dm755 target/release/aura-holder ~/.local/libexec/aura-apis/aura-holder
install -Dm755 target/release/apis ~/.local/libexec/aura-apis/apis
install -Dm644 packaging/systemd/aura-apis.service ~/.config/systemd/user/aura-apis.service
systemctl --user daemon-reload
systemctl --user enable --now aura-apis.service
~/.local/libexec/aura-apis/apis ping
```

### Prebuilt Installer Bundle

With npm, Git, Rust, and native build dependencies installed:

```sh
npx --yes --allow-remote=root https://raw.githubusercontent.com/DusanCar-sudo/aura-apis/main/packaging/aura-desktop-installer-0.1.0.tgz all
```

Replace `all` with `apis`, `harness`, or `zeroframe` to install one app into `~/.local/bin`.

## Notes & Roadmap

- Desktop shells are currently owned by the desktop process and close with the window; daemon-managed shells created via `apis` persist across daemon restarts.
- The embedded Aura Harness view uses an in-tree stub when the external `harness-app` crate is not linked.
- Planned work: Windows named pipes, multiplexed subscriptions, layout operations, Git worktree/agent relationship integration, desktop attachment to the daemon, SSH, per-tile theme persistence, full Theme Studio, and Marketplace.

## Contributing

1. Run `cargo fmt --all -- --check`, `cargo test --workspace`, and `cargo clippy --workspace --all-targets -- -D warnings`.
2. Keep changes focused and include unit tests for parser, framing, or protocol changes.

## License

MIT License — see [LICENSE](LICENSE). The bundled [JetBrains Mono font](crates/aura-app/assets/JetBrainsMono-Regular.ttf) is distributed under the [SIL Open Font License](crates/aura-app/assets/JetBrainsMono-OFL.txt).
