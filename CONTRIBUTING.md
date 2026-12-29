# Contributing to ForgeTerm

Thanks for contributing to ForgeTerm. This guide covers the workspace layout, local build and verification workflow, CI expectations, and code standards.

## Prerequisites

- **Rust toolchain**: `1.97.1` with `rustfmt` and `clippy` (matches CI in [`.github/workflows/check.yml`](.github/workflows/check.yml)).
- **Windows x64** (primary desktop target): PowerShell 7, MSVC toolchain, Visual Studio C++ Build Tools, and the Windows SDK.
- **Linux** (development / CI / remote agent):
  ```bash
  sudo apt-get update
  sudo apt-get install -y libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
    libxcb1-dev libfontconfig1-dev libasound2-dev libssl-dev libvulkan-dev libclang-dev
  ```
- **Static Linux agent builds**: `x86_64-unknown-linux-musl` target and `musl-tools`.

## Workspace Layout

The root [`Cargo.toml`](Cargo.toml) uses `resolver = "3"` with `members = ["crates/*"]` and excludes the vendored patches under `compat/` (`compat/xattr` and `compat/gpui`, wired in via `[patch.crates-io]`). All workspace crates use **Rust edition 2024**.

| Path | Package | Role |
| --- | --- | --- |
| `crates/app` | `forgeterm` | Desktop application entrypoint, views (`src/view/**`), settings, session orchestration |
| `crates/remote` | `forge-remote` | Host-side SSH/SFTP channels, remote file access, and agent protocol client |
| `crates/remote-agent` | `forge-remote-agent` | Headless Linux remote agent binary (in-place save, indexing, language/semantic services) |
| `crates/terminal` | `forge-terminal` | Terminal engine built around Alacritty core, PTY/ConPTY, and terminal state |
| `crates/tools` | `forge-tools` | Diagnostics, tooling integration, and shared helper modules (`protocol`, `language`) |
| `crates/project` | `forge-project` | Project root authorization, workspace discovery, and file/git metadata handling |
| `crates/ui` | `forge-ui` | Reusable GPUI UI primitives, styling helpers, and shared components |
| `crates/ctl` | `forgeterm-ctl` | Companion CLI control crate |
| `crates/editor` | `forge-editor` | Editor buffer and rendering logic |

Key supporting directories:

- `compat/xattr`, `compat/gpui` — local `[patch.crates-io]` overrides (do not modify unless required for upstream compatibility; `compat/gpui` carries the Windows DirectX `FLIP_DISCARD` + `ALLOW_TEARING` swapchain patch).
- `integrations/` — shell integration scripts (e.g., `ft`) and bash verification tests under `integrations/tests/`.
- `fuzz/` — standalone fuzzing crate with its own `fuzz/Cargo.toml` and `fuzz/Cargo.lock`.
- `DESIGN.md` — native desktop UI design specification (read before changing UI; see [`AGENTS.md`](AGENTS.md)).

## Build & Verification Workflow

### Cargo Profiles

Defined in [`Cargo.toml`](Cargo.toml):

- `dev` — `debug = 0`, `incremental = true`
- `release` — `lto = "thin"`, `strip = true`
- `fast-release` — inherits `release` with `lto = false`, `incremental = true`, `codegen-units = 16` (recommended for fast local UI/runtime iteration)

### Standard Checks

Run these before opening a pull request:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets --locked
cargo build --profile fast-release --locked -p forgeterm
```

CI ([`.github/workflows/check.yml`](.github/workflows/check.yml)) additionally runs:

- `cargo clippy --workspace --all-targets --locked -- -D warnings`
- `cargo build --release --locked -p forgeterm`
- `bash --noprofile --norc integrations/tests/forgeterm.bash` and `integrations/tests/ft.bash` (Linux)
- `./.github/page-timing.ps1` for settings page CPU timing in release mode (Windows)
- `cargo run --manifest-path fuzz/Cargo.toml --locked --release`
- `cargo audit --file Cargo.lock` and `cargo audit --file fuzz/Cargo.lock`

### Embedding the Linux Remote Agent (`FORGETERM_LINUX_AGENT`)

To embed a prebuilt static `forge-remote-agent` binary into the Windows `forgeterm` executable, set `FORGETERM_LINUX_AGENT` to the agent binary path when building `forgeterm`:

```bash
# On Linux (or WSL) with musl-tools and x86_64-unknown-linux-musl target installed:
cargo build --release --locked --target x86_64-unknown-linux-musl -p forge-remote-agent
strip target/x86_64-unknown-linux-musl/release/forge-remote-agent
```

```powershell
# On Windows:
$env:FORGETERM_LINUX_AGENT = (Resolve-Path ".\path\to\forge-remote-agent").Path
cargo build --release --locked -p forgeterm
```

### CI Release Workflow (`release-with-agent`)

Tag pushes matching `v*` (or manual `workflow_dispatch`) trigger [`release-with-agent`](.github/workflows/release.yml):

1. `linux-agent` (`ubuntu-24.04`) builds and strips the static `x86_64-unknown-linux-musl` `forge-remote-agent` binary and uploads it as an artifact.
2. `windows-app` (`windows-latest`) downloads that artifact, sets `FORGETERM_LINUX_AGENT`, builds `cargo build --release --locked -p forgeterm`, and uploads `dist/ForgeTerm.exe` with its SHA-256 hash.

## Code Standards

- **Rust edition 2024 & Clippy clean**: Keep the full workspace free of warnings under `cargo clippy --workspace --all-targets -- -D warnings` and formatted with `cargo fmt --all`.
- **Zero `.unwrap()` in UI/view code**: Strictly avoid `.unwrap()` in `crates/app/src/view/**` and `crates/ui/**`. Propagate errors with `Result`/`Option` handling or fall back gracefully so UI rendering and event handlers cannot panic.
- **Bounded IO and cancellation on `forge-remote-agent`**: All remote agent operations must enforce bounded reads/writes and respect cancellation so slow, stalled, or disconnected remote filesystems and subprocesses cannot hang or exhaust memory.
- **UI changes**: Read [`DESIGN.md`](DESIGN.md) before modifying ForgeTerm's interface and verify actual rendered layout/screenshots when touching views or styles (see [`AGENTS.md`](AGENTS.md)).
- **Scoped dependencies**: Do not update `Cargo.lock` or `compat/` patches unnecessarily. Keep lockfile changes intentional and pass `--locked` in verification commands.

## Licensing Notice for Maintainers

> **Action needed:** This repository is currently public **without a root `LICENSE` file**. Without an explicit license at the repository root, external contributors and users do not have clear permission to use, modify, or redistribute the source code.
>
> Once the repository owner selects a license (for example, dual-licensing under **`MIT OR Apache-2.0`** as is standard in the Rust ecosystem, or a single choice of MIT or Apache-2.0), add the corresponding root `LICENSE` file(s) and keep third-party attributions in [`docs/licenses/README.md`](docs/licenses/README.md) up to date. Do not commit a `LICENSE` file without the owner's explicit decision.
