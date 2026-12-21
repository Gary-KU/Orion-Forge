# 0.11.0 文件变更清单

比较 0.10.0 源码包与本次源码包内的相对路径和 SHA-256。共 271 个文件，新增 35，修改 44，移除 0。包含先前同阶段实验、文档和构建元数据。

[实操指南](11-native-workspace.md) · [验收日志说明](../performance/0.11-windows.md)

## 新增

- `benchmarks/density.ps1`
- `benchmarks/hosts.ps1`
- `crates/app/src/appearance/storage.rs`
- `crates/app/src/bridge/open.rs`
- `crates/app/src/hosts.rs`
- `crates/app/src/hub.rs`
- `crates/app/src/hub/field.rs`
- `crates/app/src/hub/menu.rs`
- `crates/app/src/hub/panel.rs`
- `crates/app/src/hub/query.rs`
- `crates/app/src/hub/rows.rs`
- `crates/app/src/input/editor.rs`
- `crates/app/src/links.rs`
- `crates/app/src/smoke/editor_smoke.rs`
- `crates/app/src/smoke/hosts_smoke.rs`
- `crates/app/src/view/code.rs`
- `crates/app/src/view/gallery/preferences.rs`
- `crates/app/src/view/gallery/typography.rs`
- `crates/app/src/view/panes.rs`
- `crates/app/src/wrapped.rs`
- `crates/editor/src/edit.rs`
- `crates/editor/src/edit/tests.rs`
- `crates/editor/src/highlight/fallback.rs`
- `crates/editor/src/highlight/fallback/tests.rs`
- `crates/editor/src/search.rs`
- `crates/terminal/src/open.rs`
- `docs/adr/0015-session-viewport.md`
- `docs/adr/0016-ft-editor.md`
- `docs/architecture/preferences-011.md`
- `docs/performance/0.11-density.md`
- `docs/performance/0.11-windows.md`
- `docs/phases/11-changes.md`
- `docs/phases/11-density.md`
- `docs/phases/11-native-workspace.md`
- `integrations/tests/ft.bash`

## 修改

- `.github/workflows/check.yml`
- `Cargo.lock`
- `crates/app/Cargo.toml`
- `crates/app/src/appearance.rs`
- `crates/app/src/bindings.rs`
- `crates/app/src/bridge.rs`
- `crates/app/src/bridge/follow.rs`
- `crates/app/src/debug.rs`
- `crates/app/src/icons.rs`
- `crates/app/src/input.rs`
- `crates/app/src/language.rs`
- `crates/app/src/layout.rs`
- `crates/app/src/main.rs`
- `crates/app/src/motion.rs`
- `crates/app/src/picker.rs`
- `crates/app/src/project.rs`
- `crates/app/src/restore.rs`
- `crates/app/src/review.rs`
- `crates/app/src/smoke.rs`
- `crates/app/src/smoke/appearance_smoke.rs`
- `crates/app/src/smoke/bridge_smoke.rs`
- `crates/app/src/startup.rs`
- `crates/app/src/theme.rs`
- `crates/app/src/transfer.rs`
- `crates/app/src/view.rs`
- `crates/app/src/view/chrome.rs`
- `crates/app/src/view/gallery.rs`
- `crates/app/src/view/hotkeys.rs`
- `crates/app/src/view/labels.rs`
- `crates/app/src/view/review_panel.rs`
- `crates/app/src/welcome.rs`
- `crates/editor/src/highlight.rs`
- `crates/editor/src/lib.rs`
- `crates/editor/src/remote.rs`
- `crates/editor/src/syntax.rs`
- `crates/remote/src/browser/session.rs`
- `crates/terminal/src/cwd.rs`
- `crates/terminal/src/lib.rs`
- `crates/terminal/src/tests.rs`
- `docs/licenses/README.md`
- `docs/phases/README.md`
- `integrations/forgeterm.bash`
- `integrations/README.md`
- `README.md`
