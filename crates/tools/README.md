# forge-tools

此库通过标准输入和标准输出连接独立的 LSP 语言服务器和 DAP 调试适配器。0.3 支持 CSS、SCSS、Less 补全与文档内定义跳转，见[编辑器验收](../../docs/phases/05-editor.md)。0.7 加入本机原生程序的断点、调用栈、局部变量和单步调试会话，见[阶段 06](../../docs/phases/06-remote-debug.md)。语言服务器和调试器由运行环境提供。

## LSP 语言服务示例

0.6 的桌面端调用 [workspace::Session](src/workspace.rs)。F12 和 Shift+F12 共用活动文档快照，项目切换后释放旧服务。只有明确授权过的项目可以启动外部项目语言服务。各语言的环境变量、权限边界和实测范围见[阶段 05](../../docs/phases/05-editor.md)。

需要 Node.js 和可从标准输入输出通信的语言服务器。以下 PowerShell 示例使用 VS Code 所带的 CSS 服务器，执行前按本机安装位置调整第一行。文档内容从管道传入，URI 标识内存文档，无须写入样例文件。

~~~powershell
$server = 'C:/Program Files/Microsoft VS Code/resources/app/extensions/css-language-features/server/dist/node/cssServerMain.js'
$css = ':root { --accent: red; } .card { color: var(--accent); }'
$css | cargo run -p forge-tools --example lsp -- file:///sample.css css 35 48 node $server --stdio
~~~

位置参数依次为文档 URI、语言标识、补全位置、定义位置、服务器程序及可选参数。示例按 UTF-8 字节偏移接收两个位置，均从零开始。第 35 字节位于 color 内，第 48 字节位于变量引用中。示例输出补全数、前五项及定义位置。该 CSS 的变量定义位于第 0 行第 8 至 16 列，结束列不包含在内。不同服务器版本的补全数量可能不同。

### API 和限制

- lsp::LspClient::start 发送 initialize 并等待响应，协商 UTF-16 坐标后发送 initialized。Position::at 负责转换 UTF-8 字节偏移，拒绝字符内部及 CRLF 两字节之间的位置。
- did_open 使用初始版本 1。did_change 自动递增版本，全量服务器接收完整文本，增量服务器接收替换原文整个范围的单次编辑。适配器只记录上次文档结尾位置和版本，未实现最小差异计算。每条报文仍受 4 MiB 上限约束。
- completion 和 definition 返回原始 JSON 值，业务方处理数组、对象或空结果。did_close 关闭文档。shutdown 等待关停确认，再发送 exit 并等待进程退出。示例的单次请求和退出等待时限分别为 10 秒。
- 此客户端同步等待一个请求的响应，请在工作线程使用。等待期间通过回调转发诊断等通知，空闲时不会主动收取。拒绝服务器主动发起的调用，不执行工作区编辑。出现超时、协议错位或连接中断后应丢弃客户端并重启。
- cargo test -p forge-tools 会启动两个独立的模拟服务器进程，分别覆盖全量和增量同步，同时验证 UTF-16 坐标、反向请求拒绝、补全、定义和正常退出。

## 0.8 本地调试会话

[debug::Session](src/debug.rs) 由后台工作线程独占。启动前核对适配器、原生程序和已保存源码的绝对路径。目标需要匹配的调试符号。启动会执行程序，只选择已获授权、可信的文件。文件头与路径检查不能代替身份核验。

1. `Session::start_cancellable(launch, cancel)` 直接启动 lldb-dap，以标准输入输出通信。用 `Launch.lines` 传入同一文件的 1 至 64 个行号，从 1 开始，按升序排列且不重复。一次 setBreakpoints 提交整组。每个响应项都应已验证，若返回具体行号则必须与请求一致。缺项、额外项、未验证或移行会中止会话。支持 launch 回包晚于 configurationDone、暂停事件先于控制回包两种顺序。
2. `Outcome::Paused` 给出停止原因、至多 24 个调用栈帧和栈顶至多 64 个局部变量。单项名称或值最多保留 240 个字符及省略号，去除控制字符。源码路径只用于核对已打开的文件。行号 0 表示没有源码位置。
3. `resume(true)` 单步越过，`resume(false)` 继续。程序退出时返回 `Outcome::Exited`。启动配置、执行控制应答与暂停检查各有 20 秒时限，程序运行中没有空闲超时。
4. 运行中设置共享取消标记，阻塞接收每 50 毫秒检查一次。暂停时调用 `stop()`。会话请求终止调试目标，至多等待 2 秒确认。Windows 在发送第一条协议消息前绑定独立 Job Object 并在关闭时回收该作业内的进程。Unix 异常中断时仅保证回收直接子进程。

对照 LLVM 21.1.8 的 [启动实现](https://github.com/llvm/llvm-project/blob/llvmorg-21.1.8/lldb/tools/lldb-dap/Handler/LaunchRequestHandler.cpp)、[初始化选项](https://github.com/llvm/llvm-project/blob/llvmorg-21.1.8/lldb/tools/lldb-dap/Protocol/ProtocolRequests.cpp)及[变量范围](https://github.com/llvm/llvm-project/blob/llvmorg-21.1.8/lldb/tools/lldb-dap/Handler/ScopesRequestHandler.cpp)。会话关闭 LLDB 自动加载初始化文件和参数的 shell 展开，保留 ASLR。暂不支持附加进程、跨文件断点、运行中改变断点、修改变量或远程调试。

图形界面用 F9 切换当前行，Shift+F9 清除整组，F5 选择本地程序并核对路径及行号。在另一文档按 F9 会替换原断点组。编辑、保存后版本变化或重新打开文件均需要重新设点。关闭窗口不保存断点。[协议测试](tests/protocol/debugger.rs)覆盖部分成功与连续两次暂停。[窗口测试](../../benchmarks/debug.ps1)在 Rust 样例的两个断点之间做一次单步，另检查再次启动和主动停止。

## DAP 调试示例

安装与目标程序匹配的 lldb-dap，准备带调试符号的可执行程序及对应源码。在项目根目录将下列路径替换为实际绝对路径，最后一个参数是从 1 开始的行号。

~~~powershell
cargo run -p forge-tools --example debug -- "C:/LLVM/bin/lldb-dap.exe" "D:/dev/demo.exe" "D:/dev/main.cpp" 42
~~~

示例在收到初始化响应后发出 launch，等到 initialized 事件再设置断点。支持 configurationDone 的适配器会收到相应确认。断点能否绑定请查看适配器返回的 verified 值。命中断点后按回车继续，输入 q 再回车请求终止。示例在 120 秒没有新消息时超时退出。

## 复用与边界

- DapClient 的请求方法返回序号。通过 recv 收取事件和响应，按 request_seq 关联乱序响应。业务层需处理 success 为 false 的响应。其他命令可以调用 request 并传入 JSON 对象。清空某文件的断点时传入空行号数组。
- stop 消耗客户端，发送 disconnect 并请求终止目标，等待确认到指定时限。超时或丢弃客户端时强制回收直接子进程。调试目标及其他后代进程的终止取决于适配器，无法保证一起退出。
- transport::ToolProcess 也可独立用于其他 Content-Length 协议工具。帧头上限 8 KiB，正文上限 4 MiB，收发队列各 8 帧，DAP 最多 256 个未完成请求，LSP 每次等待一个响应。写队列满时返回 WouldBlock，recv 到期返回 TimedOut。不可恢复的协议错误应丢弃客户端并重启适配器。
- 仅支持 stdio，拒绝反向请求，包括 runInTerminal。进程隔离不提供权限沙箱。只运行可信程序和适配器，标准错误固定继承父进程，以免无人读取的错误管道阻塞工具。
- 运行 cargo test -p forge-tools 可验证分帧、非法长度、真实子进程模拟调试、乱序响应、拒绝反向请求和超时清理。模拟测试不依赖真实调试器。
