//! True zero-deployment, zero-upload SSH definition lookup.
//! Uses only read-only `rg` (if present) or `grep -rn` already installed on
//! the remote Linux host, ranks real `.c`/`.cpp` definitions ahead of `extern`
//! declarations, and writes zero bytes to the server.
use forge_remote_agent::tags::Symbol;

pub(crate) fn valid_symbol(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    s.len() <= 128
        && (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn safe_abs_posix(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 1024
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '\\'))
        && path.split('/').all(|seg| seg != "..")
}

/// Build a strictly read-only POSIX shell command that searches `search_root`
/// for likely definitions of `symbol` without uploading or writing anything.
pub(crate) fn build_search_command(
    search_root: &str,
    symbol: &str,
) -> Result<String, &'static str> {
    let root = search_root.trim_end_matches('/');
    if !safe_abs_posix(root) || !valid_symbol(symbol) {
        return Err("目录或符号名不符合安全规则，无法执行无代理搜索");
    }
    let pattern = format!(
        r#"(^|[^A-Za-z0-9_]){symbol}[[:space:]]*\(|#[[:space:]]*define[[:space:]]+{symbol}([^A-Za-z0-9_]|$)|(struct|enum|union|class|typedef)[[:space:]]+[^;]*\b{symbol}\b"#
    );
    Ok(format!(
        "cd '{root}' || exit 1\n\
if command -v rg >/dev/null 2>&1; then\n\
  rg -n --no-heading --color=never --max-filesize 2M \
-g '!.git' -g '!.repo' -g '!out' -g '!out_sys' -g '!out_vnd' -g '!out_hal' -g '!out_krn' \
-g '!build' -g '!prebuilts' -g '!node_modules' \
-g '*.c' -g '*.cc' -g '*.cpp' -g '*.cxx' -g '*.h' -g '*.hh' -g '*.hpp' \
-g '*.rs' -g '*.go' -g '*.java' -g '*.py' \
-- '{pattern}' . 2>/dev/null | head -n 200\n\
else\n\
  grep -rnE --binary-files=without-match \
--exclude-dir=.git --exclude-dir=.repo --exclude-dir=out --exclude-dir=out_sys \
--exclude-dir=out_vnd --exclude-dir=out_hal --exclude-dir=out_krn \
--exclude-dir=build --exclude-dir=prebuilts --exclude-dir=node_modules \
--include='*.c' --include='*.cc' --include='*.cpp' --include='*.cxx' \
--include='*.h' --include='*.hh' --include='*.hpp' \
--include='*.rs' --include='*.go' --include='*.java' --include='*.py' \
-- '{pattern}' . 2>/dev/null | head -n 200\n\
fi"
    ))
}

fn score_hit(path: &str, line: &str, symbol: &str) -> Option<u8> {
    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
    {
        return None;
    }
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_source = matches!(
        ext.as_str(),
        "c" | "cc" | "cpp" | "cxx" | "rs" | "go" | "java" | "py"
    );
    let is_header = matches!(ext.as_str(), "h" | "hh" | "hpp");

    if trimmed.starts_with("#define") || trimmed.starts_with("# define") {
        let rest = trimmed
            .trim_start_matches('#')
            .trim_start()
            .strip_prefix("define")?
            .trim_start();
        let name = rest
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()?;
        return (name == symbol).then_some(85);
    }

    if (trimmed.starts_with("struct ")
        || trimmed.starts_with("enum ")
        || trimmed.starts_with("union ")
        || trimmed.starts_with("class "))
        && !trimmed.ends_with(';')
    {
        return Some(82);
    }

    if trimmed.starts_with("typedef ") && trimmed.ends_with(';') {
        return Some(80);
    }

    let is_extern = trimmed.starts_with("extern ") || trimmed.contains(" extern ");
    if let Some(pos) = trimmed.find(symbol) {
        let after = trimmed[pos + symbol.len()..].trim_start();
        if after.starts_with('(') {
            let before = trimmed[..pos].trim_end();
            // Reject obvious call sites and control statements.
            let obvious_call = before.is_empty()
                || before.ends_with('=')
                || before.ends_with('(')
                || before.ends_with(',')
                || before.ends_with('!')
                || before.ends_with("return")
                || before.ends_with("if")
                || before.ends_with("while")
                || before.ends_with("for")
                || before.ends_with("switch")
                || before.ends_with("->")
                || before.ends_with('.');
            if obvious_call {
                return None;
            }
            if is_extern || trimmed.ends_with(';') {
                return Some(if is_header { 30 } else { 25 });
            }
            if is_source {
                return Some(100);
            }
            if is_header {
                return Some(65);
            }
        }
    }
    None
}

/// Parse `path:line:text` lines from `rg`/`grep`, prepend `prefix` (when the
/// search ran inside a subdirectory like `kernel-5.10`), rank true definitions
/// ahead of `extern` declarations, and return up to 40 results.
pub(crate) fn parse_and_rank(output: &str, symbol: &str, prefix: &str) -> Vec<Symbol> {
    let mut ranked: Vec<(u8, Symbol)> = Vec::new();
    for raw in output.lines() {
        let mut parts = raw.splitn(3, ':');
        let (Some(rel), Some(line_str), Some(text)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(line_no) = line_str.parse::<u32>() else {
            continue;
        };
        if line_no == 0 {
            continue;
        }
        let clean_rel = rel.strip_prefix("./").unwrap_or(rel).replace('\\', "/");
        if clean_rel.is_empty()
            || clean_rel.starts_with('/')
            || clean_rel.split('/').any(|s| s == ".." || s.is_empty())
        {
            continue;
        }
        let Some(score) = score_hit(&clean_rel, text, symbol) else {
            continue;
        };
        let full_rel = if prefix.is_empty() {
            clean_rel
        } else {
            format!("{prefix}/{clean_rel}")
        };
        let sig: String = text
            .trim()
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(160)
            .collect();
        ranked.push((
            score,
            Symbol {
                path: full_rel,
                line: line_no,
                name: symbol.to_owned(),
                signature: sig,
            },
        ));
    }
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.path.cmp(&b.1.path))
            .then_with(|| a.1.line.cmp(&b.1.line))
    });
    ranked.into_iter().take(40).map(|(_, sym)| sym).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_symbol_and_builds_read_only_command() {
        assert!(valid_symbol("param_set_int"));
        assert!(!valid_symbol("bad;rm"));
        assert!(!valid_symbol("123abc"));
        assert!(build_search_command("/mnt/../etc", "foo").is_err());
        assert!(build_search_command("/mnt/alps", "a'b").is_err());
        let cmd = build_search_command("/mnt/alps/kernel-5.10", "param_set_int").unwrap();
        assert!(cmd.contains("rg -n"));
        assert!(cmd.contains("grep -rnE"));
        assert!(cmd.contains("param_set_int"));
    }

    #[test]
    fn search_command_excludes_default_aosp_and_vcs_dirs() {
        let cmd = build_search_command("/mnt/alps", "param_set_int").unwrap();
        for dir in [
            "out",
            "out_sys",
            "out_vnd",
            "out_hal",
            "out_krn",
            ".repo",
            ".git",
            "build",
            "prebuilts",
            "node_modules",
        ] {
            assert!(
                cmd.contains(&format!("-g '!{dir}'")),
                "rg missing exclude for {dir}"
            );
            assert!(
                cmd.contains(&format!("--exclude-dir={dir}")),
                "grep missing exclude for {dir}"
            );
        }
    }

    #[test]
    fn ranks_c_definition_ahead_of_extern_declaration_and_drops_calls() {
        let out = "\
./include/linux/moduleparam.h:120:extern int param_set_int(const char *val, const struct kernel_param *kp);\n\
./drivers/base/bus.c:55:    return param_set_int(val, kp);\n\
./drivers/base/bus.c:56:    /* param_set_int(val, kp) */\n\
./kernel/params.c:218:int param_set_int(const char *val, const struct kernel_param *kp)\n";
        let hits = parse_and_rank(out, "param_set_int", "kernel-5.10");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].path, "kernel-5.10/kernel/params.c");
        assert_eq!(hits[0].line, 218);
        assert_eq!(hits[1].path, "kernel-5.10/include/linux/moduleparam.h");
        assert_eq!(hits[1].line, 120);
    }
}
