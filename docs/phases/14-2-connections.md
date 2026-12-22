# 0.14.2 · 连接表单、提示音和天气预览

## 连接与收藏

在「会话 → 新建会话」按 Ctrl+Tab 切换 SSH、Shell、串口和 Telnet。每页保留各自的草稿。Tab 和 Shift+Tab 移动到相邻输入项。填写收藏后，Ctrl+S 只保存，新建连接页的 Enter 发起连接。通过「收藏 SSH」或右键编辑 SSH 收藏进入时，Enter 只保存。此时需明确点击「保存并连接」才会启动 OpenSSH。

| 类型 | 直接操作 | 边界 |
| --- | --- | --- |
| 串口 | 点选在线或曾经使用的端口，设置波特率、数据位、校验、停止位和流控。高级选项包含 DTR、RTS、回显和 CR/LF/CRLF。 | Windows 合并串口枚举、DOS 设备名和 SetupAPI 的当前与历史记录。在线优先，组内按编号排列。点选只填入端口名，未连接设备可以提前保存。 |
| SSH | 主机名和别名支持筛选。选择已有条目或编辑收藏时分离用户名、主机和端口。保活可关闭或选 15、30、60 秒。 | 固定参数启动系统 OpenSSH。仅替换连接超时和保活两项。自动加载 ft 仍要求命令及目标完全匹配。 |
| Shell | 选择系统中可用的本地程序和启动目录。也可使用工作区目录。 | 仅接受受支持的程序和本地绝对目录。保存和启动时均检查目录。Shell 自身的初始化脚本可能改变目录或环境。 |
| Telnet | 主机和端口独立输入，默认端口为 23。对端请求终端类型时，按 RFC 1091 协商。 | 不传递用户提供的任意选项。Telnet 明文传输，仅适用于可信环境。 |

SSH 和 Telnet 的连接超时可选 5、10、30、60 秒。Telnet 的超时预算从地址解析完成后开始计算。SSH 和 Shell 设置子进程的 TERM，Telnet 在协商成功后应答同一组选项。候选值为 `xterm-256color`、`xterm` 和 `vt100`。实际生效的远端环境由服务端决定。数据模式和 UTF-8 提示为能力说明，未提供其他字符集转码。

串口页打开期间，后台每轮枚举后等待约 1.5 秒再扫描。离开页面、关闭或替换弹窗都会使旧结果失效。未变化的快照不请求重绘。发现端口无需尝试打开设备，也不能据此判断端口是否被别的程序占用。Windows 只接受规范的 COM0 到 COM4096 名称，不根据编号范围生成虚拟条目。

SSH 收藏读取旧版 `ForgeTerm/1` 和 `ForgeTerm/2`，自定义设置或描述使用 `ForgeTerm/3`。本地会话和设备的旧记录可省略新增设置。写入沿用锁、冲突核对和原子替换。旧版本可能无法读取新字段，降级前请备份配置。请勿把凭据放入描述。SFTP 收藏仍使用独立表单。

## 提示音与天气

「松木溪石」成功音使用短触点、多模态木质共振、延迟的气泡和浅滩流水。失败音采用更低的撞击与轻微回弹。「溪流」声景使用连续滤波水声、气泡和不规则水流变化。程序在 Rust 中实时生成音频，安装包不含预录 WAV。

从设置点击「预览极光」或「预览遮云」，工作区临时只挂载背景、天气和返回提示。点击、Esc 或计时结束后回到原设置页，保留滚动与搜索。计时从贴图可用后开始，普通预览约 3.6 秒，减少动效时显示约 1.8 秒静帧。长命令完成时的正常反馈不会遮挡操作。

## 参考录音和合成校准

Freesound 上以下七项录音的作者页均标注 [CC0](https://creativecommons.org/publicdomain/zero/1.0/)。分析使用公开的 HQ 预听文件，压缩编码会影响频谱。只在开发时提取统计特征。仓库、可执行文件和安装包均不包含这些录音。

| 材质 | 参考录音 | 对应调整 |
| --- | --- | --- |
| 木击 | [Weak_Hero · Knock_wood](https://freesound.org/people/Weak_Hero/sounds/584941/) | 木材接触声前段保留短促高频，起音后让两个低阶模态延续 |
| 木块落地 | [diakunik · Wood Dropping](https://freesound.org/people/diakunik/sounds/547383/) 和 [vibe_crc · Wood on floor](https://freesound.org/people/vibe_crc/sounds/59319/) | 同一木体以递减的时间间隔再接触地面，让摩擦声先于低频消退 |
| 林间流水 | [hanneswannerberger · Småland](https://freesound.org/people/hanneswannerberger/sounds/275627/) 和 [BurghRecords · Aviemore](https://freesound.org/people/BurghRecords/sounds/415151/) | 低层水流、中层冲刷、湍流、细碎飞沫各自变化，左右声道保留共同的中心 |
| 浅滩与气泡 | [gfrog · Whittington Creek](https://freesound.org/people/gfrog/sounds/190506/) 和 [cognito perceptu · Creek burbling](https://freesound.org/people/cognito%20perceptu/sounds/370870/) | 气泡簇与飞沫联动，起点、大小、间隔持续变化 |

参考木击在 2 ms 均方根峰前约 11 ms 起算，取前 45 ms 和随后 75 ms。声道取均值，用 16384 点 FFT 的功率加权频率计算频谱重心。合成音只分析前 120 ms 内的木击，避开水声。固定种子 2026 的成功音由旧版约 413 → 339 Hz 变为 436 → 198 Hz，参考敲击约 490 → 199 Hz。失败音为 364 → 201 Hz，参考木块落地为 468 → 206 Hz。低沉的失败音刻意保留较轻的高频。

流水实录跳过起止各 0.8 秒，最多分析前 25 秒。合成音去掉首尾各 1.5 秒淡化区，均使用 4096 点 Welch 功率谱，两声道功率平均。四段实录的重心为 2361–3017 Hz。合成溪流从旧版 245 Hz 调整到 2162 Hz，保留偏柔和的高频。20 ms 分段的能量 P90 与 P10 相差约 3.59 dB。以上数据用于校准频段与动态，不能代替人工听感判断。

## Windows 验证

```powershell
cargo test --locked --offline --workspace
cargo clippy --locked --offline --workspace --tests --no-deps -- -D warnings
cargo clippy --locked --offline --workspace --all-targets --no-deps -- -D warnings
cargo build --release --locked --offline -p forgeterm
```

本轮 Windows x64 工作区结果为 644 通过、0 失败、31 默认忽略。另单独运行 Windows waveOut 静音输出、OpenSSH 检查、本机 SFTP 子系统和 Bash 集成测试。Telnet 用本机回环验证三种终端类型。GPUI 冒烟覆盖新建与编辑收藏、保存未发起连接、预览返回与设置状态保留。天气点击测试在窗口上调用绑定的回调，未代替系统鼠标命中测试。

使用 `FORGETERM_TEST_AUDIO_DIR` 指向新的空目录，运行 `cargo test --locked --offline -p forgeterm --bin forgeterm render_woodstone_stems -- --ignored --nocapture` 导出固定种子、48 kHz 双声道交织 f32le 文件。FFmpeg 转为 PCM 24 位，Sound Skills 的 `audio_kit.py check` 测量如下。试听文件取自混合前的音源，实际音量还取决于用户设置。

| 样本 | 时长 | 峰值 dBFS | LUFS | 削波样本 |
| --- | ---: | ---: | ---: | ---: |
| 成功 | 2.2 s | -7.00 | -28.1 | 0 |
| 失败 | 1.6 s | -10.00 | -30.4 | 0 |
| 溪流 | 8.0 s | -8.62 | -20.4 | 0 |

本轮安装包通过独立目录提取、7 个文件核对、非空目录拒绝和启动测试。窗口标题栏测试连续两轮通过，100 标签动效测试的 512 ms 空闲区间记录到 0 次工作区重绘。该区间不能代表长期空闲表现。

本地 Git Bash 与 SFTP 夹具的 `--smoke-bridge` 在 `ft timer.rs:8` 出现一次超时，同一份 Release 程序不改参数连续重跑 4 次通过，之后又调整了音频参数并重新构建。0.14.0 也有[同一位置的记录](14-project-index.md)。根因待确认。音频校准后的最终版本通过远端桥接、外观、设置、会话、编辑器、背景和工作区七组冒烟测试，另通过两项原生窗口标题栏测试。

本机仅检测到离线串口记录。仍需在实体 USB 转串口设备上测试插拔、控制线和实际通信，使用真实服务器确认交互登录及远端 TERM，并通过听音判断音色。
