# ForgeTerm 运行时与开发工具源码调研

这份记录回答三个问题。终端输出过快时，哪些工作可以合并？编辑和调试的后台结果如何避免覆盖新状态？为这些需求引入新的运行时、解析器或原生库是否值得？

研究范围为下表列出的七个提交中的关键路径。代码链接固定到读取时的提交和行号。许可列指项目根目录的许可文件，第三方语法包、适配器与传递依赖另行核查。下文区分了本地已有实现、建议和待测指标，没有移植上游源码，也没有将源码分析当作实测结果。

| 上游 | 提交 | 许可 | 对 ForgeTerm 的决定 |
|---|---|---|---|
| Rio | [d15fc39c54](https://github.com/raphamorim/rio/commit/d15fc39c5424279f98b926d8f9048e9d8f38a666) | [MIT](https://github.com/raphamorim/rio/blob/d15fc39c5424279f98b926d8f9048e9d8f38a666/LICENSE) | 沿用现有网格，合并重绘通知 |
| Lapce | [c3657fbcb4](https://github.com/lapce/lapce/commit/c3657fbcb4d12d6307c4303d310431dc0d52b197) | [Apache-2.0](https://github.com/lapce/lapce/blob/c3657fbcb4d12d6307c4303d310431dc0d52b197/LICENSE) | 分开处理版本化编辑任务与调试协议 |
| Tokio | [c0187b1b03](https://github.com/tokio-rs/tokio/commit/c0187b1b035d88c25f42d1fc3e60011791ad8196) | [MIT](https://github.com/tokio-rs/tokio/blob/c0187b1b035d88c25f42d1fc3e60011791ad8196/LICENSE) | 保留有界队列，不为阻塞式 PTY 另建运行时 |
| Russh | [783e717f41](https://github.com/Eugeny/russh/commit/783e717f416b0d57b4d85ffb64de6853fb519634) | [Apache-2.0](https://github.com/Eugeny/russh/blob/783e717f416b0d57b4d85ffb64de6853fb519634/LICENSE.txt) | 保留 OpenSSH，内嵌通道另行验证 |
| ripgrep | [3e85c6c148](https://github.com/BurntSushi/ripgrep/commit/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f) | [MIT 或 Unlicense](https://github.com/BurntSushi/ripgrep/blob/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f/COPYING) | 文档内直接搜索，工作区搜索另设预算 |
| Tree-sitter | [c143add4ae](https://github.com/tree-sitter/tree-sitter/commit/c143add4ae025fccec669cefe2344857e8443f05) | [MIT](https://github.com/tree-sitter/tree-sitter/blob/c143add4ae025fccec669cefe2344857e8443f05/LICENSE) | 保留轻量高亮，按语言试验增量语法树 |
| simdutf | [a0b2c78a96](https://github.com/simdutf/simdutf/commit/a0b2c78a96d24bad3e4aafae64cea4a4d17ab4f2) | [MIT](https://github.com/simdutf/simdutf/blob/a0b2c78a96d24bad3e4aafae64cea4a4d17ab4f2/LICENSE-MIT) 与 [Apache-2.0](https://github.com/simdutf/simdutf/blob/a0b2c78a96d24bad3e4aafae64cea4a4d17ab4f2/LICENSE-APACHE) 许可文件 | 保留流式解码，暂缓 C++ 依赖 |

## ADR-R01　只合并重绘信号，完整保留 PTY 字节顺序

**Rio 的实现。** [Storage 的字段](https://github.com/raphamorim/rio/blob/d15fc39c5424279f98b926d8f9048e9d8f38a666/rio-vt/src/crosswords/grid/storage.rs#L33-L63)将可见行数、有效行数和实际分配的行分开。滚动用 [rotate 与 compute_index](https://github.com/raphamorim/rio/blob/d15fc39c5424279f98b926d8f9048e9d8f38a666/rio-vt/src/crosswords/grid/storage.rs#L309-L366)改变环形起点并映射下标，常规整环旋转无需搬动每行。缩短历史后，[truncate](https://github.com/raphamorim/rio/blob/d15fc39c5424279f98b926d8f9048e9d8f38a666/rio-vt/src/crosswords/grid/storage.rs#L134-L169)保留一定数量的空闲行供下一次扩容。这样降低反复调窗时的分配频率，代价是释放逻辑行后仍持有一些容量。行数上限也不能约束所有列宽下的字节数。

[Scheduler](https://github.com/raphamorim/rio/blob/d15fc39c5424279f98b926d8f9048e9d8f38a666/frontends/rioterm/src/scheduler.rs#L45-L126)按截止时间插入定时器，到期后发事件并返回下一个截止时间。队首检查便宜，插入和按 ID 取消需扫描。每次输出都建定时器会增加不必要的查找和唤醒。

**已采用。** [forge-terminal](../crates/terminal/src/lib.rs)让同一解析器顺序消费读取块，历史为 4,000 行，重绘通知容量为 1。通知已在队列中时，新数据仍进入解析器。网格由 alacritty_terminal 维护，避免在 UI 再缓存一份完整历史。[窗口](../crates/app/src/main.rs)在收到通知后合并更新。后续应验证后台会话通知是否会重复进入前台会话的锁，切换标签时应能从最新网格重建视图。

## ADR-R02　文档结果带版本，调试响应带请求序号

**Lapce 的实现。** [trigger_syntax_change](https://github.com/lapce/lapce/blob/c3657fbcb4d12d6307c4303d310431dc0d52b197/lapce-app/src/doc.rs#L838-L861)捕获文档版本与文本快照，通知上一轮解析取消，将本轮工作提交给 Rayon，回到界面时再次比对版本。取消减少无效计算，提交前的版本检查保证晚到的旧结果不会覆盖新状态。每个未完成的任务仍可能保留旧文本和语法对象，应限制并行解析数量。

调试端通过 [独立进程和写线程](https://github.com/lapce/lapce/blob/c3657fbcb4d12d6307c4303d310431dc0d52b197/lapce-proxy/src/plugin/dap.rs#L97-L124)传输带长度的 JSON。[DapRpcHandler](https://github.com/lapce/lapce/blob/c3657fbcb4d12d6307c4303d310431dc0d52b197/lapce-proxy/src/plugin/dap.rs#L434-L462)使用多条无界通道，另有待回复请求表。[响应分派](https://github.com/lapce/lapce/blob/c3657fbcb4d12d6307c4303d310431dc0d52b197/lapce-proxy/src/plugin/dap.rs#L574-L615)按 request_seq 查表，同时把事件和反向请求分流。若适配器只读不答，队列和待回复表是两处不同的积压点。

**部分采用。** [forge-tools](../crates/tools/src/lib.rs)提供调试客户端，[传输层](../crates/tools/src/transport.rs)限制每帧 4 MiB、每方向 8 帧、待回复请求 256 个。仅收发队列中满载的有效正文就可能达到 64 MiB，另有线程在途缓冲、序列化开销和解析后对象。这些限制不等于进程内存上限。反向请求明确返回失败，适配器未接入 GUI。现有 [Rope 文档](../crates/editor/src/lib.rs)若增加后台解析，建议每个文档仅保留一份运行中快照和一个最新待处理版本。

## ADR-R03　用容量和字节数共同限制积压

**Tokio 的实现。** 多线程调度器的 [next_task 和 steal_work](https://github.com/tokio-rs/tokio/blob/c0187b1b035d88c25f42d1fc3e60011791ad8196/tokio/src/runtime/scheduler/multi_thread/worker.rs#L1078-L1190)交替检查本地任务与全局注入队列，空闲时向其他工作线程取任务。[LIFO 槽和协作预算](https://github.com/tokio-rs/tokio/blob/c0187b1b035d88c25f42d1fc3e60011791ad8196/tokio/src/runtime/scheduler/multi_thread/worker.rs#L718-L794)有助于刚被唤醒的相关任务快速交接，连续优先执行受限。阻塞系统调用和长时间不交还控制权的同步循环仍然会占据工作线程。

[有界 MPSC](https://github.com/tokio-rs/tokio/blob/c0187b1b035d88c25f42d1fc3e60011791ad8196/tokio/src/sync/mpsc/bounded.rs#L159-L172)以信号量管理容量。[send](https://github.com/tokio-rs/tokio/blob/c0187b1b035d88c25f42d1fc3e60011791ad8196/tokio/src/sync/mpsc/bounded.rs#L816-L825)等待许可，[try_send](https://github.com/tokio-rs/tokio/blob/c0187b1b035d88c25f42d1fc3e60011791ad8196/tokio/src/sync/mpsc/bounded.rs#L924-L934)区分队满和已关闭。许可计量消息个数。若元素是可变长度字节串，一条消息也可能占用大量内存。

**已采用容量策略。** [终端输入](../crates/terminal/src/lib.rs)分别限制 128 个排队项、单次 1 MiB 和待处理 2 MiB，入口不阻塞 GUI。终端使用独立阻塞线程与 GPUI 异步唤醒，暂不直接引入另一套运行时。会话数增大时，线程栈和上下文切换可能成为成本。先比较 1、8、32 会话时的线程数、私有工作集、空闲唤醒次数和前台按键延迟，再评估共享 I/O 调度。

## ADR-R04　先用系统 SSH，把流量控制与主机信任分开

**Russh 的实现。** [channel_open_session](https://github.com/Eugeny/russh/blob/783e717f416b0d57b4d85ffb64de6853fb519634/russh/src/client/mod.rs#L870-L880)为逻辑通道创建受配置限制的消息队列。[ChannelTx](https://github.com/Eugeny/russh/blob/783e717f416b0d57b4d85ffb64de6853fb519634/russh/src/channels/io/tx.rs#L83-L149)按远端窗口、包长上限与输入长度的最小值决定本次写入。窗口耗尽时释放锁并等待通知。获得可写额度后，代码复制该段字节并等发送队列许可。远端窗口和本机队列分别限制在途字节与消息积压，发送中的对象仍可能持有已复制的数据。

[密钥交换的检查路径](https://github.com/Eugeny/russh/blob/783e717f416b0d57b4d85ffb64de6853fb519634/russh/src/client/mod.rs#L2093-L2106)让处理器判断证书或主机密钥，[默认处理器](https://github.com/Eugeny/russh/blob/783e717f416b0d57b4d85ffb64de6853fb519634/russh/src/client/mod.rs#L2873-L2878)拒绝未明确信任的主机。将 SSH 嵌入程序意味着客户端还需承担主机记录、变更提示、身份验证交互与重连状态管理。

**已采用外部客户端。** [forge-remote](../crates/remote/src/lib.rs)把目标和参数分别传给系统 ssh 或 sftp，指定 StrictHostKeyChecking=ask，并关闭 DNS 自动信任。保留系统配置和交互，代价是每次启动独立进程，界面暂不能直接操作结构化 SFTP 请求。只有在实测多通道复用收益足够且能通过首次连接、密钥变更和拒绝连接测试后，再考虑内嵌实现。

## ADR-R05　按数据来源区分文档查找和跨文件搜索

**ripgrep 的实现。** [search_file_maybe_path](https://github.com/BurntSushi/ripgrep/blob/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f/crates/searcher/src/searcher/mod.rs#L693-L742)在可用时直接搜索映射切片，需要跨行匹配且不能映射时可能读入整文件，普通读取走流式路径。[行缓冲区](https://github.com/BurntSushi/ripgrep/blob/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f/crates/searcher/src/line_buffer.rs#L406-L522)保留未消费的尾部并按需扩容。单行巨大的文件仍会放大内存需求。[heap_limit 对应的配置](https://github.com/BurntSushi/ripgrep/blob/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f/crates/searcher/src/searcher/mod.rs#L221-L238)将初始容量和允许增长量分开，达到限额后报错。该配置不覆盖结果集合和所有映射页。

**已采用文档内查找。** [find_next](../crates/editor/src/lib.rs)用 KMP 前缀表跨 Rope 块扫描，临时空间随查询长度增长。扫描仍可能占用界面线程。工作区搜索建议单独运行，逐批返回文件、行号及截断片段，同时限制并发文件数、单行大小和未消费结果总字节。更换查询后先取消旧搜索，再根据查询编号丢弃迟到的结果。当前查找范围限于打开的文档。

## ADR-R06　用增量语法树时，显式处理坐标与取消

**Tree-sitter 的实现。** [复制树](https://github.com/tree-sitter/tree-sitter/blob/c143add4ae025fccec669cefe2344857e8443f05/lib/src/tree.c#L27-L37)通过引用计数共享根节点，[编辑与变更区间](https://github.com/tree-sitter/tree-sitter/blob/c143add4ae025fccec669cefe2344857e8443f05/lib/src/tree.c#L97-L133)提供更新旧树坐标、比较两棵树的入口。[解析器接收旧树](https://github.com/tree-sitter/tree-sitter/blob/c143add4ae025fccec669cefe2344857e8443f05/lib/src/parser.c#L2360-L2401)后，[复用判定](https://github.com/tree-sitter/tree-sitter/blob/c143add4ae025fccec669cefe2344857e8443f05/lib/src/parser.c#L842-L944)会跳过发生变化、缺失、错误、易受上下文影响或扫描器状态不匹配的子树。一次小修改也可能扩大重算范围。[进度检查](https://github.com/tree-sitter/tree-sitter/blob/c143add4ae025fccec669cefe2344857e8443f05/lib/src/parser.c#L1767-L1785)按操作计数回调，可用于协作取消，无法保证每次编辑后立即停止。

**候选。** [现有高亮](../crates/editor/src/highlight.rs)仍按词法规则生成片段。试验时先选一种语言，由编辑器把 Rope 的字符偏移换成 UTF-8 字节偏移及行内字节列，按编辑顺序更新旧树。解析任务绑定文档版本，返回时先验版本再更新缓存。仅保存当前树与解析所需快照，避免撤销栈长期持有历次语法树。验证中文、组合字符、CRLF 和跨行注释，逐次对比增量解析与完整重建的结果。

## ADR-R07　保留跨块 UTF-8 状态，先测量再引入 SIMD

**simdutf 的实现。** [运行时选择](https://github.com/simdutf/simdutf/blob/a0b2c78a96d24bad3e4aafae64cea4a4d17ab4f2/src/implementation.cpp#L1521-L1556)按实现优先级检查处理器指令集支持。[utf8_checker](https://github.com/simdutf/simdutf/blob/a0b2c78a96d24bad3e4aafae64cea4a4d17ab4f2/src/generic/utf8_validation/utf8_lookup4_algorithm.h#L182-L238)在 64 字节输入块间保存上一向量和残缺序列状态。即使下一块全是 ASCII，也会检查上一块是否欠缺续字节。最终检查还会处理输入结束处的不完整序列。块间状态占用固定空间，调用方若为每个 PTY 读取块单独做完整字符串校验，仍会误判恰好跨读取边界的合法字符。

**暂缓引入。** 终端已有持续存在的解析器，原始流还包含控制序列。预先全量校验会额外扫描输入。先用 [拆分字节测试](../crates/terminal/src/tests.rs)检查跨块字符及终端控制序列，再分别测小块交互输入、大块日志和编辑器文件载入。只有在分析证实校验占主要耗时后，才评估额外原生构建、指令集回退和跨语言调用成本。

## 验证顺序

1. **终端。** 固定窗口大小、历史行数和输入数据，在后台持续输出的同时测前台输入至首帧延迟，报告中位数和第 95 百分位。切换标签后检查最终网格，区分可合并的通知和不可丢失的字节。
2. **工具。** 用慢读、乱序、无响应的模拟适配器逐步填满队列，记录正文峰值、私有内存和停止耗时。检查超时后直接子进程能否回收。
3. **编辑器。** 比较普通源码、单个超长行、跨块多字节文本的搜索与高亮。记录临时分配峰值、取消延迟和错版提交次数，再决定是否替换现有路径。
