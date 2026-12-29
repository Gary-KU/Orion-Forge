# `forge-remote-agent`

**v0.10.10** · On-demand, stdio-only remote companion binary for ForgeTerm (`edition = "2024"`, static-pie musl Linux `x86_64` binary ~5.0 MB).

`forge-remote-agent` executes one capability per non-interactive SSH `exec` channel over framed stdin/stdout. It opens **no listening sockets**, installs **no background daemons or services**, and performs **no shell interpolation**.

## Design Goals

- **Least privilege & zero persistence** — Runs strictly under the SSH user's permissions on demand and exits cleanly when done or idle.
- **Explicit capability separation** — Distinct stdio modes isolate read-only search, atomic save, language intelligence, project indexing, and toolchain installation.
- **Fail-closed validation** — Both client and agent enforce strict request/response schemas, visible relative paths, symlink rejection, bounded budgets, and cooperative cancellation.

## CLI Modes

The binary accepts **exactly one** operation flag (`src/main.rs`) and rejects missing, unknown, or extra arguments:

| Flag | Purpose | Notes |
|---|---|---|
| `--stdio` | One-shot read-only workspace text search | Framed JSON protocol v1 (16 KiB max request); closes on stdin hangup or extra byte. |
| `--save-stdio` | Explicitly confirmed atomic file replacement | `FTS1` handshake echoing exact cwd before content is sent; Linux 5.6+ `openat2` + `RENAME_EXCHANGE` with backup (600 s idle limit). |
| `--intel-stdio` | Single-snapshot language queries | CSS/SCSS/Less (Node LSP) and single-document C/C++ `clangd` queries (see [CLANGD.md](CLANGD.md)). |
| `--index-stdio` | Framed per-workspace project index & navigation RPC (v2) | Pins one physical project root per channel; supports text search, ctags, `clangd`/JDT LS pool, and legacy Git RPC. Server closes after 100 s idle (client retires at 90 s; LSP pool reaps idle servers at 930 s). |
| `--install-stdio` | Managed offline toolchain staging, verification, and removal | Separate `FTI1` protocol for `clangd`, JDT LS + JDK, and Universal Ctags. |

There is no `--version` flag, daemon mode, or interactive CLI.

## Security Boundaries

- **Path & FD confinement** — Validates physical paths with `symlink_metadata` + `canonicalize`, restricts operations to visible relative project paths (rejecting hidden segments, `..`, control/bidi characters, and symlinks), and opens files/directories with `O_NOFOLLOW | O_NONBLOCK` (plus `O_CLOEXEC` / `O_NOCTTY` on Linux opens).
- **Clean child process environments** — Spawns external tools (`clangd`, JDT LS, `ctags`, `git`) with `env_clear()` and only explicitly constructed, minimal environment variables.
- **Parent-death & privilege hardening (Linux)** — LSP child processes configure `PR_SET_PDEATHSIG(SIGKILL)` (with `getppid()` race check) and `PR_SET_NO_NEW_PRIVS` in `pre_exec` (`src/intel/pool/launch.rs`).
- **Landlock ABI ≥ 3 enforcement (Linux)** —
  - JDT LS and all descendant processes are restricted so file mutations (write, create, remove, rename, truncate) are confined to the process's private `0700` scratch directory and `/dev/null` (`src/intel/pool/launch.rs`).
  - External Git metadata queries use pinned-inode read-only Landlock rules plus `PR_SET_NO_NEW_PRIVS`, failing closed if ABI < 3 or `openat2` is unavailable (`src/git/command/landlock.rs`).
- **Strict `compile_commands.json` sanitization** — Streams databases in bounded windows (`MAX_DB = 2 GiB`, `MAX_ENTRY = 256 KiB`), never passes the original DB to `clangd`, never executes compiler drivers from entries, and rebuilds arguments in a private `0700` directory from an allowlist (`-I`, `-iquote`, `-isystem`, `-include`, `-imacros`, `-D`, `-U`, `-std=`, `--target=`; max 4,096 args). Runs `clangd` with `--enable-config=false`, `--clang-tidy=false`, `--header-insertion=never`, no `--query-driver`, and `--background-index=false` by default (never enabled for synthetic DBs).
- **Bounded budgets & cancellation** —
  - Text search: 256-byte query, 1 MiB/file, 100 hits max, 20 s scan deadline (30 s client timeout).
  - Atomic save: 1 MiB UTF-8 max per payload, no NUL bytes or private-key markers, strict ownership/mode checks, collaborative `flock`.
  - Document snapshots & ctags: 1 MiB max document/source (4 MiB for zero-build Java/Kotlin source reads to cover large AOSP files such as `View.java`), 128 MiB max ctags index, 100 hits max, cooperative deadline/cancel checks.
  - Sanitized compdb output: capped at 60,000 entries (2,500 when module-scoped; 8 s / 12 s build budgets).

> Run only under a dedicated unprivileged account on trusted repositories. Path checks and compiler-flag allowlists do not turn `clangd` or source parsing into a full OS sandbox.

## Indexing & Navigation Capabilities

- **C/C++ (`clangd` + fallbacks)**
  - Auto-discovers `compile_commands.json` at the project root or Soong paths (`out*/soong/development/ide/compdb/compile_commands.json`), automatically scoping databases larger than 64 MiB to the active module.
  - Synthesizes a bounded, module-scoped compile database in the private scratch directory when no real `compile_commands.json` is present (`src/intel/clang/database/synthesize.rs`).
  - Borrows same-language flags from nearby translation units for headers/uncompiled sources, and falls back to lightweight source scanning when LSP results are unavailable (`src/intel/fallback.rs`, `src/intel/impl_fallback.rs`).
- **Android Java / Kotlin**
  - **Zero-build fast jump** — Import/package resolution, syntax parsing, AOSP source-root discovery (including `frameworks/base/{core,graphics,services,telephony,media,location,wifi,nfc,opengl}`), and bounded fallback (`src/intel/java/{imports,syntax,roots,fallback}.rs`).
  - **Inheritance, receiver & chained-call resolution** — Bounded 3-hop superclass/interface chain fallback (cycle-guarded, max 24 reads), Java/Kotlin receiver-type inference for parameters/fields/locals/static calls (`view.setSelected()`, `painting.clear()`, `View.generateViewId()`, `super`/`this`), and multi-line fluent chained call return-type resolution (`bar.animate().translationY(...).withEndAction(...)` -> `ViewPropertyAnimator.java`, capped at 6 hops).
  - **AIDL / HIDL source penetration** — Resolves generated stub references (`Stub`, `Proxy`, `Default`, `asInterface`) back to real `.aidl` / `.hal` source definitions instead of `out/soong/.intermediates/` (`src/intel/java/aidl.rs`).
  - **Bidirectional JNI** — Jumps between Java/Kotlin `native` declarations and C/C++ implementations in both directions, including `JNINativeMethod` table rows (`src/intel/java/{jni_to_cpp,cpp_to_jni,dispatch}.rs`).
  - **JDT LS / Soong** — Optional full semantic server with classpath discovery, offline Gradle/Maven flags, memory-tuned JVM heap (`-Xmx1024m`), and Landlock ABI ≥ 3 write confinement (`src/intel/java/{classpath,jvm_tune}.rs`).
  - **Honest error reporting** — Preserves `Provider::Jdtls` when Java fast-path returns 0 hits, reports `ErrorCode::CompileEntryMissing` when a valid compdb exists without an entry, returns `ErrorCode::Other` on cancelled/corrupt ctags, and sanitizes/truncates all returned messages to ≤1,024 printable UTF-8 bytes.
- **Universal Ctags**
  - Bounded per-project symbol index stored under the user's cache directory, accepting numeric line addresses (patterns treated strictly as display text; ex addresses are never executed), capturing bounded `stderr` for loader errors (e.g. `GLIBC_`), and removing stale module entries when a rebuild yields 0 symbols.

## Dependencies

Workspace crates: `forge-project`, `forge-remote`, `forge-tools`.  
External crates (`Cargo.toml`): `serde` (derive), `serde_json`, `sha2` (`0.10.9`), `shlex` (`1.3`), `tempfile` (`3`), `url` (`2`), plus Linux-only `libc` (`0.2`) and `rustix` (`1.1`, features `fs`, `process`).

## Build & Test

Run from the workspace root:

```sh
# Unit and integration tests
cargo test -p forge-remote-agent

# clangd integration harness (set FORGETERM_TEST_CLANGD=/abs/path/to/clangd to add live clangd checks)
cargo test --locked -p forge-remote-agent --test intel_clang

# Static Linux x86_64 musl release binary
cargo build --release --locked --target x86_64-unknown-linux-musl -p forge-remote-agent
```

The musl artifact is written to `target/x86_64-unknown-linux-musl/release/forge-remote-agent`.
