# 阶段 05 · 编辑、项目搜索与语言服务

[阶段索引](README.md) · [上一阶段](04-sessions.md) · [下一阶段](06-remote-debug.md)

## 0.8 CSS 引用扫描

Windows 下逐文件校验仍然执行，每个线程在最多 32 个同目录文件内复用一组祖先目录句柄。父目录本身的重命名和删除可能短暂受阻。文件仍可单独保存或替换。无法取得所需句柄时回退为逐路径检查。详见[实测](../performance/0.8-windows.md)和[设计取舍](../adr/0010-css.md)。

## 0.6 文件树和引用查找

1. 从「工作区」打开本机项目目录。在「项目文件」点击文件夹展开或收起，点击文件打开。刷新会清空展开状态和上次授权。切回「工作区」可以继续使用会话和搜索。
2. 对照下方 CSS 样例，在 tokens.css 声明处按 Shift+F12，应列出 panel.css 第 2 行。按 Enter 跳到 `var(--accent)` 参数，Alt+← 返回。只有一项引用时仍先显示列表。CSS 引用只统计 `var()` 的字面第一参数，不含声明、普通字符串和注释。已打开的样式表以编辑器快照为准。
3. 对代码项目，按下面的表配置服务器，再启动 ForgeTerm。首次使用 F12 或 Shift+F12 时核对程序和项目路径。默认是「取消」，方向键选中允许后按 Enter。授权只保留在当前窗口，切换语言或项目、刷新项目、恢复布局或退出后需重新确认。
4. 在调用处按 F12，单个结果直接跳转，多个结果按列表选择。Shift+F12 显示语言服务器报告的引用，可能包含声明。坐标失效时重新查询。其他标签有未保存更改时，先处理这些更改。导航不会替你保存或覆盖。

### 选配外部工具

启动应用前给当前进程设置环境变量，使用安装在项目之外的可信绝对路径。主程序、终端、文件树和 CSS 自定义属性查找可独立运行。

| 文件 | 必需配置 | 限制 |
|---|---|---|
| TS、TSX、JS、JSX 及对应 ESM/CJS 扩展 | `FORGETERM_TS_SERVER` 指向 typescript-language-server 的 lib/cli.mjs，`FORGETERM_TSSERVER_PATH` 指向 TypeScript SDK 的 lib/tsserver.js，`FORGETERM_NODE` 指向 node.exe | Node 运行独立语言服务。Windows 可用 Program Files 下的默认 Node。测试使用 4.3.4、5.3.2 和 Node 24.14.1 |
| C、C++ 与常用头文件 | `FORGETERM_CLANGD` 指向 clangd | 关闭后台索引和 clangd 配置加载，未加载编译单元的引用可能缺失。0.7 用 clangd 21.1.8 实测头文件定义、返回、引用和 UTF-16 坐标 |
| Rust | `FORGETERM_RUST_ANALYZER` 指向 rust-analyzer，若 cargo 和 rustc 不在同一目录，另设 `FORGETERM_CARGO` 和 `FORGETERM_RUSTC` | 请求关闭编译脚本、过程宏和保存时检查。实机工具链组合待验证 |

**只授权可信项目。** 外部服务器可以访问本机文件、读取项目配置和执行代码。路径检查限制 ForgeTerm 采用哪些结果，无法约束外部服务器的全部行为。请将 SDK 和服务器一并纳入信任判断。远程快照不进入项目语言服务。

一次只同步活动文件的编辑器内容。普通源码和样式表须为完整的 UTF-8 文档，最多 1 MiB。项目语言服务仅接受项目内受支持的文件目标，超过 100 个不同位置会提示缩小范围。布局恢复不自动恢复扫描或语言服务授权。项目树单层最多展示 1,024 项，最多检查 8,192 个目录项，总行数上限为 4,096，最多向下 48 层。默认跳过隐藏项、链接、常见敏感文件和匹配项目内 .gitignore 的路径。

[实现决策](../adr/0008-project-navigation.md) · [窗口实测](../performance/0.6-windows.md) · [树遍历](../../crates/project/src/tree.rs) · [协议与启动](../../crates/tools/src/workspace.rs) · [坐标验证](../../crates/app/src/language/source.rs)

### 验证 TypeScript 服务

在 PowerShell 7 中将上表的环境变量设置为本机可信路径，随后运行以下命令。使用 `CARGO_TARGET_DIR` 时相应调整 EXE 路径。

~~~powershell
./benchmarks/language.ps1 -Exe ./target/release/forgeterm.exe -Server $env:FORGETERM_TS_SERVER -Tsserver $env:FORGETERM_TSSERVER_PATH -Node $env:FORGETERM_NODE -Count 5
~~~

脚本只使用程序新建的固定测试项目。窗口检查展开、折叠、重开、取消授权、确认授权、首次跳转、引用列表和返回，最后刷新项目，确认再次要求授权。

## 0.5 项目导航和语言服务

1. 在侧栏点「打开项目目录」，选择 [navigation](../../crates/app/tests/fixtures/navigation)。从项目结果或 Ctrl+O 打开 [panel.css](../../crates/app/tests/fixtures/navigation/panel.css)，在第二行的 `--accent` 上按 F12。唯一声明会直接打开 [tokens.css](../../crates/app/tests/fixtures/navigation/tokens.css)。Alt+← 返回第一个文件。
2. 在 tokens.css 第一行前插入 `.preview { --accent: coral; }` 和换行，保持未保存。返回 panel.css 再按 F12。选择第二个候选后，应定位到移动过的声明，保留原标签与未保存修改。可用 Ctrl+Z 撤销测试编辑。
3. 文件范围限于显式选定的本地根目录。普通文件打开、终端工作目录和单独恢复布局不自动授予新目录扫描范围。识别 CSS、SCSS 和 Less 中的字面声明与 `var()` 第一参数。搜索跳过隐藏路径、链接、敏感文件和忽略规则命中的磁盘文件。已手动打开的合规样式表以编辑器正文为准。多处匹配按文件与位置排序，不计算导入关系、选择器优先级或 CSS 转义。
4. 其他文档内定义、远程文档内定义及补全继续使用可信本机 CSS 服务。自定义属性的项目扫描无需服务。远程正文只在明确请求语言功能时发送至独立本机服务，不混入项目扫描。启动配置与命令参见下方版本说明。

[设计与边界](../adr/0006-language.md) · [测试和工作进程耗时](../performance/0.5-windows.md) · [桌面端实现](../../crates/app/src/language.rs) · [本地扫描](../../crates/project/src/css.rs) · [语言会话](../../crates/tools/src/desktop.rs)

**0.4 在 Rust 和 CSS 文件中加入 Tree-sitter 增量着色。** 打开完整的 `.rs` 或 `.css` 文件，首次解析完成后查看状态栏的「Tree-sitter」。修改一处数字或字符串，等待状态栏出现「增量」，再撤销和重做。检查跨行注释、原始字符串及滚动后可见段的颜色。CSS 的 F12 和补全仍通过独立语言服务器处理。

## 0.4 从编辑到可见区域

1. [窗口调度](../../crates/app/src/syntax.rs)只为当前可见的两个编辑器安排解析。同一窗口最多有两个在途任务。忙时合并编辑，等任务完成后再采集最新状态。返回结果必须与文档身份和修订号一致。
2. [分析器](../../crates/editor/src/syntax.rs)获取共享 Rope 快照并分块读取。相同文档和语言才复用上次的语法树。[变更计算](../../crates/editor/src/syntax/delta.rs)比较新旧快照的公共前后缀，按 UTF-8 边界计算一个 InputEdit。撤销、重做及跳过多个版本也走这条路径。
3. [着色器](../../crates/editor/src/syntax/color.rs)按行内 Unicode 标量范围裁切，仅为可见片段生成文本和颜色。未完成、超时、分页、正文超过 1 MiB 或其他语言会沿用[逐行词法](../../crates/editor/src/highlight.rs)。解析时间预算为 2 秒，在解析器检查进度时生效。
4. 「增量」表示向解析器提交了旧树。相距很远的多处编辑会合并成较大的变更区间，实际可复用节点取决于语法结构。每个版本都可能扫描大量 Rope 块，不能由增量标识推断固定延迟。

## 0.4 测试与基准

Windows x64 上，编辑器通过 30 项单元测试和 2 项文件测试。[新增的 6 项语法测试](../../crates/editor/src/syntax/tests.rs)包含全量树和增量树的结构、变化范围与逐行着色比对，检查未变子树 ID 复用，以及 UTF-8 边界、CRLF、跨行文本、撤销和重做。另有 38,816 步编辑差分复测，覆盖文本和撤销状态。

~~~powershell
cargo test --locked -p forge-editor syntax
cargo run --release --locked -p forge-editor --example syntax_bench
~~~

[基准程序](../../crates/editor/examples/syntax_bench.rs)使用 1,024 行重复源码，在不同位置每次替换一位数字。两个路径读取相同的不可变快照，轮流交换计时顺序，预热 4 次后记录 31 次。下表为本机两次独立运行的耗时，单位为毫秒。

| 语言和输入字节数 | 轮次 | 全量 P50 | 增量 P50 | 全量 P95 | 增量 P95 |
|---|---:|---:|---:|---:|---:|
| Rust 40,960 | 1 | 11.5749 | 3.6199 | 15.1039 | 6.0355 |
| Rust 40,960 | 2 | 6.0371 | 1.6939 | 7.1177 | 2.7623 |
| CSS 39,936 | 1 | 9.2160 | 1.0776 | 11.5228 | 2.0215 |
| CSS 39,936 | 2 | 4.6442 | 0.5511 | 5.9549 | 0.8428 |

计时覆盖分析调用，增量路径包含变更计算和旧树编辑。邻行颜色比对在计时结束后执行。两轮结果存在明显波动，未控制系统负载。该负载只代表局部小改动，不覆盖整段粘贴、复杂错误恢复、排队、字形绘制和键入到显示的延迟。

## 0.3 编辑、跳转与远程文档
**0.3 增加了 CSS 系列文档内的 F12 定义跳转和远程文本编辑。** 补全沿用 0.2 的简单标识符替换。语言服务与传输分开执行，跳转只移动光标，远程修改需明确确认发布。

### 从两个样例开始

1. 按 Ctrl+O 打开 [prefix.css](../../crates/app/tests/fixtures/prefix.css)。把光标放到首行 `col` 后，按 Ctrl+Space 或点击「代码补全」。选择 `color` 并按 Tab 或 Enter。Ctrl+Z 一次应恢复 `col`，Esc 可关闭建议。
2. 打开 [definition.css](../../crates/app/tests/fixtures/definition.css)，把光标放在第二行 `var(--accent)` 的变量名内，按 F12。预期定位到第一行定义开头，内容保持不变。
3. 请求发出后移动光标、编辑或切换标签，再检查旧结果是否被丢弃。两个样例都可以关闭而不保存。

行列从 0 开始。两行开头都含一个表情符号，在编辑器占一个 Unicode 标量，在语言协议中占两个 UTF-16 代码单元。测试故意利用这个差异捕捉偏移一列的错误。

| 定位点 | 编辑器行、标量列 | LSP 行、UTF-16 列 |
|---|---|---|
| 引用中的请求位置 | (1, 28) | (1, 29) |
| 定义起点 | (0, 14) | (0, 15) |

### 文本、版本与边界

| 环节 | 行为 |
|---|---|
| 本地文件 | [Document](../../crates/editor/src/lib.rs) 采用共享 Rope 和 512 步撤销历史。打开超过 16 MiB 的文件时改用 64 KiB 只读分页，查找只覆盖当前块 |
| 远程文本 | [远程文档](../../crates/editor/src/remote.rs) 不绑定本地路径。远程读取和发布均限 1 MiB，计入 UTF-8 BOM，拒绝空字节。保留未编辑的混合换行，新行按首个 LF 或 CRLF 的风格插入 |
| 请求与响应 | [桌面适配](../../crates/tools/src/desktop.rs) 对 CSS、SCSS、Less 使用后台进程，发送不含 BOM 的完整文本，上限 1 MiB。仅接受当前内存文档的定义 URI，拒绝倒置、越界和落在代理对内部的范围 |
| 光标与补全 | [编辑器定位](../../crates/editor/src/remote.rs) 先校验 UTF-16 坐标再移动，失败保留原位。补全至多列出 12 个标识符，按文档修订号和光标校验，不应用服务端附带的命令或复杂编辑 |
| 项目查找 | [搜索引擎](../../crates/project/src/lib.rs) 遵循忽略规则，排除常见密钥、链接和超过 2 MiB 的文件。按字面量匹配，最多返回 100 条结果。项目搜索与文档内查找分开 |

### 发布冲突或超限时如何保留副本

在完整的本地或远程文档中按 **Ctrl+Shift+S**，或选侧栏「另存副本」，选择一个尚不存在的本地文件名。远端原文变化、修改后超过 1 MiB、当前磁盘文件已被外部修改时，都可先用此操作保留编辑结果。分页只显示完整文件的一部分，因此不允许另存副本。

[副本写入](../../crates/editor/src/copy.rs)使用独立的只读快照，保留原有 BOM 和换行，不受远程发布大小限制。写入时在目标目录暂存并同步，若其他进程抢先创建同名文件则停止。后续编辑不进入已捕获的快照。完成后当前标签仍指向原文档，未保存标记和撤销历史保持不变。

### 如何重验

Windows 可查找已安装的 VS Code CSS 服务，也可通过 `FORGETERM_CSS_SERVER` 指定可信本机绝对路径。使用脚本版本才需要 Node.js，通过 `FORGETERM_NODE` 指定 node.exe。没有语言服务器仍可编辑。在工程根目录使用本轮构建的程序运行以下命令。

~~~powershell
cargo test --locked -p forge-editor -p forge-project
cargo test --locked -p forge-tools --lib desktop -- --include-ignored --nocapture
$p = Start-Process -WindowStyle Hidden -FilePath ./ForgeTerm.exe -ArgumentList '--smoke-css crates/app/tests/fixtures/prefix.css' -Wait -PassThru
$p.ExitCode
~~~

0.3 编辑器单独复测通过 24 项单元测试与 2 项文件测试，包含单独启用的 10 GiB 稀疏首尾读。另经 38,816 步[差分比对](../../fuzz/README.md)复查本地编辑和撤销。该比对不覆盖 SFTP 或语言服务。

0.3 的窗口自测用一个入口依次检查两个同目录样例，预期退出码为 0。[0.2 记录](../performance/0.2-windows.md)仅证明当时的补全与撤销。窗口动作自测还需结合实际键盘、输入法和焦点切换检查。[0.3 验收记录](../performance/0.3-windows.md)保留该版实测范围。跨文件跳转、常驻服务和多光标仍待验收。
