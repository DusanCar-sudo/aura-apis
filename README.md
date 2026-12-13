# AURA APIS

AURA APIS is a Rust desktop terminal workspace under development. The current
workspace includes a native desktop terminal, a Unix PTY holder, a daemon and a scripting CLI.

| Crate | Role |
|---|---|
| aura-holder | Owns one PTY and its child process. Queues input and retains a bounded binary ring of output. |
| aura-core | Owns local JSON-RPC, tile metadata and incremental agent status. |
| aura-cli | Provides the `apis` scripting binary. |
| aura-theme | Reserved for declarative manifests, style resolution and the registry client. |
| aura-app | Native GPU desktop client with a local shell per pane. |

## Screenshots

![AURA APIS terminal workspace with four panes](docs/images/terminal-workspace.png)

![Agent sidebar showing Codex, Antigravity, Hermes and Aura](docs/images/agent-sidebar.png)

## Install Aura desktop apps on Linux

With npm, Git, Rust and the native build dependencies installed, run the following to build APIS, Aura Harness and ZEROFRAME for your user. Allow disk space for a release build.

```sh
npx --yes --allow-remote=root https://raw.githubusercontent.com/DusanCar-sudo/aura-apis/main/packaging/aura-desktop-installer-0.1.0.tgz all
```

Replace `all` with `apis`, `harness` or `zeroframe` to install one app. Launch the apps from `~/.local/bin`.

## Run locally

Use Rust 1.89 or newer on Unix. Build all workspace packages to place the daemon
and holder binaries together. The default runtime directory is
`$XDG_RUNTIME_DIR/aura-apis`. Where `XDG_RUNTIME_DIR` is unavailable, use
`AURA_APIS_RUNTIME` with an absolute, private directory and a short path.

```sh
cargo build --workspace
target/debug/aura-core
```

From a second terminal in the project directory:

```sh
target/debug/apis --skill
target/debug/apis tile create "$PWD" default shell
target/debug/apis tile list
target/debug/apis run TILE 'printf "hello\n"'
target/debug/apis read TILE
```

Replace `TILE` with the ID returned by `tile create`. Start the daemon again in
the same runtime directory to reconnect to holders. Keep that directory while
holders are running. The retention window is 2 MiB per tile. Each read returns
up to 64 KiB and emits the byte offsets on stderr for incremental readers.

Run `cargo test --workspace` for framing, credit bounds and incremental OSC
parsing. Run `cargo test -p aura-cli --test restart -- --ignored` to exercise
a daemon crash and reattachment on a host that permits Unix-domain socket
binding.

## Remaining phases

Phase 1 still needs Windows named pipes, multiplexed subscriptions, layout
operations and Git worktree and agent relationship integration. Desktop attachment to the daemon, SSH, per-tile theme persistence, full Theme Studio and Marketplace are pending.

## Arch Linux and AURA ADOS

The Linux daemon can run as a systemd user service. Build the workspace, then
install the three binaries together in a dedicated directory. This keeps the
AURA APIS CLI separate from any existing `apis` on your PATH.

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

The service restarts the daemon independently of the holders. Its default
runtime directory lives under the Linux user session and is intended for
reattachment within that session. Holder survival across logout or reboot is
outside this setup.


## Desktop terminal

Aura Signature is the default logo-inspired palette. The left rail follows the
focused pane’s palette, and tabs with a chosen label color retain that color.

Run `cargo run -p aura-app` from the workspace on Arch Linux. On Windows x64,
open `AURA-APIS.exe` to start local Command Prompt panes using ConPTY. Click a
pane to type commands, or right-click it to split, zoom, rename, copy output,
customize, or close it. Each pane starts its own shell and defaults to JetBrains Mono. A shell that has exited
can be restarted from the pane menu.

The left rail supports tab selection, resizing, and compact mode. Agents that
emit OSC 7501 show their status in the workspace and the attention drawer.
Theme Studio edits the selected pane’s colors, fonts, and background image.

The lower rail lists **Active agents**: every pane running a known agent
program (claude, codex, aura, opencode, gemini, aider and others) or reporting
an OSC 7501 state. Click one to jump to its pane. Detection reads the process
tree under each pane's shell, so it works on Linux only.

**Observer** is a model that reads each agent pane once its output pauses and
posts a one or two sentence note under that agent. Open **Observer: OFF/ON** in
the lower rail to switch it on and pick a provider. Ollama and LM Studio keep
it local-only; OpenAI, Anthropic, Google Gemini and **Kilo (free cloud)** use
the internet — the Kilo preset hits the Kilo gateway's `:free` models, which
need only a free kilo.ai account token and are rate-limited per IP. **Custom**
speaks the OpenAI chat format. Settings are saved to `$XDG_CONFIG_HOME/aura-apis/observer.toml`
(`~/.config/aura-apis/observer.toml` by default) with owner-only permissions,
including the API key. The visible text of agent panes is sent to the chosen
endpoint.

Desktop shells are currently owned by the desktop process and end when the
window closes. Daemon-managed shells created through `apis` support separate
reattachment.

In the pane menu, **Theme** applies one of ten palettes. **Theme + label
combo** also applies a matching title color. **Rename pane** and **Pane label
color** open the title editor with a color picker and color presets. Label text
automatically uses black or white for contrast.

Use **File → Workspace wallpaper** to choose a local PNG, JPEG or WebP image
for the full workspace behind the panes. **Customize tile** offers a separate
image for an individual pane. Both support opacity and removal. The **Edit**
and **View** menus provide pane actions and workspace display controls.


### Clipboard and keybindings

Drag across terminal text to select and copy it to the system clipboard.
The mouse wheel keeps an active selection, so you can scroll while selecting.
Middle-click a pane to paste into it, press Ctrl+V or Ctrl+Shift+V in the
active pane, or right-click the pane and choose **Paste**.
Ctrl+Shift+C copies the current selection and Ctrl+C interrupts the shell.
Use the mouse wheel over a terminal or Shift+PageUp and Shift+PageDown to
scroll through shell history. Full-screen terminal programs receive wheel input.

Alt+key is sent to the shell as Escape followed by that key (Alt+B, Alt+F,
Alt+.), Alt+arrows and Ctrl+Shift+arrows use the standard modified-key codes,
and Ctrl+Left and Ctrl+Right move by word in bash and zsh. Shortcuts your
window manager reserves, such as Alt+Tab, never reach the app.

Drop a file from a file manager onto a pane to insert its path, quoted for the
shell. Nothing runs until you press Enter.

The app creates `$XDG_CONFIG_HOME/aura-apis/keybindings.toml` on Linux
(`~/.config/aura-apis/keybindings.toml` by default), or
`%APPDATA%\aura-apis\keybindings.toml` on Windows. Set
`AURA_APIS_KEYBINDINGS` to use a different file. Open **Edit → Keybindings**
to see the file path, and use **Edit → Reload keybindings** after editing.
Set a value to an empty string to disable it.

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

## License

AURA APIS is available under the [MIT License](LICENSE). The bundled
[JetBrains Mono font](crates/aura-app/assets/JetBrainsMono-Regular.ttf) is
distributed under the [SIL Open Font License](crates/aura-app/assets/JetBrainsMono-OFL.txt).
