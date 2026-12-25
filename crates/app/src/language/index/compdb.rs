//! Safe remote kernel `compile_commands.json` discovery, generation script
//! builder, and result parser for one-click F12 recovery.

fn safe_abs_posix(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 1024
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '\\'))
        && path.split('/').all(|seg| seg != "..")
}

fn posix_quote(path: &str) -> Result<String, &'static str> {
    if !safe_abs_posix(path) {
        return Err("远端路径包含不支持的字符或上级跳转，已取消");
    }
    Ok(format!("'{path}'"))
}

fn is_kernel_segment(name: &str) -> bool {
    name == "kernel" || name.starts_with("kernel-") || name.starts_with("linux-")
}

/// Detect the kernel source directory (e.g. `.../alps/kernel-5.10`) from the
/// active file path or authorized project root.
pub(crate) fn detect_kernel_dir(auth_root: &str, file_path: Option<&str>) -> Option<String> {
    let root = auth_root.trim_end_matches('/');
    if !safe_abs_posix(root) {
        return None;
    }
    if let Some(file) = file_path {
        let file = file.trim_end_matches('/');
        if safe_abs_posix(file)
            && let Some(rel) = file
                .strip_prefix(root)
                .and_then(|rest| rest.strip_prefix('/'))
        {
            let parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
            if parts.len() > 1 {
                for idx in (0..parts.len() - 1).rev() {
                    if is_kernel_segment(parts[idx]) {
                        let candidate = format!("{root}/{}", parts[..=idx].join("/"));
                        if safe_abs_posix(&candidate) {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }
    let base = root.rsplit('/').next().unwrap_or_default();
    if is_kernel_segment(base) {
        return Some(root.to_owned());
    }
    None
}

/// Detect the relative module directory for a remote source file inside
/// `auth_root` so one-click Ctags indexing can target the exact driver folder.
pub(crate) fn detect_module_dir(auth_root: &str, file_path: &str) -> Option<String> {
    let root = auth_root.trim_end_matches('/');
    let file = file_path.trim_end_matches('/');
    let rel = file.strip_prefix(root)?.strip_prefix('/')?;
    let (parent, _) = rel.rsplit_once('/')?;
    crate::language::index::valid_module(parent).then(|| parent.to_owned())
}

/// Identify legacy remote-agent error text that only checks `<auth_root>/compile_commands.json`
/// and lacks subproject upward lookup.
pub(crate) fn is_legacy_compdb_error(error: &str) -> bool {
    error.contains("Kernel 运行 scripts/clang-tools/gen_compile_commands.py")
}

/// Build a safe POSIX script that reuses an existing non-empty
/// `compile_commands.json` (instant), or runs `gen_compile_commands.py` with
/// automatic `KERNEL_OBJ` discovery under `../out` and `out`. When `sync_root`
/// is provided and differs from `kernel_dir`, copies the real file (never a
/// symlink) into `sync_root/compile_commands.json`.
pub(crate) fn build_script(
    kernel_dir: &str,
    sync_root: Option<&str>,
) -> Result<String, &'static str> {
    let q_kernel = posix_quote(kernel_dir)?;
    let sync_clause = match sync_root.map(|s| s.trim_end_matches('/')) {
        Some(root) if root != kernel_dir.trim_end_matches('/') => {
            let q_dest = posix_quote(&format!("{root}/compile_commands.json"))?;
            format!(
                "\nif cp compile_commands.json {q_dest}; then echo 'SYNCED=1'; else echo 'ERR:SYNC_FAIL'; exit 6; fi"
            )
        }
        _ => String::new(),
    };
    Ok(format!(
        "cd {q_kernel} || {{ echo 'ERR:MISSING_DIR'; exit 1; }}\n\
if [ -f compile_commands.json ] && [ \"$(wc -c < compile_commands.json)\" -gt 1024 ]; then\n\
  echo 'REUSED=1'\n\
else\n\
  [ -f scripts/clang-tools/gen_compile_commands.py ] || {{ echo 'ERR:NO_SCRIPT'; exit 2; }}\n\
  python3 scripts/clang-tools/gen_compile_commands.py -o compile_commands.json >/dev/null 2>&1 || true\n\
  if [ ! -s compile_commands.json ] || [ \"$(wc -c < compile_commands.json)\" -le 10 ]; then\n\
    OBJ=$(find ../out out -maxdepth 6 -type d -name KERNEL_OBJ 2>/dev/null | head -n 1)\n\
    if [ -z \"$OBJ\" ]; then CFG=$(find build ../out out -maxdepth 4 -type f -name .config 2>/dev/null | head -n 1); [ -n \"$CFG\" ] && OBJ=$(dirname \"$CFG\"); fi\n\
    if [ -z \"$OBJ\" ]; then echo 'ERR:NO_OBJ'; exit 3; fi\n\
    echo \"OBJ=$OBJ\"\n\
    python3 scripts/clang-tools/gen_compile_commands.py -d \"$OBJ\" -o compile_commands.json >/dev/null 2>&1 || {{ echo 'ERR:GEN_FAIL'; exit 4; }}\n\
  fi\n\
fi\n\
SZ=$(wc -c < compile_commands.json 2>/dev/null || echo 0)\n\
echo \"SIZE=$SZ\"\n\
if [ \"$SZ\" -le 10 ]; then echo 'ERR:EMPTY'; exit 5; fi{sync_clause}"
    ))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    pub bytes: u64,
    pub reused: bool,
    pub synced: bool,
    pub obj_dir: Option<String>,
}

impl Summary {
    pub(crate) fn status_text(&self) -> String {
        let size = if self.bytes >= 1024 * 1024 {
            format!("{:.1} MB", self.bytes as f64 / (1024.0 * 1024.0))
        } else {
            format!("{} KB", (self.bytes / 1024).max(1))
        };
        match (self.reused, self.synced) {
            (true, true) => {
                format!("已同步现有 compile_commands.json（{size}）到授权项目根，正在自动重试 F12…")
            }
            (false, true) => format!(
                "已生成并同步 compile_commands.json（{size}）到授权项目根，正在自动重试 F12…"
            ),
            (true, false) => {
                format!("检测到已有 compile_commands.json（{size}），正在自动重试 F12…")
            }
            (false, false) => format!("已生成 compile_commands.json（{size}），正在自动重试 F12…"),
        }
    }
}

pub(crate) fn parse_output(output: &str) -> Result<Summary, String> {
    let mut bytes = 0u64;
    let mut reused = false;
    let mut synced = false;
    let mut obj_dir = None;
    for raw in output.lines() {
        let line = raw.trim();
        if line == "REUSED=1" {
            reused = true;
        } else if line == "SYNCED=1" {
            synced = true;
        } else if let Some(val) = line.strip_prefix("OBJ=") {
            if !val.is_empty() {
                obj_dir = Some(val.to_owned());
            }
        } else if let Some(val) = line.strip_prefix("SIZE=") {
            bytes = val.parse().unwrap_or(0);
        } else if let Some(code) = line.strip_prefix("ERR:") {
            return Err(match code {
                "MISSING_DIR" => "远端未找到目标内核目录，请重新确认项目路径".into(),
                "NO_SCRIPT" => "当前目录没有 scripts/clang-tools/gen_compile_commands.py，非 Linux 内核目录请改用 Ctags 或 bear".into(),
                "NO_OBJ" => "默认生成为空，且在 ../out 与 out 中未找到 KERNEL_OBJ 编译产物；请先编译内核或手动指定 -d".into(),
                "GEN_FAIL" => "gen_compile_commands.py 执行失败，请检查 Python3 与 KERNEL_OBJ 目录权限".into(),
                "EMPTY" => "生成的 compile_commands.json 仍为空（[]），请确认内核已完成一次编译".into(),
                "SYNC_FAIL" => "已生成内核编译库，但复制到授权根目录失败，请检查目录写权限".into(),
                _ => "生成 compile_commands.json 失败".into(),
            });
        }
    }
    if bytes <= 10 {
        let detail = output.trim();
        return Err(if detail.is_empty() {
            "未收到 compile_commands.json 生成结果，请检查 SSH 连接".into()
        } else {
            format!("生成 compile_commands.json 未完成：{detail}")
        });
    }
    Ok(Summary {
        bytes,
        reused,
        synced,
        obj_dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_kernel_and_module_dirs_from_umbrella_project() {
        let root = "/mnt/vd2_hdd30t_raid5/guhuanfa/X1015_NEW/operation/alps";
        let file = format!("{root}/kernel-5.10/drivers/block/rsxx/dma.c");
        assert_eq!(
            detect_kernel_dir(root, Some(&file)).as_deref(),
            Some("/mnt/vd2_hdd30t_raid5/guhuanfa/X1015_NEW/operation/alps/kernel-5.10")
        );
        assert_eq!(
            detect_module_dir(root, &file).as_deref(),
            Some("kernel-5.10/drivers/block/rsxx")
        );
        assert_eq!(
            detect_kernel_dir(
                "/mnt/work/kernel-5.10",
                Some("/mnt/work/kernel-5.10/mm/page.c")
            )
            .as_deref(),
            Some("/mnt/work/kernel-5.10")
        );
        assert_eq!(
            detect_kernel_dir(root, Some(&format!("{root}/frameworks/base/core.cpp"))),
            None
        );
    }

    #[test]
    fn rejects_unsafe_paths_and_parses_markers() {
        assert!(build_script("/mnt/a'b/kernel-5.10", None).is_err());
        assert!(build_script("/mnt/../kernel-5.10", None).is_err());
        let script = build_script("/mnt/alps/kernel-5.10", Some("/mnt/alps")).unwrap();
        assert!(script.contains("cd '/mnt/alps/kernel-5.10'"));
        assert!(script.contains("cp compile_commands.json '/mnt/alps/compile_commands.json'"));
        let ok = parse_output("REUSED=1\nSIZE=16777216\nSYNCED=1\n").unwrap();
        assert_eq!(
            ok,
            Summary {
                bytes: 16_777_216,
                reused: true,
                synced: true,
                obj_dir: None,
            }
        );
        assert!(ok.status_text().contains("16.0 MB"));
        assert!(
            parse_output("ERR:NO_OBJ\n")
                .unwrap_err()
                .contains("KERNEL_OBJ")
        );
        assert!(is_legacy_compdb_error(
            "缺少 compile_commands.json · Kernel 运行 scripts/clang-tools/gen_compile_commands.py"
        ));
    }
}
