# Linux 本地构建与验证

从仓库根目录执行。桌面端使用 GPUI 0.2.2。终端引擎、Bash 集成和远端代理的单元测试可在无桌面的环境运行。

## 构建条件

- 本次使用 Ubuntu 24.04 x86_64、Rust 1.97.1 和系统 C/C++ 工具链。离线编译前需要与 `Cargo.lock` 匹配的 Linux crate 缓存。只有 Windows 编译缓存时，可能缺少 Wayland、X11 和字体相关依赖。
- 桌面端还需要 `pkg-config`、libclang 及 Linux 图形开发库。Ubuntu 对应的包名见 [CI 依赖列表](../../.github/workflows/check.yml)。使用独立解包的开发库时，在当前 shell 设置 `PKG_CONFIG_PATH`、`PKG_CONFIG_SYSROOT_DIR`、`LIBCLANG_PATH`、`LIBRARY_PATH` 和 `LD_LIBRARY_PATH`。
- 打开窗口需要 Wayland 或 X11、可用的 Vulkan 驱动和字体。建议使用能覆盖中文的字体，例如 Noto Sans CJK。WSLg 只枚举到 llvmpipe 时仍可验证交互，不能据此评估硬件 GPU 性能。

## 编译与启动

```bash
cargo build --locked --offline -p forgeterm
bash packaging/linux-run.sh
```

## 隔离窗口回归

已安装 `Xvfb`、`xauth` 和 `xvfb-run` 时，在虚拟显示器执行下面的测试。取消当前进程的 Wayland 选择，避免窗口出现在用户桌面。每次启动使用独立的测试配置，不建立真实 SSH 连接。

```bash
for probe in test config grid appearance; do
    env -u WAYLAND_DISPLAY SHELL=/bin/bash \
        xvfb-run -a -s '-screen 0 1680x1050x24 -nolisten tcp' \
        bash packaging/linux-run.sh "--smoke-$probe" || exit 1
done
```

- `test` 检查本地终端、分屏、SSH 非法端口和模拟发布失败后的草稿保护。
- `config` 检查 `forgeterm.toml` 原子替换、错误回退、关闭设置页后应用变更、删除和重建。
- `grid` 检查未变行复用、单行编辑、选区与主题变化。
- `appearance` 检查快捷栏切换、窄窗口、外观预览与偏好持久化。

启动脚本使用 `${CARGO_TARGET_DIR:-target}/debug/forgeterm`。本机 WSLg 仅提供 `xdg_wm_base` v1，GPUI 0.2.2 需要 v2 或更高，直接启动会报 `UnsupportedVersion`。脚本仅在当前 Wayland 套接字确实指向 WSLg 默认套接字且 `DISPLAY` 已设置时，为当前进程选择 X11。原生 Linux 和其他 Wayland 桌面保持原选择。

## 离线回归

```bash
cargo test --locked --offline -p forge-terminal
FORGETERM_TEST_BASH=/bin/bash cargo test --locked --offline -p forge-terminal \
  paste::tests::bash_does_not_execute_paste_until_enter -- --exact --ignored --nocapture
FORGETERM_TEST_BASH=/bin/bash setsid --wait cargo test --locked --offline -p forgeterm \
  ft_bootstrap::tests::interactive_ -- --ignored --test-threads=1 --nocapture
FORGETERM_TEST_BASH=/bin/bash cargo test --locked --offline -p forge-remote-agent \
  save::project::tests::project_launcher_checks_both_physical_roots_before_sending_a_document -- --exact --ignored
bash --noprofile --norc integrations/tests/forgeterm.bash
bash --noprofile --norc integrations/tests/ft.bash
cargo test --locked --offline --workspace --no-fail-fast
```

这些可选的 Bash 用例使用本机解释器和临时文件。`setsid` 防止非交互式测试进程因终端作业控制而挂起。括号粘贴用例需要可信的交互式 Bash。预期结果为 `mode=2004 before_enter=0 after_enter=2`，即按 Enter 后才执行两行命令。

远端保存与索引测试需要支持 Unix 权限、链接及扩展属性的临时目录。WSL 的 Windows 挂载盘可能把所有文件显示为 `0777`。若出现权限类失败，先检查 `TMPDIR` 所在文件系统，改用独立的 Linux 临时目录重跑。保留安全断言和生产权限检查。

## 窗口和字体排查

WSLg 支持 X11 但没有 GPUI 判断客户端标题栏所需的部分扩展。本次在隔离的 Xvfb 测试中回读到 `_MOTIF_WM_HINTS=(2,0,0,0,0)`，表示请求去掉系统外框。不同宿主合成器仍可能自行决定是否采纳。使用 `xprop` 时选中测试窗口检查 `WM_CLASS`、`_NET_WM_PID` 与 `_MOTIF_WM_HINTS`。检查普通、最大化、还原三个状态是否都保留一组按钮，并验证可拖动空白处和边缘调整尺寸。

裸 Xvfb 没有窗口管理器，测试窗口可能收不到焦点或调整尺寸后的帧。若出现 `shortcut smoke did not receive a resize`，应在同一隔离显示器内给测试窗口焦点，可使用测试用窗口管理器或 X11 的 SetInputFocus。此次隔离检查给测试窗口设置了焦点，确认 730 px 窗口能收起右栏并恢复原布局。不要把测试窗口指向正在使用的桌面。

中文界面优先使用本机微软雅黑 UI、微软雅黑或 Noto Sans CJK SC 等字体。等宽字体按配置选择，当前系统缺失时回退到可用的等宽字体。WSLg 会尝试只读载入宿主已安装的 Cascadia Mono、Consolas 和微软雅黑，无法访问则使用 Linux 字体。该过程不修改字体配置，也不向分发包写入字体文件。

## 本轮 Ubuntu 验证包

`ForgeTerm-0.14.2-Linux-x86_64-test.tar.gz` 面向 Ubuntu 24.04 x86_64，来自移除符号的开发构建。它包含 `forgeterm`、相邻的 `run.sh` 和 Bash 集成。打包时未附带系统动态库或字体。在 Ubuntu 安装有图形环境和 Vulkan 驱动的前提下，用 `ldd ./forgeterm` 核对运行库。本次最小 WSL 系统额外需要 `libxkbcommon-x11-0` 和 `libxcb-xkb1`，验证时仅在隔离环境临时提供了这两个库。

```bash
tar -xzf ForgeTerm-0.14.2-Linux-x86_64-test.tar.gz
cd ForgeTerm-0.14.2-Linux-x86_64-test
./run.sh
```

本次使用隔离显示器验证解包后的 `./run.sh --smoke-test`。原生 Wayland 的外框、系统按钮命中、实机 IME 和硬件加速仍需在目标桌面验证。
