# ForgeTerm Architecture Map

> AI engineering index for navigating the workspace in one read. Paths in §2–§5 omit `crates/app/src/` unless prefixed with `crates/`. Workspace patches in root `Cargo.toml`: `compat/gpui` (Windows DXGI `FLIP_DISCARD` + `ALLOW_TEARING` direct HWND swapchain) and `compat/xattr`. For visual/UX rules see [DESIGN.md](DESIGN.md); for 10-domain parallel ownership see [docs/architecture/ui-collaboration.md](docs/architecture/ui-collaboration.md).

## 1. Workspace Crate Map

| Dir | Package (`-p`) | Responsibility | Internal Deps | Fast Test Command |
| --- | --- | --- | --- | --- |
| `crates/ui` | `forge-ui` | Design tokens (`metrics`, `tokens`), WCAG AA contrast guards, dual light/dark `file_icons`, stateless GPUI `primitives` | *(none; `gpui` only)* | `cargo test -p forge-ui` |
| `crates/terminal` | `forge-terminal` | PTY/ConPTY (`win_pty`, `win_pipe`), `alacritty_terminal` VT screen/scrollback, serial (`serial2`) & log capture, telnet, CWD/prompt | *(none)* | `cargo test -p forge-terminal` |
| `crates/editor` | `forge-editor` | Rope `Document` (`ropey`), tree-sitter + fallback syntax, diff/gutter, folding, search/occurrences, paged large/log buffers, drafts | *(none)* | `cargo test -p forge-editor` |
| `crates/project` | `forge-project` | Local directory tree (`tree.rs`), `.gitignore`-aware fast search (`ignore`, `memchr`), CSS/lane helpers | *(none)* | `cargo test -p forge-project` |
| `crates/tools` | `forge-tools` | Local LSP client (`lsp*.rs`), DAP debugger (`debug.rs`), JSON-RPC transport, process/job management | *(none)* | `cargo test -p forge-tools` |
| `crates/remote` | `forge-remote` | Native SSH (`russh` / `native_ssh/`), SFTP browser/transfers (`browser/`), SSH profiles, remote-agent bootstrap/bundles, toolchain probes | `forge-project`, `forge-terminal`, `forge-tools` | `cargo test -p forge-remote` |
| `crates/remote-agent` | `forge-remote-agent` | Remote Linux companion binary: atomic/project save (`save/`), Landlock Git (`git/`), clangd/JDTLS/Ctags/fallback intel (`intel/`, `tags/`, `index/`), search | `forge-project`, `forge-remote`, `forge-tools` | `cargo test -p forge-remote-agent` |
| `crates/ctl` | `forgeterm-ctl` | CLI + stdio JSON-RPC 2.0 MCP server (`mcp.rs`, `client.rs`) bridged to `forgeterm` diagnostics IPC | *(none)* | `cargo test -p forgeterm-ctl` |
| `crates/app` | `forgeterm` | GPUI desktop workbench (`Workspace`), 10 UI domains, focus/input routing, themes/motion/ambience, diagnostics IPC, smoke harness | `forge-ui`, `forge-terminal`, `forge-editor`, `forge-project`, `forge-remote`, `forge-remote-agent`, `forge-tools` | `cargo test -p forgeterm --lib` |

## 2. UI & Feature-to-File Index

| Feature / Surface | Primary Entrypoints & Submodules (`crates/app/src/` unless `crates/...`) |
| --- | --- |
| Top Tab Bar | `view/chrome/tabs.rs`, `view/tab_groups.rs` (+ `view/tab_groups/`), `view/tab_marks.rs`, `view/caption.rs` |
| Activity Rail & Sidebar | `view/chrome/sidebar.rs`, `view/chrome/rows.rs`, `view/chrome.rs`, `view/rail.rs`, `main.rs` (`activity_catalog!`) |
| Remote Explorer | `view/explorer.rs` + `view/explorer/`, `bridge/`, `explorer_reveal.rs` |
| Local Project & Search | `view/project_panel.rs`, `project/hits.rs`, `view/chrome/search.rs`, `project.rs` |
| Code Editor & Minimap | `view/code.rs` + `view/code/`, `view/surface.rs`, `view/minimap.rs`, `view/scrollbars.rs`, `view/panes.rs`, `view/grid.rs` |
| Terminal & Overlays | `view/overlays.rs`, `input/pointer.rs`, `input/autoscroll.rs`, `view/composition/scene.rs`, `input/{keys,ime}.rs` |
| Serial | `serial_tools.rs` (+ `serial_tools/hex.rs`), `session_dialog/panel/serial.rs`, `serial_log.rs` (+ `serial_log/`) |
| Modals & Pickers | `view/dialogs.rs` + `view/dialogs/`, `quick.rs`, `hub/menu.rs` + `hub/menu/`, `hub/panel.rs`, `session_dialog/panel.rs`, `picker.rs`, `view/switcher.rs` |
| Git Graph | `git.rs` (+ `git/`), `view/graph.rs`, `view/graph/{list,patch}.rs`, `view/lanes.rs`, `view/review_panel.rs` |
| Settings Gallery | `view/gallery.rs` + `view/gallery/*.rs` (`catalog.rs`, `visual.rs`, `preferences.rs`, `typography.rs`, `sounds.rs`, `selection.rs`, `logs.rs`, `diagnostics.rs`), `appearance.rs` + `appearance/`, `view/hotkeys.rs` |
| Remote Dev Tools | `view/gallery/index.rs` + `view/gallery/index/`, `language/index/`, `language/remote_intel.rs` |
| SFTP Transfers | `transfer.rs`, `transfer/drop_upload.rs` |
| Right Shortcut Rail | `commands/reference.rs`, `commands.rs`, `commands/{slash,suggest}.rs`, `view/rail.rs` |
| Platform Atlas | `platform_atlas.rs` + `platform_atlas/` |
| Diagnostics & MCP | `diag/` (`diag.rs`, `ipc.rs`, `control.rs`, `events.rs`, `inspect_*.rs`, `screenshot.rs`, `trace.rs`), `crates/ctl/src/mcp.rs` |
| Commands, Focus & Theme | `bindings.rs`, `bindings/dispatch.rs`, `focus.rs`, `panel_keys.rs`, `theme.rs`, `theme/tokens.rs`, `icons.rs` |

## 3. Core State & Lifecycle Invariants

- **`Workspace` (`main.rs`, `workspace_state.rs`)**: Single-window owner split into 6 disjoint borrow groups so event handlers avoid aliasing — keep caches window-owned and never run blocking disk/network IO in `Render` or layout closures:
  - `paint: PaintState` (output paint, `bars`, `motion`, `tab_names`, `shapes`, `grid_batches`, `visible_editors`)
  - `panels: Panels` (`region`, `tab_cursor`, `keyboard`, `guard_repeat`, `section`, `sidebar_hidden`, `rail`, `right_tools`, `shortcut_rail`, `git_drawer`)
  - `jobs: Jobs` (`file_worker`, `language_worker`, `syntax_jobs`, `transfers`, `operation`, async save flags)
  - `layout: LayoutState` (`restoring`, `reveal_layout`, `maximized`, `divider_drag`, `split_faces`, `split_zoom_manual`)
  - `interaction: Interaction` (search, drag/selection/autoscroll, hover, IME, diagnostics, jump history)
  - `minimap: MinimapState` (`drag`, `hover`, `hidden`, `grab`, `rect`, `layout`, `cache`)
- **`Interaction` & Drag-Autoscroll (`workspace_state.rs`, `input/pointer.rs`, `input/autoscroll.rs`, `view/composition/scene.rs`)**:
  - Manage selection, drag, and hover state via `Interaction` lifecycle helpers (`selection`, `terminal_anchor`/`terminal_anchor_view`, `terminal_drag`, `edit_drag`, `drag_pos`/`drag_ticking`/`drag_carry`/`drag_tick_at`, `link_hover`, `gutter_hover`, `pill_hover`, `hover`, `ime`, `marked`).
  - During active non-scrollbar drags, mount window-level `drag_capture_layer` (`view/composition/scene.rs`) so pointer moves/releases over tabs, sidebars, status bar, or split peers keep extending selection and never lose mouse-up.
  - Anchor terminal multi-screen selections to absolute scrollback rows with `Terminal::viewport_top_row()` and extract full multi-screen text via `Terminal::scrollback_text(from, to)`. Auto-scroll steps at 6–180 rows/s (~60 Hz) and halts immediately at scrollback bounds, on `alternate_screen()`, modal open, tab switch, or release (0 idle frames).
- **`FocusRoute` Precedence (`focus::Route` in `focus.rs`)**: Always derived on demand from active overlays — never cache a second focus stack:
  `Preview` (`weather.preview_sky`) > `Session` (`Mode::Connect`) | `Hub`/`Menu`/`EditorTool` (`Mode::Hub`) | `Settings` (`Mode::Appearance | Mode::Keys`) > `Picker` (`picker.is_some()`) > `Prompt` (other `Mode`) > `Welcome` > `Drawer` (`drawer_focused()`) > `TerminalSearch` (`term_search.open` on `Content::Shell`) > `Workspace`.
  - `blocks_pane()` is true for all modal routes (`Menu`, `Hub`, `Settings`, `Session`, `Picker`, `Prompt`, `Welcome`, `Preview`); `allows_commands()` is true only for `Workspace | TerminalSearch`.
  - Inside `Workspace`, `focus::Region::{Content, Left, Right, Tabs}` cycles on `Ctrl+F6`/`Ctrl+Shift+F6`; `panels.guard_repeat` swallows held `Enter`/`Esc`/`Space` so overlay dismissal never leaks to the PTY.
- **Tab Payloads (`main.rs`)**: `Content::{Shell(Box<Session>), Code(Box<Editor>), Graph(Rc<git::Repo>)}`.
- **Editor Provenance (`transfer.rs`)**: `Origin::{Local(PathBuf), Remote { file, original, owner }, Log { file, owner, root }}`. `syntax_path()` and `language_path()` expose remote leaves as extension metadata only — never pass untrusted remote names to local filesystem APIs.

## 4. Shared `forge-ui` Design System Rule

`crates/ui` (`forge-ui`) depends **only** on `gpui` (strict unidirectional boundary; never import `forgeterm` or domain crates). `crates/app/src/view.rs` re-exports tokens. Always reuse `forge_ui` tokens and stateless primitives instead of hand-rolling raw GPUI styles:

| Category | Required `forge_ui` Tokens / Primitives | Hard Floor / Rule |
| --- | --- | --- |
| Radii & Spacing | `R_XS` (4), `R_SM` (6), `R_MD` (10), `R_LG` (14), `R_XL` (20); `SPACE_1` (4)..`SPACE_8` (32); `HIT_COMPACT` (26), `HIT_CONTROL` (32) | No container/badge/keycap radius `< R_XS` (4 px) |
| Typography | `TEXT_CAPTION` (11), `TEXT_META` (12), `TEXT_BODY` (13), `TEXT_FIELD` (15), `TEXT_HEADING` (16), `TEXT_TITLE` (18) | No UI font size `< TEXT_CAPTION` (11 px) |
| Modals & Scrims | `modal_scrim`, `modal_card`, `modal_shell`, `modal_body_scroll` (+ `Palette::modal_scrim()`) | Light themes use neutral dark `0x0000_0038`; never `(canvas << 8) \| alpha` white fog |
| Controls & Chrome | `keycap`, `toggle_track`, `tooltip_shell`, `empty_state`, `primary_button`, `secondary_button`, `danger_button_style`, `focus_ring`, `icon_box_size` | 2 px accent `focus_ring`; never nest focusable parent/child controls |
| Contrast & Icons | `is_light_rgb`, `relative_luminance`, `contrast_ratio`, `CLOSE_ICON_ON_DANGER`, `file_icons` | `Palette::is_light()` delegates to `is_light_rgb`; WCAG AA ≥ 4.5:1 text / ≥ 3:1 controls |

## 5. Critical Smoke-Test & Verification Invariants

| Gate / File | Must-Hold Invariants |
| --- | --- |
| `smoke/appearance_smoke.rs` | Every page in `view::gallery::PAGE_ORDER` must focus a mounted control on `Tab` (`appearance.controls.focused()`); page 0 `Tab` enters the first control (`theme_filter`: `Right`+`Space` → `1`, `Left`+`Enter` → `0`); `Shift+Tab` exits controls; `Ctrl+Tab`/`Ctrl+Shift+Tab` switches pages; `Ctrl+F` focuses settings search. `--smoke-settings --page-timing` budget: CPU layout+paint median ≤ 10 ms, P95 ≤ 16.667 ms. |
| `smoke/edges.rs` | Direct & overshoot wheel events at top/bottom bounds must keep `board.scroll.is_none()`, `origin` unchanged, and `glide_offset == 0.0`, reversing immediately on opposite wheel; scrollbar thumb drags must finish with `interaction.selection.is_none() && interaction.edit_drag.is_none() && !interaction.terminal_drag`. |
| `smoke/grid_smoke.rs` | Directly reads/writes `interaction.selection: Option<((usize, usize), (usize, usize))>` (keep field name and tuple type stable); asserts `paint.grid_batches` reuse and ASCII shaping fast-path. |
| `crates/ui` WCAG AA tests | `cargo test -p forge-ui`: `CLOSE_ICON_ON_DANGER` ≥ 4.5:1 on `#C42B1C`/`#B22A1C`, `is_light_rgb` surface classification, and dual light/dark `file_icons` AA contrast. |
| Isolated E2E & Process Safety | Always run smoke/screenshot sessions with a throwaway `FORGETERM_CONFIG_DIR` using the workspace `target/` binary. **Never** launch, overwrite, inspect-mutate, or kill installed `D:\App\ForgeTerm\ForgeTerm.exe` or live user ForgeTerm PIDs/configs. |
