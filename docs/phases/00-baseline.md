# 阶段 00 · 确定迁移基线

[阶段索引](README.md) · [下一阶段](01-research.md)

**0.1 已完成源码清点和有限运行对照。** 本阶段用于确定迁移对象、旧行为和复测条件。源码分析和启动测试分别使用两份不同版本的材料。

## 已交付

| 材料 | 可核对的结论 |
|---|---|
| [迁移审计](../migration.md) | 2026-12-18.2 源码快照，覆盖界面、原生核心、数据流、授权来源及功能迁移映射 |
| [逐文件清单](../module-deps.csv) | 1,367 个文件的路径、大小、SHA-256 和静态依赖。352 个文件经语法树解析，86 个文件提取直接包含关系，其余 929 个仅登记 |
| [Windows 对照记录](../performance/windows.md) | 2026-12-18.1 同哈希预览副本在隔离配置下通过启动检查，渲染自测在两个后端均报告中文位置异常 |

旧工程 `qt_ui/main.py` 第 5194–9963 行的 MainWindow 含 279 个直接方法。第 5520 行启动 12 ms 定时器，第 9702 行开始逐会话更新。认证对话框会短暂停止整个窗口的定时器。迁移时应先隔离连接、绘制和认证的生命周期。

去除名称以 self_test 结尾的模块后，121 个 Qt 模块间有 360 条静态导入边和 6 组相互依赖的模块。函数内导入也在统计范围内。这些结构可用于定位拆分边界，无法直接证明出现启动故障。

## 如何重验

从 ForgeTerm 根目录运行以下只读检查。哈希命令使用保留的旧源码包，换机复核时需调整源路径。

~~~powershell
Get-FileHash -Algorithm SHA256 -LiteralPath 'D:/QQ/Download/WindTerm-Qt-source-2026-12-18.2.zip'
$rows = Import-Csv -LiteralPath ./docs/module-deps.csv
$rows.Count
$rows | Group-Object analysis | Select-Object Name, Count
$rows | Where-Object path -eq 'qt_ui/main.py' | Select-Object lines, sha256
~~~

源码包摘要应与[审计首段](../migration.md)一致。清单应返回 1,367 行，main.py 为 10,138 行。若摘要不同，应单独记录版本差异并重建索引。

## 剩余验收条件

- 用 .2 的独立构建和空配置复测启动、CMD 拖放、折行复制、会话关闭和认证期间的其他标签输出。保持原用户资料只读。
- 按相同字体、DPI 和窗口尺寸重跑旧版 `qt_ui/render_self_test.py` 第 80 行异常，在[新绘制路径](../../crates/app/src/view.rs)上保留对应截图与字符坐标。
- 用同一单位、同一负载和同一采样窗口记录新旧版本的资源占用。旧作者的历史报告和本机 0.1 实测应分列。
