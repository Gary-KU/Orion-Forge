# ADR 0009 · 按窗口持有图形 SFTP 通道与本地调试会话

2026-12-18，0.7 Windows 预览。[实测与复现](../performance/0.7-windows.md)

## 远程目录

0.6 的图形浏览依赖多个 OpenSSH 批处理进程。重复列目录需要支付客户端启动、认证和子系统协商开销。现由系统 OpenSSH 负责密钥、加密及主机验证，Rust 使用标准输入输出传输 [SFTP v3](https://datatracker.ietf.org/doc/html/draft-ietf-secsh-filexfer-02) 的子集。字段与 [OpenSSH 操作码](https://github.com/openssh/openssh-portable/blob/master/sftp.h) 对照。保持与系统配置和已有信任记录的一致性。原生 Rust SSH 后端仍需独立验证密钥提供方、代理和用户配置兼容性。

图形命令进入 [Worker](../../crates/app/src/files.rs)，每窗口最多一项执行、一项等待。过期读请求丢弃，队满明确返回忙。已接收的创建命令独立于面板生命周期。工作线程独占 [ReadSession](../../crates/remote/src/browser/session.rs)，按目标切换和空闲时间关闭。每包限 256 KiB，核对长度、请求号和返回类型。逐级 LSTAT，普通文件打开后核对 FSTAT，大小上限 1 MiB。目录限制 10,000 项、2 MiB。故障丢弃通道，只读请求最多重试一次。

传输队列继续独立批处理，已验证的防覆盖和修订发布路径保持原样。新建目录只发一次请求。远端路径竞态和确认丢失仍可能发生。单通道减少握手成本，大文件的串行分块读取仍受网络往返时间影响。需先测广域网带宽和时延，再决定是否引入流水线和传输复用。

## 本机调试

一个后台线程持有一个适配器。控制队列和结果队列各一项。运行态不设程序执行期限，控制操作限时 20 秒，等待时每 50 毫秒检查取消。暂停后等待继续或单步。适配器可以在响应前发送事件，状态机同时处理事件和请求结果。停止时先请求断开并终止目标，再由传输层回收。Windows 使用 Job Object，Unix 异常退出时无法保证整个后代进程树都退出。

F9 绑定已保存文档的标识、版本和行号。程序和适配器由用户指定，启动确认默认取消。路径检查和格式检查无法证明文件可信。关闭 LLDB 初始化脚本和参数的 shell 展开，保留 ASLR。界面不会按调试器返回的路径任意打开文件。测试参见 [DAP 会话](../../crates/tools/src/debug.rs)、[LLVM 启动实现](https://github.com/llvm/llvm-project/blob/llvmorg-21.1.8/lldb/tools/lldb-dap/Handler/LaunchRequestHandler.cpp) 和 [窗口回归](../../crates/app/src/smoke/platform.rs)。

## 交付边界

Cargo.lock 仅更新应用版本。没有新增 Rust 依赖或拷贝上游实现。系统 OpenSSH 是远程功能所需外部工具。LLDB 和 clangd 分别用于可选调试与 C/C++ 导航。[MSYS2 LLDB 配方](https://github.com/msys2/MINGW-packages/blob/efc96badda99/mingw-w64-lldb/PKGBUILD) 用于筛选关闭 Python 绑定的测试构建。[rclone serve sftp](https://rclone.org/commands/rclone_serve_sftp/) 仅用于本机回环验收。这些工具均未打入安装包或便携包。
