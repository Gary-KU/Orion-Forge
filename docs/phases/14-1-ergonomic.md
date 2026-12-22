# 0.14.1 工作台与设置

这轮设计沿用 `ui-nordlys`，基线为 `1e325b7`。菜单、会话、远程、项目、工具和设置使用左侧图标轨，当前无对应 SSH 工作区时隐藏远程入口。

## 操作

- 从标题栏的空白处、抽屉标题或图标轨留白拖动窗口。顶栏高 40 px，底部状态条高 28 px。抽屉展开默认宽度含图标轨共 300 px，收起后留 52 px。双击抽屉边界恢复宽度。
- 在会话抽屉上方输入主机、标签或本地 Shell 名。筛选临时展开匹配组。输入框内按 Esc 清空，空时再按 Esc 收起。回车不会直接建立连接。恢复会话按关联主机展开分组。
- 首页四张卡片按行排列，方向键选择，Tab 和 Shift+Tab 循环，Enter 执行，1–4 直接触发。风景和自定义背景下隐藏画框。纯色宽窗可在工作区偏好中隐藏插图。
- 最近记录最多五条，空间有限时最多显示三到四条。仅保留已知 SSH 条目 ID、经过过滤的本地文件或项目路径。启动 SSH 进程后即可加入最近记录，认证结果由 OpenSSH 管理。点击时重新解析仍然可见的主机或核对本地路径。清空与新增在正常退出时合并到 `recents-v1`，持有工作区锁并原子提交。
- Ctrl+, 打开设置。Ctrl+F 聚焦搜索，按类别或关键词筛选。Tab 和 Shift+Tab 切换分类，外观页方向键遵循实际主题列数。Esc 退出录键或关闭设置，点击遮罩也可关闭。Ctrl+Z 恢复打开设置时的偏好，并将恢复结果写回磁盘。
- 在设置内改动即预览并异步保存。每扇窗口只有一项写入在进行，连续操作合并为一份最新快照。写入按配置文件分别原子提交。工作区、更新、日志和声音沿用或增加版本核对。无效文件保留并提示，写入失败恢复对应的已确认状态。临时缩放不会因切换其他偏好写入字体配置。
- 关闭面板取消尚未完成的图片解码和目录选择。已载入的背景、字号和颜色保留。远程索引和工具部署仍需显式操作，快速原位保存仅按当前 SSH 会话所有者生效。撤销偏好无法恢复已被缩短的终端回滚历史。

## 主要变更

| 位置 | 责任 |
| --- | --- |
| `crates/app/src/hub/{field,rows,menu}.rs`、`hub.rs`、`profile_tree*` | 文本输入、分组、菜单与会话筛选 |
| `view.rs`、`view/{rail,chrome,panes,explorer}.rs`、`motion.rs` | 窗口热区、网格坐标、虚拟行高和动效 |
| `view/home.rs`、`recent.rs`、`hosts.rs`、`main.rs`、`project.rs`、`board.rs` | 首页、历史记录、重开与分组定位 |
| `appearance.rs`、`appearance/{keyboard,persist,storage,preview,sounds,logs}.rs` | 输入、快照、写入与错误恢复 |
| `view/gallery.rs`、`view/gallery/*`、`view/hotkeys.rs`、`input.rs` | 右侧面板、分类和卡片复用 |
| `tests/window_caption.rs`、`src/smoke*`、`benchmarks/backdrop.ps1` | 原生命中、拖拽、保存和设置回归 |

## Windows x64 验证

临时目录设在 `%LOCALAPPDATA%\Temp\eda_work`，构建缓存使用其下的 `ft-work\target`。测试使用临时配置和模拟主机，无需连接用户服务器。

```powershell
cargo test --locked --offline --workspace
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings
cargo test --locked --offline -p forgeterm --test window_caption -- --ignored --nocapture
cargo build --release --locked --offline -p forgeterm
```

工作区默认测试通过 516 项，失败 0 项，按原设置忽略 27 项。另外启用并通过了其中的 14 项，包括 9 项本地 SFTP 子系统测试、4 项 Bash 与物理路径测试、1 项 Windows 标题栏测试。合计 530 项通过，13 项未运行。标题栏测试验证欢迎页、工作台、抽屉拉宽到 410 px、关闭及重开后的命中区域。Clippy 严格模式通过。MSVC 的导入库创建消息由 Rust 作为 linker_messages 输出，Cargo 对锁定依赖 proc-macro-error2 2.0.1 提示未来兼容性。

通过 `--smoke-appearance`、`--smoke-settings`、`--smoke-hosts`、`--smoke-editor`、`--smoke-backdrop`、`--smoke-motion`、`--smoke-bridge` 和 `benchmarks/workspace.ps1`。另跑 `benchmarks/hosts.ps1` 的原生鼠标拖拽测试，重排成功且未连接。桥接测试使用 Git for Windows 的 Bash 与本机 OpenSSH SFTP 子系统，验证 `ft msm` 连续两次打开、同名主机不同会话的保存权限隔离、授权范围外拦截及快速保存撤销。窗口探针包含八个搜索词、面板内自动保存、Ctrl+Z、Esc、外部更新冲突、连续背景替换、跨百标签切换及空闲通知检查。采样时间反映 GPUI 绘制命令记录，不代表显示器呈现延迟。未进行真实 SSH 登录、全 DPI 屏幕矩阵、中文输入法候选窗人工验收、Linux 或 macOS 界面验收。

## 发布包复核

Release 版本使用 1190 × 760、缩放 100% 的隔离窗口。每种负载有 100 个标签，预热后记录 640 次操作。以下为单轮操作加 GPUI 绘制命令记录耗时，单位为毫秒。

| 背景与负载 | P50 | P95 | P99 |
| --- | ---: | ---: | ---: |
| 纯色切换 | 1.760 | 2.321 | 3.018 |
| 纯色滚动 | 0.907 | 1.185 | 1.416 |
| 雾林切换 | 1.740 | 2.236 | 2.444 |
| 雾林滚动 | 0.890 | 1.204 | 1.389 |

标签 0 和 99 之间双向跳转首帧选中标记均可见。空闲 511 ms 观察到 0 次工作区通知，没有待执行的动效。该采样未测量整机空闲功耗、输入到显示延迟或 GPU 帧率。

Inno Setup 构建产物 ForgeTerm-Setup-0.14.1-x64.exe 共 10,956,336 字节。SHA-256 为 `75CA1F02B8879A213416B24BB605EDA110C18ADB337E4C19E40BA274859388EB`。通过 packaging/verify.ps1 的隔离解包、7 个文件校验、拒绝非空目录、解包后启动测试。原有安装注册项和快捷方式的存在状态未变。打包所用可执行文件再次通过标题栏、主机拖拽及以上八组窗口探针。
