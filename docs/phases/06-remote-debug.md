# 阶段 06 · 远程文档、传输队列与调试

[阶段索引](README.md) · [上一阶段](05-editor.md) · [下一阶段](07-performance.md) · [工具示例](../../crates/tools/README.md)

**0.3 的远程保存会在同一目录发布一份新修订，原文件保持不变。** 如果要让服务读取新内容，需要另外安排部署。对端必须允许创建目录、设置权限，并支持 OpenSSH 硬链接扩展。只写入本人独占修改的可信目录及其子目录，详见[阶段 04 的目录限制](04-sessions.md)。

## 使用路径

1. 通过「远程文件」或 SFTP 收藏打开已信任并允许公钥认证的主机。[目录面板](../../crates/app/src/picker.rs)中按 Enter 进入目录或下载到新的本地路径，R 刷新。批处理每次单独建连。
2. 选中普通文件按 E，在内存中编辑不超过 1 MiB 的 UTF-8 文本。重复打开同一目标会切回已有标签。带空字节或超限的文件需采用下载流程。
3. 修改后按 Ctrl+S，核对主机与远程路径再确认。以 `theme.css` 为例，成功后产生 `theme.ft-rev-<32 位十六进制标识>.css`。标签切换到新路径，下次保存以该修订为基线。连续发布会替换名称中的有效修订后缀。
4. 按 U 选择本地普通文件并确认，将其按原文件名上传到当前远程目录。已有同名目标时停止。队列中选择等待项后按 Delete 取消，已开始的任务不能通过此操作中止。

## 数据与失败处理

| 环节 | 实现与限制 |
|---|---|
| 队列 | [transfer.rs](../../crates/app/src/transfer.rs) 串行执行，活动与等待任务合计上限 16，保留最近 32 条结束记录。同一远程文件同时只接受一个发布任务 |
| 版本 | 入队时保存原文、修改文本和修订号。[编辑器](../../crates/editor/src/remote.rs) 仅在成功后标记已提交的版本。等待期间继续输入，完成后新编辑仍显示未保存 |
| 上传 | [修订与上传](../../crates/remote/src/browser/revision.rs) 检查源文件长度和修改时间，先在本地暂存，再向远端临时目录上传。即使编辑器本身只用内存，传输期间也会短时写入本地磁盘 |
| 冲突 | 上传前和创建硬链接前分别读取远端文本并与原文比较。发现外部修改时停止，应保留编辑内容并重新核对。比较与建立硬链接之间仍存在时间窗口，SFTP 不提供跨操作事务 |
| 发布 | 远端暂存目录权限设为 700，内容设为 600。硬链接只创建新目录项，不支持时操作失败。若报告清理失败或未确认成功，先检查目标及提示的暂存路径，再决定是否重试 |

## 语言服务与调试边界

- CSS、SCSS、Less 通过[桌面适配](../../crates/tools/src/desktop.rs)请求补全或 F12 定义跳转。远程文件名只用于识别语言。服务在本机启动，接收当前完整文本和临时 URI，不附工程根或远端路径。请使用可信服务。具体坐标示例见[阶段 05](05-editor.md)。
- [进程传输层](../../crates/tools/src/transport.rs)限制帧头 8 KiB、正文 4 MiB、每个方向 8 帧。服务进程以当前用户权限运行，直接子进程回收不保证它启动的所有后代也已退出。
- [调试客户端](../../crates/tools/src/lib.rs)提供启动、断点、继续和关闭接口。[模拟 DAP](../../crates/tools/tests/protocol.rs)验证乱序回包、反向请求与超时回收。尚无真实调试器断点命中、跨机代理或图形调试工作流的验收结果。

## 如何重验

在根目录执行。第三条需要可信的 CSS 服务。最后一条要求 `FORGETERM_TEST_SFTP_SERVER` 指向本机 OpenSSH sftp-server 并保证其运行库可用，配置示例见[阶段 04](04-sessions.md)。

~~~powershell
cargo test --locked -p forge-remote -p forge-editor
cargo test --locked -p forge-tools --all-targets
cargo test --locked -p forge-tools --lib installed_css -- --ignored --nocapture
cargo test --locked -p forge-remote --lib local_ -- --ignored --nocapture
~~~

[0.2 本机记录](../performance/0.2-windows.md)覆盖列表和下载。0.3 新增本地子系统用例检验拒绝硬链接、同名冲突、原文变化、修订读回和原文件保持。该用例直接使用本地进程，绕过 TCP、SSH 身份认证和图形选择流程。远端真实权限、断网恢复、跨窗口竞争和任务续传需在获授权的测试主机另行验收。
