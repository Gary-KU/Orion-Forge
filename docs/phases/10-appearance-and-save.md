# 10 · 多标签、偏好设置与远端保存

**0.10.0 Windows x64 研发预览**　[验收记录](../performance/0.10-windows.md) · [ADR 0014](../adr/0014-appearance-save.md) · [操作指南](../architecture/preferences-010.md) · [远端代理](../../crates/remote-agent/README.md)

## 在一排相似名称中识别目标

![松墨主题、雾林背景与 12 个本机样例标签](../media/rail10.png)

在 1190 × 760 的实窗中同时打开 12 个样例，左侧显示 12 行，顶部当前显示 7 项。前三项故意取相似的尾号。点击标签或在标签条上滚动，按 Ctrl+Shift+P 搜索主机、名称、路径，输入 #12 定位第十二项。序号从 1 开始。搜索使用完整标识。图中是测试文档，无真实主机连接。

- 先去掉重复的协议和登录信息，保留用户起的别名。主机相同且账号或端口产生歧义时，再补充对应信息。
- 空间不足时从中间收短，优先留出尾号和扩展名。多个缩写相同时，尝试移除共同开头，显示有区别的部分。余下碰撞按标签顺序加编号。路径同名时找能区分文件的上级目录。
- 未保存标记固定在角落。关闭按钮仅对当前且足够宽的标签出现，窄标签可按 Ctrl+Shift+W 关闭。切换过程中保持其他标签宽度稳定。

[极简线条](../media/minimal10.png) · [完整名称和路径筛选](../media/switch10.png) · [首页](../media/home10.png)

## 外观与快捷键

![十种低饱和主题与背景预览](../media/gallery10.png)

Ctrl+, 打开设置。「外观」支持十组界面与 ANSI 配色、三种程序生成的风景、本地静态图片与提示音。「工作区」调整标签、状态栏、侧栏和动效。「快捷键」搜索、录制、冲突提示和恢复默认。应用时保存用户偏好，取消时恢复预览前的状态。各配置文件独立写入，部分保存失败会显示提示。声音默认关闭，Windows 可试听 Rust 合成的「木与水」。

[工作区设置](../media/options10.png) · [快捷键](../media/keys10.png)

## 保留 SSH 上下文

沿用 [0.9 工作区](09-remote-workspace.md) 的原终端、目录跟随和编辑切换。远端文本保存增加三步。

1. Ctrl+S 显示打开时原文与草稿的行级差异。Enter 继续默认的新修订路径。
2. Ctrl+R 通过当前 SFTP 会话重新读取。发现基线变化时展示远端最新文本与草稿，阻止两种写入，保留未保存状态。
3. 核对成功且符合条件时，Ctrl+Enter 选择「保存原文件」，输入 SAVE 并确认。独立 Linux 代理复查路径和内容、执行交换并保留备份。操作结果不明时先检查原路径和备份。参见[适用范围与恢复](../../crates/remote-agent/README.md)。

![本机模拟远端保存检查](../media/review10.png)

[736 × 521 窄窗口](../media/compact10.png)。另可在同一 CSS、SCSS 或 Less 文档请求定义与补全，需显式确认发送草稿并在代理端配置 Node.js 和可信 CSS 服务器。

## 交付范围

- 主要改动在 crates/app/src 的 view、motion、theme、backdrop、landscape、chime、bindings、appearance、review、language 与 smoke，另有 crates/editor/src/diff、crates/remote/src/browser/session/directory.rs 及 crates/remote-agent。
- 本地提供 Windows 安装包、便携包、源码、独立 Linux x86-64 代理及日志。原 Python 工程保持独立。
- 下一轮优先验证 100 标签、不同 DPI 和字体回退时的实际截断和输入延迟，再验证外部写入竞争、真实异地断线和跨文件语言服务。当前没有跨平台桌面验收、72 小时稳定性或正式发布结论。
