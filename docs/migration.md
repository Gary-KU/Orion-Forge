# WindTerm Qt 到 ForgeTerm 的迁移审计

## 基线与结论

输入为用户提供的 `WindTerm-Qt-source-2026-12-18.2.zip`，SHA-256 为 `551c65b653295be8d3a47ab13e17ebad126209ccfe217c6418d0b921d20a24f3`。下文旧路径相对压缩包顶层，行号从 1 起算。此快照比原安装目录显示的 12-18.1 多出 CMD 文件拖放及其测试，见 `源码交接.md` 第 3–7 行。未运行旧包内可执行文件或测试，未读取用户会话、密钥和命令历史。

**最大的迁移风险在会话生命周期。** 一个界面定时器同时驱动连接、认证提示、画面更新和后台任务。新的终端可以独立接收 PTY 输出，但“能打开 SSH”只能验证交互进程启动，不能证明同一认证上下文内的 SFTP、Git、跳板和远程编辑已经迁移。应以任务完成、取消、重连、关闭后不再回写旧页面作为验收条件。

[逐文件依赖表](module-deps.csv) 覆盖 1,367 个非目录条目，含每个条目的解压后字节数及 SHA-256。源码树包含 159 个 Qt 模块、71 个 src 文件、2 个原生搜索文件、187 个 tests 文件、72 个 scripts 文件、3 个预编译产物和依赖、资源、说明等。文件数不等于测试用例数。

| 扫描指标 | 结果 | 计算方法 |
|---|---:|---|
| Qt 界面与业务 | 73,697 行 | 包含注释、空行和模块内自测 |
| 排除名称以 self_test 结尾的模块 | 121 个文件、68,003 行 | 剔除 38 个文件，其余模块中仍可能有测试工具 |
| 原生 src 与 native_search | 10,656 行和 124 行 | 包含头文件、资源脚本和早期原生窗口 |
| main.py | 10,138 行 | 顶层直接导入 105 个不同模块名 |
| MainWindow | 4,770 行、279 个直接方法 | 第 5194–9963 行，含构造和私有方法 |
| TerminalView、SessionPane | 105、51 个直接方法 | 第 633–2896、4292–5183 行 |
| 上述 121 个模块之间的导入 | 360 条有向边 | 全文静态导入按文件对去重，main.py 指向其中 93 个模块 |

CSV 中 `analysis` 取值 AST、include、inventory，分别为 352 个语法树解析文件、86 个 C/C++ 直接包含扫描文件、929 个清单条目。对界面、脚本、测试中的导入和 src、native_search、测试中的包含语句做静态解析。竖线分隔本地路径或外部及未解析名称，`incoming_count` 包括测试和脚本。域名按路径及文件名粗分，仅用于筛选。延迟导入也计入，运行期 DLL 绑定、宏替换、字符串加载和子进程关系需结合下图。依赖随附源码只做清单和来源核验，未展开其内部调用。

## 模块图与数据流

```mermaid
flowchart LR
    A[launcher] --> B[MainWindow]
    B --> C[SessionStore / OneKeys]
    B --> D[SessionPane]
    D --> E[TerminalView / TerminalSurface]
    D --> F[native.Core]
    B --> G[Git / SFTP / 远程编辑器]
    G --> F
    F -->|ctypes C ABI| H[windterm_core.dll]
    H --> I[ConPTY / SSH / TCP / 串口]
    H --> J[终端文档 / 屏幕 / 历史]
    J -->|wt_tick JSON| F
    B --> K[regex_search]
    K -->|QProcess| L[windterm_search.exe]
    B --> M[Notes / WebView2]
    M --> N[windterm_webview2.dll]
```

1. **入口与连接**。启动器 `qt_ui/launcher.py` 第 8–13 行选择配置根并调用 `main.run_application`。主窗口 `main.py` 第 8377–8430 行先解析目录和会话 ID，优先复用活动页，随后决定本地、SSH、快捷连接或对话框。第 8628 行的 openSession 负责创建会话。协议参数进入 `native.py` 第 301–346 行。
2. **输入与显示**。`main.py` 第 1841–1875、2509、4964 行分别处理拖放、粘贴、按键和输入路由。发送经 `native.py` 第 426 行至 `src/qt_terminal_bridge.cpp` 第 1296 行。反向由第 628、1293–1295 行生成普通或紧凑帧，`native.py` 第 375–394 行解码，`main.py` 第 1030、2012 行设置帧并绘制。历史回滚由 `live_scrollback.py` 第 90 行的 LiveScrollback 维护，剪贴板用例必须区分软折行和真实换行。
3. **远程文件与版本控制**。`sftp_ui.py` 第 904–973 行派发下载、上传与目录任务。远程编辑器见 `remote_editor.py` 第 1194、2129、2272 行。Git 工作区经 `git_workspace_ui.py` 第 521、551、609 行取消、提交和读取 exec 任务，远程目录面包屑和 Git 对比同样复用 core，见 `remote_editor.py` 第 1568–1676 行。
4. **搜索与笔记**。`regex_search.py` 第 13、43–72 行启动和观察独立进程，`native_search/search_worker.c` 第 46–75 行读 UTF-8 并设置 Onigmo 匹配栈。远程文件搜索另走 `remote_search_ui.py` 第 553、928 行。笔记位于 `notes_ui.py`，浏览器桥接在 `webview2_widget.py` 与 `src/qt_webview2.cpp`。

### 线程、队列与退场

| 边界 | 旧实现证据 | 需要保护的行为 |
|---|---|---|
| UI 线程 | `main.py` 第 5520、9692–9725、9764–9766 行。12 ms 定时器遍历会话，认证时会暂停并恢复 | 12 ms 是请求间隔。一个标签的慢操作可能推迟下一个，测试应同时覆盖认证弹窗和其他标签的持续输出 |
| 连接与本地管道 | `src/qt_terminal_bridge.cpp` 第 169–191 行四条路径分派 jthread，`public_conpty.cpp` 第 115–124 行启动阻塞读取线程 | 关闭时先停止写入和新任务，唤醒读取并回收子进程。按会话世代丢弃重连前的回调 |
| SSH 与传输 | `src/ssh_session.cpp` 第 67、155 行使用递归互斥锁，`qt_sftp_jobs.cpp` 第 214、254–281、307 行限制排队及结果并处理暂停、停止。队列上限 32 | 任务取消不能让旧结果归属新会话，上传中断保留可解释的状态 |
| Git 与 ADB | `git_workspace_ui.py` 第 452、764 行有 35 ms 定时器，`adb_files.py` 第 515、738、787–788 行使用读取线程、QThread 与取消事件 | 子进程 stderr、超时、断开设备和窗口关闭需独立验收 |

### 静态耦合与拆分顺序

剔除 self_test 后，存在六组多节点强连通分量。静态环可包含函数内延迟导入，不代表启动必然报错。示例为 `git_history_ui.py` 第 32 行引用工作区，`git_workspace_ui.py` 第 1243 行在函数内反向导入历史视图。

| 强连通分量 | 先分离的接口 |
|---|---|
| git_history_ui、git_workspace_ui | 仓库标识、差异模型与打开历史请求 |
| terminal_format、terminal_highlight、text_theme | 语义色值与样式区间 |
| input_sync、tab_actions | 会话集合和输入广播策略 |
| jump_route、native、profiles、serial_port、ssh_library | 连接参数、配置解析与传输工厂 |
| design_icons、modern_theme、package_theme | 图标解析、主题数据与缓存失效 |
| appearance_ui、theme_import_ui | 主题导入校验与预览事务 |

在同一口径下，modern_theme 有 37 个入边，package_theme 有 21 个。主题预览需同时验证取消、隐藏标签恢复、终端色表和高 DPI 缓存。入口见 `main.py` 第 7160、7887 行。

## 持久化边界

| 数据 | 文件与依据 | 迁移规则 |
|---|---|---|
| 会话和默认设置 | 启动器默认使用应用旁 preview-profile，可由 WINDTERM_QT_PROFILE_DIR 覆盖。直接调用 `profiles.py` 第 28–32 行还有 APPDATA 下 WindTermRebuild 的后备路径。sessions.json 为 version 1，session-defaults.json 独立，第 218–230、303–320、365–371 行用 QSaveFile | 保留会话 ID、分组、协议、字符集和初始目录。先验证结构并预览差异，旧文件只读 |
| 认证和主机信任 | `onekeys.py` 第 67–101、219、271 行使用当前 Windows 用户 DPAPI 和 onekeys.json，`known_hosts.py` 第 24、61–84 行管理 known_hosts.json | 不复制明文密码，不将旧 JSON 当作 OpenSSH 主机文件。对新主机或指纹变化单独验证 |
| 外观与状态 | `appearance.py` 第 62、887 行写 appearance.json，`command_history.py` 第 24 行与 `history_store.py` 第 24 行分别引用 command-history.json 和 command-log.json | 区分命令建议和执行日志。旧历史可能带敏感参数，默认不导入 |
| 笔记和日志 | `notes_ui.py` 第 119–126、185 行管理 notes、自选目录和 assets，`session_log.py` 第 60–68、143、342 行管理日志路径、UTF-8 写入和大小 | 保留相对附件引用，避免自动覆盖用户文档。日志与项目索引分离 |

## 功能清单与 Rust 迁移映射

下表将旧功能分配到目标模块。目标模块存在只表示具备承载接口，未逐项通过旧版回归的功能不能据此视为等价。旧测试文件均相对 tests，作为验收场景索引。

| 旧功能与入口 | ForgeTerm 对应范围 | 尚需核验或补齐 |
|---|---|---|
| 本地 CMD、Shell 配置、拖放、粘贴、重连。shell_process、main | app 的启动和输入，terminal 的 PTY | 自定义进程模板、选区、拖放引用、旧配置。qt_cmd_file_drop.py、qt_wrap_and_dock_recovery.py |
| VT、ANSI、历史、滚动、缩放、鼠标、复制、日志。src/terminal_*、terminal_selection、mouse_report | terminal 使用 portable-pty、alacritty_terminal 和 async-channel，按变化通知界面 | 备用屏、宽字符跨行、折行重排、3 万行回滚。qt_terminal_perf_ux.py |
| 标签、分屏、停靠、工作区、多窗口、侧栏、主题、键位和锁屏。terminal_groups、docking、window_bus、screen_lock | app 的 GPUI 视图与动作 | 旧布局恢复、分组广播、热切换、中文输入法、缩放。qt_keybindings_window.py、qt_theme.py |
| SSH 登录、主机校验、代理、跳板、转发、X11、自动登录。connection_options、tunnels、x11_forward、session_autologin | remote 构造系统 OpenSSH 命令和别名，terminal 承载交互 | 原生共享连接、图形认证与转发策略。qt_login_keys.py、qt_dynamic_tunnels.py |
| SFTP、批量队列、远程树、远程编辑与搜索。sftp_ui、transfer_batch、remote_editor、remote_search_ui | remote 的 sftp 命令入口，editor 的本地文档 | 批量取消、远程保存冲突、目录树和跳转。qt_sftp_lifetime_stress.py、qt_remote_editor.py |
| 编辑器、语法、查找、未保存状态、代码大纲。editor、syntax、code_outline | editor 使用 Ropey，UTF-8、BOM、CRLF、撤销重做、单行着色、回绕查找和保存冲突检查。project 承载项目检索 | 混合编码、语言语义、超大文档。qt_editor_highlight_and_search.py |
| Git 暂存、差异、提交、历史、补丁和储藏。git_workspace_ui、git_history_ui、git_diff_view | remote 的 git_status 命令入口 | 写操作、锁冲突、远程仓库和补丁预检。qt_git_workspace_actions.py、qt_git_patch_and_diff_ux.py |
| ADB 文件、串口、Telnet、TCP、调制解调器传输。adb_files、serial_port、raw_transport、modem_transfer | remote 的 adb_shell 入口，协议层应独立扩展 | 真实设备断开重连、串口参数、传输校验。qt_serial.py、qt_git_actions_and_modem.py |
| 笔记、命令历史、快捷命令、发送器、触发器、系统监视、输出面板。notes_ui、quick_commands、sender、triggers、sysmon、output_panel | app 负责视图，持久化和会话事件应独立 | Markdown 附件、草稿恢复、命令隐私、触发防循环。qt_notes.py |
| 调试适配器 | tools 的 DAP 消息、断点与子进程传输 | 属于扩展能力，须用真实适配器单验，旧终端测试不能证明调试链路 |

## 旧性能证据与对照方法

| 证据及条件 | 旧工程记录 | 可比较范围 |
|---|---|---|
| MEMORY_OPTIMIZATION_REVIEW.md 第 4–7、108–116 行，2026-11-28，preview-profile、200% DPI | 优化前与 v3 私有工作集 131.41 → 126.13 MB，工作集 228.42 → 223.16 MB，私有提交 143.61 → 137.82 MB。空白无会话 102.04 → 102.01 MB | 该评审列明旧 EXE 和 DLL 摘要，只能代表当时两套产物 |
| 同文第 58 行，1412×877、41 行含 26 空行 | 行缓存 44 张、19.91 MiB → 16 张、2.18 MiB | 仅位图缓存，不能代替整进程占用 |
| AI_HANDOFF.md 第 300–306 行，Windows、3 万行缓冲、拖动滚动条 | 65.17 → 12.35 ms/帧 | 旧作者记录的单一交互路径。缺少本次同机复测 |

旧版 `tests/perf_input_latency.py` 第 31–43 行计时 UI 轮询及回显，`tests/perf_ssh_latency.py` 第 68–74 行测发送与核心观察结果。两者不等同于显示器实际呈现延迟。复测时固定机器、显示比例、窗宽、字体、终端网格和输入文本，分别记录冷启动、空闲 60 秒、1/10 标签持续输出、滚动与关闭后的私有工作集、CPU、P50/P95 延迟。SSH 回环与本地 PTY 分开统计。历史报告、源码包 12-18.2 和当前 Rust 构建没有同口径实测前，不给出提速百分比。

## 旧构建依赖与授权来源清单

以下为旧快照内声明和文件的索引。每项仅描述旧包内容，未将旧素材、DLL、冻结环境或其授权关系转入 ForgeTerm。新工程依赖版本以 Cargo.lock 为准。

| 组件 | 旧包记录与复核位置 |
|---|---|
| 界面及打包 | Windows x64、Python 3.12、PySide6 Essentials 与 shiboken6 6.10.2、PyInstaller 6.19.0。requirements-qt.txt 第 1–11 行另列 hooks、altgraph、packaging、pefile、pywin32-ctypes、setuptools、paramiko 5.1.0、Pygments 2.21.0。third_party/qt-notices 包含 Python、打包器、Qt 和绑定的许可与例外文本。列为需求不等于运行时全部加载 |
| 原生构建 | 源码交接.md 第 23–31 行列出 MinGW-w64、build-qt.ps1、build-regex.ps1、build-webview2.ps1、freeze-qt.ps1。build 预编译文件为 windterm_core.dll、windterm_webview2.dll、windterm_search.exe |
| 公开上游组件 | THIRD_PARTY_NOTICES.md 第 13–17 行固定提交 a8336c1d1e3dd1a981500dae8ef9eb42066de95f。ConPTY 与控件移植标注 Apache-2.0。vendor/windterm-public/src/Onigmo/COPYING 和 libssh/COPYING 分项保留 |
| SSH 与加密库 | 同文第 9、29 行。third_party/libssh/COPYING 记录 LGPL 2.1，头文件模板与运行 DLL 版本有别。便携版 ssh.dll、libcrypto.dll、zlib1.dll 来自原发行包。发布复核应按实际二进制分别核对来源和对应许可 |
| Shell 与资源 | 同文第 1、5、7、11 行。Clink 1.9.36 标记 GPL v3，1.3.15 为历史记录。登录图标、king.svg 和 icon.theme 来源涉及原版资源，未据此推定可重新分发 |
| 字体、主题、语法 | 同文第 19–25、33–35 行。Roboto Mono、Fira Code、Roboto Mono Nerd Font 的 OFL 和摘要见 assets/fonts。Gogh 主题标记 MIT，Pygments 标记 BSD-2-Clause |
| 笔记与浏览器 | 同文第 41–43 行。Vditor 4.0.1 标记 MIT，Microsoft WebView2 SDK 1.0.4370.26 许可见 third_party/webview2/LICENSE.txt |
| 验证辅助 | 同文第 37–39 行。ssh2 1.17.0 测试服务标记 MIT。Unicorn 2.1.4、Ghidra 12.1.4 为历史分析工具，未随源码附带 |

旧包根目录未见统一的 LICENSE 文件。第三方通知第 39 行对原版未公开代码和资源明确保留边界。独立发布时应另行核验自有代码、依赖与资源的授权范围。
