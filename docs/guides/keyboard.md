# ForgeTerm 0.14.25 键盘速查

在终端和编辑器之间来回切换，直接按 **Ctrl+1** 回第一个标签、**Ctrl+2** 到第二个。想先看标签名再决定，按 **Ctrl+Shift+F6**，用 ← → 移动边框，Enter 打开，Esc 取消。窄窗口会把焦点所在的标签滚入视野。

## 工作台

| 操作 | 默认按键 |
|---|---|
| 在主区、左侧栏、右侧栏和标签栏间循环 | Ctrl+F6，反向加 Shift |
| 返回主区 | Esc，弹窗或筛选框打开时先退出当前层 |
| 直接切换标签 | Ctrl+1 至 Ctrl+9，Ctrl+Tab 下一个，Ctrl+Shift+Tab 上一个 |
| 标签超过九个 | Ctrl+Shift+P，输入 #12、文件名或主机名，↑ ↓ 选择，Enter 打开 |
| 切换分屏，最大化或还原 | Ctrl+Alt+← / →，Ctrl+Alt+Enter |
| 左侧栏 | ↑ ↓ 或 Tab 移动，→ 进入分区，Enter 激活。在本地文件树中 ← 收起或返回上级，→ 展开或进入 |
| 会话筛选 | 左侧会话展开时按 / 或 Ctrl+F，输入后按 ↓ 进入结果，确认目标后 Enter |
| 右侧栏 | ← 会话，→ 快捷键，Tab 进入列表，PageUp / PageDown 翻阅速查 |
| 搜索操作 | Ctrl+K，可搜“聚焦”“串口控制”等，命令是否可用取决于当前会话 |
| 快捷命令 | Ctrl+Shift+K，Ctrl+N 新建，F2 编辑，Ctrl+Delete 进入删除确认 |
| 代码与终端 | Ctrl+Shift+J 切换关联的代码和 SSH 终端，F12 跳定义，Alt+← 返回，Ctrl+S 保存 |

## 设置和弹窗

- **Ctrl+,** 打开设置。Ctrl+Tab 切分类，加 Shift 反向。Tab、Shift+Tab 或方向键移动，Space 或 Enter 激活。Ctrl+F 搜索，↓ 进入结果。快捷键页可以搜索固定导航键，这组按键只读。
- **新建会话**中，Ctrl+Tab 切协议，Tab 或 Shift+Tab 在输入框与选项间移动。字段内按 Enter 可能直接保存或连接，请先确认目标。
- **SSH 主机管理**中，Ctrl+N 新增，F2 编辑，F5 刷新，Ctrl+Tab 切换已移除列表。
- **查找**时 Alt+C 切换大小写匹配。替换模式下 Ctrl+Enter 替换一处，Ctrl+Alt+Enter 全部替换。
- **串口控制**中，Tab 或方向键移动，Enter 或 Space 执行，Esc 离开。操作 DTR、RTS 等控制线可能复位开发板。
- 远程工具安装等需要明确点击授权的操作仍保留原确认方式。系统文件对话框使用系统键位。

焦点在终端正文时，新导航不会接管裸 Tab、F6、Esc、Ctrl+C、Ctrl+D、Ctrl+R。若 Vim 或 tmux 已将 Ctrl+F6 自定义为命令，该组合会由 ForgeTerm 优先处理。其他可改绑命令以本机快捷键设置为准。
