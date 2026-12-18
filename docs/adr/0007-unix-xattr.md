# ADR 0007 · 修复 GPUI 间接依赖的 Unix 构建

2026-12-18。适用于 0.5.0 Windows 归档后的源码。问题复现见 [Ubuntu job 154996131113](https://github.com/Gary-KU/Orion-Forge/actions/runs/50254055533/job/154996131113)。

GPUI 0.2.2 的 HTTP 客户端依赖 zed-async-tar 0.5.0-zed。它在 Unix 平台引入 xattr 0.2.3。后者使用 Linux 上已从 libc 移除的 ENOATTR，编译时报 E0425。相关背景见 [libc 上游讨论](https://github.com/rust-lang/libc/issues/1356)。当前工作区中的其他组件要求新版 libc，统一降级会扩大改动范围。

检查 zed-async-tar 的 `src/entry.rs` 与两个版本 xattr 的 `src/lib.rs` 后，确认该归档库只调用 `set`，参数与错误返回兼容，默认均作用于链接本身。[本地适配包](../../compat/xattr/src/lib.rs)只转导 xattr 1.7 的这一项 API，声明的 0.2.4 为本地兼容版本，禁止发布。未复制上游实现。保留原有 I/O 错误和文件扩展属性写入，Windows 不解析这一 Unix 依赖。

Cargo.lock 仍使用 libc 0.2.191，Unix 侧引入 xattr 1.7.0（MIT OR Apache-2.0）。Windows 清单不涵盖 Unix 的许可归档。上游升级后应删除根清单的 patch、exclude 和本地适配包，再验证依赖树。单独的 Windows Clippy 失败来自 SSH 参数测试中的分组迭代写法，改用等价的固定长度切片，保留现有测试断言。
