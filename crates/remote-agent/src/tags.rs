//! Bounded per-project Universal Ctags index. The only writable tree is a
//! private directory in the login user's cache. The public API accepts an
//! already authorized physical project root, never a shell command.
use forge_remote::toolchain::printable;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read, Seek},
    path::Path,
    time::{Duration, Instant},
};

mod cache;
mod generate;
mod sorted;
#[cfg(test)]
mod tests;

const MAX_INDEX: u64 = 128 * 1024 * 1024;
const MAX_LINE: u64 = 8192;
const MAX_HITS: usize = 100;
const MAX_SOURCE: u64 = 1024 * 1024;
const UNSAFE: &str = "仅支持项目内普通可见子目录和源码文件，不跟随链接";
const BAD: &str = "ctags 索引格式无效，请检查缓存和工具版本";
const LIMIT: &str = "ctags 索引超过 128 MiB，请选择更小的模块";
const MISSING: &str = "当前项目没有 ctags 索引，请先选择具体模块并确认构建";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Definition,
    Outline,
    Fuzzy,
}

/// A 1-based line address. Never execute ctags ex addresses or accept an
/// absolute file name, host, command or remote-supplied editor operation.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Symbol {
    pub path: String,
    pub line: u32,
    pub name: String,
    pub signature: String,
}

struct Budget<'a> {
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
}
impl<'a> Budget<'a> {
    fn new(seconds: u64, cancelled: &'a dyn Fn() -> bool) -> Self {
        Self {
            deadline: Instant::now() + Duration::from_secs(seconds),
            cancelled,
        }
    }

    fn check(&self) -> Result<(), String> {
        if (self.cancelled)() {
            return Err("ctags 操作已取消".into());
        }
        if Instant::now() >= self.deadline {
            return Err("ctags 操作超时，请缩小模块范围".into());
        }
        Ok(())
    }
}

fn relative(s: &str) -> bool {
    if s.len() > 1024 {
        return false;
    }
    let mut parts = s.split('/').peekable();
    let mut n = 0;
    while let Some(part) = parts.next() {
        let is_dir = parts.peek().is_some();
        if !(n < 48
            && !part.is_empty()
            && !part.starts_with(['.', '~'])
            && part.len() <= 255
            && part.trim() == part
            && !matches!(
                part,
                "out"
                    | "out_sys"
                    | "out_vnd"
                    | "out_hal"
                    | "out_krn"
                    | "build"
                    | "prebuilts"
                    | "node_modules"
            )
            && !(part.starts_with("out_") && (is_dir || !part.contains('.')))
            && !part.contains([
                ':', '\\', '*', '?', '[', ']', '{', '}', '\'', '"', '\u{fffd}',
            ])
            && printable(part)
            && forge_project::public_name(part))
        {
            return false;
        }
        n += 1;
    }
    true
}

fn belongs(module: &str, path: &str) -> bool {
    path.strip_prefix(module)
        .is_some_and(|suffix| suffix.starts_with('/'))
}

fn field(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && printable(s)
}

/// The local builder requests numeric addresses. Also accept traditional
/// delimited patterns when a separate line number is present, strictly as
/// display text. Keep spaces in file names and signatures intact.
fn pattern(addr: &str) -> Option<String> {
    let sep = addr.chars().next()?;
    if !matches!(sep, '/' | '?') {
        return None;
    }
    let body = addr.strip_prefix(sep)?.strip_suffix(sep)?;
    let body = body.strip_prefix('^').unwrap_or(body);
    let body = body.strip_suffix('$').unwrap_or(body);
    let mut result = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c == sep {
            return None;
        }
        if c == '\\' {
            let next = chars.next()?;
            if next != sep && next != '\\' {
                result.push('\\');
            }
            result.push(next);
        } else {
            result.push(c);
        }
    }
    Some(result)
}

fn parse(line: &str) -> Option<Symbol> {
    let mut parts = line.split('\t');
    let name = parts.next()?;
    let path = parts.next()?;
    let path = path.strip_prefix("./").unwrap_or(path);
    if !field(name) || name.starts_with("!_TAG_") || !relative(path) {
        return None;
    }
    let addr = parts.next()?;
    let addr = addr.strip_suffix(";\"").unwrap_or(addr);
    let mut number = addr.parse::<u32>().ok();
    let text = if number.is_none() {
        Some(pattern(addr)?)
    } else {
        None
    };
    let mut signature = None;
    for extra in parts {
        if let Some(n) = extra.strip_prefix("line:") {
            let n = n.parse::<u32>().ok()?;
            if number.is_some_and(|old| old != n) {
                return None;
            }
            number = Some(n);
        } else if let Some(s) = extra.strip_prefix("signature:") {
            signature = Some(s);
        }
    }
    let line = number.filter(|n| (1..=1_048_576).contains(n))?;
    let signature = signature.or(text.as_deref()).unwrap_or("").trim();
    if !printable(signature) {
        return None;
    }
    let signature = signature[..signature.floor_char_boundary(512)].to_owned();
    Some(Symbol {
        path: path.into(),
        line,
        name: name.into(),
        signature,
    })
}

/// Includes CR/LF in the size limit. Keep a single UTF-8 buffer across probes.
fn record(input: &mut impl BufRead, line: &mut String) -> Result<u64, String> {
    line.clear();
    let n = input.take(MAX_LINE + 1).read_line(line).map_err(|_| BAD)? as u64;
    if n > MAX_LINE {
        return Err(BAD.into());
    }
    line.truncate(line.trim_end_matches(['\r', '\n']).len());
    Ok(n)
}

/// Bound both a complete file and each record, even if a file changes
/// concurrently after metadata validation.
fn scan(
    input: impl Read,
    budget: &Budget<'_>,
    mut visit: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut input = BufReader::with_capacity(64 * 1024, input);
    let mut size = 0;
    let mut line = String::new();
    loop {
        budget.check()?;
        let n = record(&mut input, &mut line)?;
        if n == 0 {
            return Ok(());
        }
        size += n;
        if size > MAX_INDEX {
            return Err(LIMIT.into());
        }
        if !line.is_empty() && !line.starts_with("!_TAG_") {
            visit(&line)?;
        }
    }
}

// Prefer exact names, then prefixes, then shorter and more compact subsequences.
fn fuzzy(needle: &str, name: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if name.is_ascii() {
        // find() already lowercased the query. No remaining non-ASCII byte
        // can match the lowercase form of an ASCII identifier.
        if !needle.is_ascii() {
            return None;
        }
        let (name, needle) = (name.as_bytes(), needle.as_bytes());
        if name.get(..needle.len())?.eq_ignore_ascii_case(needle) {
            return Some(if needle.len() == name.len() {
                0
            } else {
                1 + name.len()
            });
        }
        let mut matched = 0;
        for (i, b) in name.iter().enumerate() {
            if b.eq_ignore_ascii_case(&needle[matched]) {
                matched += 1;
                if matched == needle.len() {
                    return Some(1024 + name.len() + i + 1);
                }
            }
        }
        return None;
    }
    let lower = name.to_lowercase();
    if lower == needle {
        return Some(0);
    }
    if lower.starts_with(needle) {
        return Some(1 + lower.len());
    }
    let mut rest = lower.as_str();
    for c in needle.chars() {
        let offset = rest.find(c)?;
        rest = &rest[offset + c.len_utf8()..];
    }
    Some(1024 + 2 * lower.len() - rest.len())
}

fn find(
    input: impl Read + Seek,
    mode: Mode,
    needle: &str,
    budget: &Budget<'_>,
) -> Result<Vec<Symbol>, String> {
    let lower = if mode == Mode::Fuzzy {
        needle.to_lowercase()
    } else {
        String::new()
    };
    let mut best: BTreeSet<(usize, Symbol)> = BTreeSet::new();
    let visit = |line: &str| {
        let mut first = line.splitn(3, '\t');
        let name = first.next().ok_or(BAD)?;
        let path = first.next().ok_or(BAD)?;
        let rank = match mode {
            Mode::Definition if name == needle => 0,
            Mode::Outline if path.strip_prefix("./").unwrap_or(path) == needle => 0,
            Mode::Fuzzy => match fuzzy(&lower, name) {
                Some(rank) => rank,
                None => return Ok(()),
            },
            _ => return Ok(()),
        };
        // An empty filter or a frequent prefix can match most of a large
        // index. Avoid allocating and parsing losers once the list fills.
        if best.len() == MAX_HITS
            && let Some((last_rank, last_hit)) = best.last()
            && (rank, path.strip_prefix("./").unwrap_or(path))
                > (*last_rank, last_hit.path.as_str())
        {
            return Ok(());
        }
        if let Some(hit) = parse(line) {
            best.insert((rank, hit));
            if best.len() > MAX_HITS {
                best.pop_last();
            }
        }
        Ok(())
    };
    if mode == Mode::Definition {
        sorted::definitions(input, needle, budget, visit)?;
    } else {
        scan(input, budget, visit)?;
    }
    Ok(best.into_iter().map(|(_, symbol)| symbol).collect())
}

pub fn query(
    root: &Path,
    mode: Mode,
    needle: &str,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<Symbol>, String> {
    let budget = Budget::new(10, &cancelled);
    budget.check()?;
    let valid = match mode {
        Mode::Definition => field(needle),
        Mode::Outline => relative(needle),
        Mode::Fuzzy => needle.is_empty() || field(needle),
    };
    if !valid {
        return Err("目录、符号或过滤条件无效".into());
    }
    let dir = cache::directory(root, false)?;
    let index = cache::read(&dir)?.ok_or(MISSING)?;
    let hits = find(index, mode, needle, &budget)?;
    let mut result = Vec::with_capacity(hits.len());
    for hit in hits {
        budget.check()?;
        // Ignore obsolete or replaced entries. SFTP revalidates again on open.
        if generate::regular_source(root, &hit.path).is_ok() {
            result.push(hit);
        }
    }
    Ok(result)
}

pub fn build(
    root: &Path,
    module: &str,
    ctags: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<String, String> {
    let budget = Budget::new(120, &cancelled);
    budget.check()?;
    if !relative(module) {
        return Err("请明确选择一个项目子模块，不能索引整棵源码树".into());
    }
    generate::check_module(root, module)?;
    let dir = cache::directory(root, true)?;
    let _lock = cache::lock(&dir)?;
    let raw = generate::index(root, module, ctags, &dir, &budget)?;
    let count = cache::publish(&dir, module, raw, &budget)?;
    Ok(format!("ctags 模块索引已完成 · {count} 个符号"))
}

#[cfg(test)]
mod relative_tests {
    use super::relative;

    #[test]
    fn skips_mtk_split_build_out_dirs_without_blocking_out_prefixed_files() {
        for skipped in [
            "out_sys",
            "out_vnd",
            "out_hal",
            "out_krn",
            "app/out_sys",
            "app/out_vnd/obj/foo.c",
            "app/out_hal/gen/bar.h",
            "app/out_krn/kernel/baz.c",
            "app/out_custom",
            "app/out_k5.15/foo.c",
        ] {
            assert!(!relative(skipped), "{skipped}");
        }
        for allowed in [
            "app/out_buf.c",
            "drivers/net/out_queue.h",
            "app/output/main.c",
        ] {
            assert!(relative(allowed), "{allowed}");
        }
    }
}
