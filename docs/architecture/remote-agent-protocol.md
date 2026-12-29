# Remote Agent Protocol (`--index-stdio`)

Concise architecture reference for the framed per-workspace SSH RPC protocol implemented in `crates/remote-agent/src/index.rs`, `crates/remote-agent/src/main.rs`, `crates/remote/src/index_error.rs`, `crates/tools/src/transport.rs`, and `crates/remote-agent/src/intel/java/dispatch.rs`.

## Transport & Pipe Lifecycle

- **Invocation**: Launched over an SSH `exec` channel as `~/.local/bin/forge-remote-agent --index-stdio` (one operation flag per process; no TCP listener and no shell interpolation).
  - Native SSH exec (`forge_remote::native_ssh::open_exec_tool`, 8 s timeout) is tried first, falling back to spawning the configured SSH `ToolProcess`.
  - Other agent modes (`--stdio`, `--save-stdio`, `--intel-stdio`, `--install-stdio`) use separate exec channels.
- **Framing** (`forge_tools::transport::{read_frame, write_frame}`): Bidirectional `Content-Length: <bytes>\r\n\r\n<json>` framing over `stdin`/`stdout`.
  - Header limit: `8192` bytes (`8 KiB`); rejects duplicate or non-digit `Content-Length`.
  - Frame limit: `MAX_FRAME = 4 MiB` (`1..=4 * 1024 * 1024`); client additionally caps raw reply payloads at `1 MiB` (`1024 * 1024`).
- **Concurrency & Idle Eviction**:
  - Strictly one outstanding request per pipe (`mpsc::sync_channel(1)` on the server).
  - Separate client slots keep warm language-server pools isolated:
    - `index_link` (`PipeKind::Index`) for probe, build, outline, fuzzy, definition, and navigation.
    - `git_link` (`PipeKind::Git`) for `Git`, `GitAt`, `GitInspect`, `GitWithLink`.
    - One-shot pipe (`PipeKind::Search`) for `TextSearch`, closed after a single reply.
  - `CLIENT_IDLE = 90s` retires idle pipes before `SERVER_IDLE = 100s` closes them on the host.
  - Closing `stdin` sets an atomic cancellation flag on the server reader thread; the client polls `recv` every `50 ms` against per-action deadlines.

## Architecture Flow

```mermaid
flowchart LR
    C["Desktop Client (index::Client)"] -->|"read_frame / write_frame (Content-Length JSON v2)"| SSH["SSH exec (--index-stdio)"]
    SSH --> B["Request::bind (Scope + PipeKind) & authorize"]
    B -->|"PipeKind::Git"| GIT["git::local / scoped / inspect / run"]
    B -->|"PipeKind::Search (one-shot)"| SCAN["scan::project (TextSearch)"]
    B -->|"PipeKind::Index"| ROUTE{"Action & preferred(file)"}
    ROUTE -->|"C / C++"| CPP["ctags (no DB) -> reverse JNI -> clangd -> ctags -> fast fallback"]
    ROUTE -->|"Java / Kotlin"| JAVA["jdtls (if build metadata) -> fast Java/AIDL/HIDL/JNI -> ctags"]
    ROUTE -->|"Other / Outline / Fuzzy"| CTAGS["ctags (Mode::Definition / Outline / Fuzzy)"]
    CPP --> V["Response + valid_reply"]
    JAVA --> V
    CTAGS --> V
    GIT --> V
    SCAN --> V
    V -->|"Content-Length JSON <= 1 MiB"| C
```

## Request & Response Contract

Protocol version constant: `VERSION: u8 = 2`.

All envelope structs (`Request`, `Response`, `Scope`, `Document`, `Action`, `Matches`) carry `#[serde(deny_unknown_fields)]`.

### Envelope

| Type | Fields | Notes |
| --- | --- | --- |
| `Scope` | `login: String`, `root: String`, `paths: Paths` | Pinned to the first request on the pipe; `Git*` and `TextSearch` require `Paths::default()`. |
| `Request` | `version: u8`, `id: u64`, `scope: Scope`, `action: Action` | `id` wraps sequentially on the client and must match the response. |
| `Response` | `version: u8`, `id: u64`, `result: Result<ResultSet, String>`, `code: Option<ErrorCode>` | `code` omitted when `None` or `ErrorCode::Other`; legacy v2 agents may send only a message string. |
| `Document` | `text: String`, `row: usize`, `col: usize` | Snapshot text and cursor position for semantic/fast lookup. |

### `ErrorCode` (`forge_remote::index_error`, `snake_case`)

- `agent_unavailable`
- `agent_not_installed`
- `database_missing`
- `database_invalid`
- `compile_entry_missing`
- `other` (`#[default]`, `#[serde(other)]` for forward compatibility)

### `Provider`

- `Clangd` (`"clangd"`): `c`, `h`, `cc`, `cpp`, `hpp`, `cxx`, `hh`, `hxx`
- `Jdtls` (`"jdtls"`): `java`, `kt`, `kts` (full `supports_navigation` enabled for `.java` only)
- `Ctags` (`"ctags"`): all other extensions, `Outline`, and `Fuzzy`

### `Action` Variants & Timeouts

| Variant | Pipe | Timeout | Expected `ResultSet` |
| --- | --- | --- | --- |
| `Git(Query)` | `Git` | 18 s | `Git(Reply)` |
| `GitAt { target, query }` | `Git` | 18 s | `GitAt { repo, reply }` |
| `GitInspect { cwd }` | `Git` | 18 s | `GitLink(External)` |
| `GitWithLink { target, query, link }` | `Git` | 18 s | `GitAt { repo, reply }` |
| `Probe` / `ProbeProject` | `Index` | 45 s | `Probe(Box<Report>)` (`ProbeProject` requires `hints.java_project.is_some()`) |
| `TextSearch { dir, query }` | `Search` (one-shot) | 30 s | `TextSearch(crate::Report)` |
| `Build(module)` | `Index` | 150 s | `Built(String)` |
| `Outline(file)` | `Index` | 18 s | `Matches(Matches)` |
| `Fuzzy(query)` | `Index` | 18 s | `Matches(Matches)` |
| `Navigate { file, doc, operation }` | `Index` | 45 s | `Matches(Matches)` or `Rename(RenamePlan)` |
| `Definition { file, symbol, doc }` | `Index` | 45 s | `Matches(Matches)` |

### `Matches`

```rust
pub struct Matches {
    pub source: Provider,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<ErrorCode>,
    pub items: Vec<Symbol>,
}
```

### `ResultSet`

`Git(Reply)`, `GitAt { repo, reply }`, `GitLink(External)`, `Probe(Box<Report>)`, `TextSearch(crate::Report)`, `Built(String)`, `Matches(Matches)`, `Rename(RenamePlan)`.

### `valid_reply(action, result)` Checks

The client verifies every decoded response (including recorded responses) against the exact request:

- `version == VERSION` and `id == req.id`.
- Variant pairing matches the table above (`Navigate` with `Navigation::Rename(new)` only accepts `ResultSet::Rename` with matching `new` and `plan.valid(doc)`).
- For `Matches`:
  - `Navigate` must match `preferred(file)` (no `Ctags` fallback).
  - `Definition` must match `preferred(file)` or `Provider::Ctags`.
  - `Outline` and `Fuzzy` must use `Provider::Ctags`.
  - `Outline(f)` requires every `item.path == f`; `Definition` served by `Ctags` requires every `item.name == symbol`.
  - Error messages and `note` / `Built` strings must satisfy `short()` (`printable && len <= 1024`).
- `GitLink` is checked against `scope.root` and `scope.login` before the client pins `host` locally; `GitWithLink` re-validates host binding before sending.

## Provider Routing & Fallback Order

### C / C++ (`Provider::Clangd`)

For `Action::Definition`:

1. **No `compile_commands.json` + snapshot `doc` provided**:
   1. Query `ctags` (`Mode::Definition`). If non-empty, return `Provider::Ctags` with `fallback: Some(ErrorCode::DatabaseMissing)`.
   2. Otherwise run `intel::fallback::find_definition` (header & module source scan). If non-empty, return `Provider::Clangd` (`fallback: None`).
2. **Reverse JNI shortcut**: If `doc` is provided, run `intel::java::dispatch::try_fast_navigate` (`Java_*` export -> Java/Kotlin `native` declaration). If matched, return `Provider::Clangd` (`fallback: None`).
3. **Semantic lookup (`clangd`)**: Run `Server::semantic` via `Pool` (may synthesize compile flags when no compile database exists; returns `DatabaseMissing` if still empty without a DB).
4. **Ctags fallback**: On semantic error, store `fallback = Some(err)` and query `ctags` (`Mode::Definition`).
5. **Last-resort fast fallback**: If `ctags` returns empty/error and `doc` is present, run `intel::fallback::find_definition` (`Provider::Clangd`, `fallback: None`).
6. **Final result**: Return `ctags` matches (preserving `fallback` code and message) or the combined error string.

For `Action::Navigate`, only `clangd` semantic lookup runs (no `ctags` fallback).

### Java / Kotlin (`Provider::Jdtls`)

For `Action::Definition`:

1. **Semantic lookup (`jdtls`)**: Run `Server::semantic` via `Pool`. Requires an ordinary file named `pom.xml`, `build.gradle`, or `.classpath` at the project root; otherwise fails immediately with a project metadata error.
2. **Zero-build fast navigation fallback**: On semantic error, if `doc` is present, run `intel::java::dispatch::try_fast_navigate` (capped internally at `MAX_HITS = 20`, returning `Provider::Jdtls`, `fallback: None`) in this order:
   1. JNI Java/Kotlin `native`/`external` -> C/C++ bridge (`try_jni_java_to_cpp`, scans up to `128` nearby JNI files).
   2. AIDL / HIDL source-first resolution (prefers `.aidl` / `.hal` over generated stubs).
   3. Same-file declaration lookup.
   4. Cross-file `import` / package / AOSP source-root lookup (bounded `64` file reads).
3. **Ctags fallback**: If fast navigation returns `None`, query `ctags` (`Mode::Definition`) and attach the semantic error's `ErrorCode` in `fallback` and message in `note`.

For `Action::Navigate`, `supports_navigation` only allows `.java` files and only `jdtls` semantic lookup runs.

### Other Languages, `Outline`, and `Fuzzy`

Routed directly to `ctags` (`Mode::Definition`, `Mode::Outline`, or `Mode::Fuzzy`).

## Safety Invariants & Payload Caps

- **No arbitrary shell execution**: Invoked via SSH exec with a single fixed flag (`--index-stdio`); no shell interpolation, no network listener, and results never carry a host name or executable command.
- **Host & account isolation (`authorize`)**: Linux `x86_64` / `aarch64` only; refuses root and setuid (`geteuid() != 0 && geteuid() == getuid()`); requires `login != "/"`, `HOME == login`, `cwd == login`, canonical directory `root`, `valid_project_binding(&root, &login)`, and `paths.valid()`.
- **Pipe binding (`Request::bind`)**: First frame permanently pins `(Scope, PipeKind)`. Git and text-search pipes cannot invoke language servers or `ctags`.
- **Path confinement**:
  - `relative(path)`: `<= 1024` bytes, `printable`, no leading `/`, no `\`, no `:`, no empty/dot-prefixed/untrimmed segments, each segment passes `forge_project::public_name`.
  - `valid_module(path)` additionally excludes `out`, `build`, `prebuilts`, and `node_modules`.
  - Semantic targets must satisfy `ordinary(path)` (non-symlink regular file canonicalizing to itself) and `valid_project_target`.
- **Payload & symbol caps**:
  - Wire frame (`MAX_FRAME`): `4 MiB` (`header <= 8 KiB`); client rejects raw JSON replies `> 1 MiB`.
  - Document snapshot (`MAX_TEXT`): `1 MiB` (`text.len() <= 1_048_576`, `row <= 1_048_576`, `col <= 1_048_576`); rejects binary/private content via `forge_project::binary_or_private`.
  - Query / symbol inputs: `Fuzzy`, `Definition.symbol`, and `TextSearch.query` are non-blank, `<= 256` bytes, and printable (or free of `crate::forbidden` for `TextSearch`).
  - Returned `Matches.items`: `<= 100` symbols (`dispatch.rs` further caps fast hits at `20`).
  - Per `Symbol`: `path` passes `relative()`, `name <= 256` bytes and `printable`, `signature <= 512` bytes and `printable`, `line` in `1..=1_048_576`.
  - `Matches.note`, `ResultSet::Built`, and error strings: `printable` and `<= 1024` bytes.
