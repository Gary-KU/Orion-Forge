修改 ForgeTerm 界面前先阅读 DESIGN.md。可用时使用 frontend-design-review Skill，按项目原生桌面规范完成实际渲染和截图检查，记录未覆盖场景。

## Mandatory Read Order

1. Read [ARCHITECTURE.md](ARCHITECTURE.md) **first** before searching or grepping files — it maps all 9 crates, feature entrypoints, state/focus invariants, and smoke contracts.
2. Before any UI change, also read [DESIGN.md](DESIGN.md) and [docs/architecture/ui-collaboration.md](docs/architecture/ui-collaboration.md).

## Hard Engineering Rules

- **Zero production panics**: Never add `.unwrap()` or `.expect()` in non-test production code (`forge-ui` and `view` enforce `#![cfg_attr(not(test), deny(clippy::unwrap_used))]`). Degrade gracefully when data is missing.
- **File size budget**: Target `≤ 500` lines per `.rs` file; split growing modules into `<mod>/` submodules instead of appending to monoliths.
- **Design system reuse (`forge-ui`)**: Reuse `forge_ui` tokens and primitives (`focus_ring`, `modal_shell`, `modal_card`, `modal_scrim` / `Palette::modal_scrim()`, `keycap`, `toggle_track`, `tooltip_shell`, `empty_state`, `primary_button`, `secondary_button`, `danger_button_style`, `file_icons`) instead of hand-rolling raw GPUI styles. Never produce white-fog scrims in light themes.
- **Visual & accessibility floors**: Minimum typography `TEXT_CAPTION = 11` (never `< 11 px`), minimum corner radius `R_XS = 4` (never `< 4 px`), WCAG 2.1 AA contrast (`≥ 4.5:1` text, `≥ 3:1` controls), and never nest focusable parent/child controls.
- **Render purity & focus isolation**: No blocking disk/network IO in `Render` or layout closures; keep scrolling element IDs stable; derive focus via `focus::Route` with progressive `Esc` exit and held-key bleed guard.
- **Windows PowerShell 5.1 shell conventions**: Use `;` and check `$LASTEXITCODE` / `$?` — never bash `&&` / `||` chaining or POSIX flags (`rm -rf`, `head -n`, `tail -n`, `grep`).

## Verification Gate (Before Merge / Handoff)

Run in workspace root with PowerShell 5.1:

```powershell
cargo fmt --all --check; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --workspace --all-targets -- -D warnings; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --workspace
```

- **Isolated native verification**: Capture wide, narrow (`819`/`820` rail boundary, `< 544` settings rail), and short-window screenshots across light/dark themes using the workspace-built binary with a throwaway `FORGETERM_CONFIG_DIR`.
- **Process isolation rule**: Never launch, modify, or kill the installed `D:\App\ForgeTerm\ForgeTerm.exe` or any live user ForgeTerm PID/config.
