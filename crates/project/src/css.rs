//! Local, bounded fallback for literal CSS custom properties. The caller chooses
//! the project root; a language server cannot supply a file name to this walker.
use super::{LIMIT, include, is_link, public_name, searchable_text};
use ignore::WalkBuilder;
use std::{
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

const MAX_FILE: usize = 1024 * 1024;
const MAX_TOTAL: usize = 32 * MAX_FILE;
const MAX_FILES: usize = 2048;
const MAX_ENTRIES: usize = 20_000;
const BUDGET: &str = "CSS 搜索超出上限，请打开更小的项目目录";

#[cfg(windows)]
mod parents;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub path: PathBuf,
    pub row: usize,
    pub column: usize,
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

fn valid(name: &str) -> bool {
    name.len() > 2 && name.starts_with("--") && name[2..].chars().all(name_char)
}

struct Token<'a> {
    word: &'a str,
    row: usize,
    column: usize,
}

// Keep strings opaque and drop trivia. Escaped identifiers are deliberately
// unsupported, so that a literal prefix cannot be mistaken for the whole name.
fn tokens(text: &str) -> impl Iterator<Item = Token<'_>> {
    let mut input = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (mut row, mut column) = (0, 0);
    let mut url_depth = 0usize;
    let mut url_follows = false;
    std::iter::from_fn(move || {
        loop {
            let mut chars = input.chars();
            let first = chars.next()?;
            let in_url = url_depth != 0;
            let mut skip = false;
            match first {
                '/' if chars.as_str().starts_with('*') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '*' && chars.as_str().starts_with('/') {
                            chars.next();
                            break;
                        }
                    }
                    skip = true;
                }
                // SCSS and Less line comments. Don't swallow https:// inside url().
                '/' if !in_url && chars.as_str().starts_with('/') => {
                    chars.find(|&c| c == '\n');
                    skip = true;
                }
                '"' | '\'' => {
                    while let Some(c) = chars.next() {
                        if c == first {
                            break;
                        }
                        if c == '\\' {
                            chars.next();
                        }
                    }
                }
                c if name_char(c) || c == '\\' => {
                    if c == '\\' {
                        chars.next();
                    }
                    while let Some(c) = chars.as_str().chars().next() {
                        if !name_char(c) && c != '\\' {
                            break;
                        }
                        chars.next();
                        if c == '\\' {
                            chars.next();
                        }
                    }
                }
                '(' if in_url || url_follows => url_depth += 1,
                ')' if in_url => url_depth -= 1,
                _ => skip = first.is_ascii_whitespace(),
            }
            let word = &input[..input.len() - chars.as_str().len()];
            let token = Token { word, row, column };
            for c in word.chars() {
                if c == '\n' {
                    row += 1;
                    column = 0;
                } else {
                    column += 1;
                }
            }
            input = chars.as_str();
            url_follows = word.eq_ignore_ascii_case("url");
            if !skip && !in_url && url_depth == 0 {
                return Some(token);
            }
        }
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Query {
    Declarations,
    References,
    Cursor,
}

fn symbols(text: &str, query: Query) -> impl Iterator<Item = Token<'_>> {
    let mut tokens = tokens(text).peekable();
    let mut last = "";
    let mut var_end = None;
    let mut first_argument = false;
    let (mut depth, mut parens) = (0usize, 0usize);
    std::iter::from_fn(move || {
        loop {
            let token = tokens.next()?;
            let reference = first_argument && query != Query::Declarations;
            let declaration = query != Query::References
                && depth > 0
                && parens == 0
                && matches!(last, "{" | "}" | ";");
            // CSS function names must touch the opening parenthesis. Trivia
            // between it and the custom property is allowed.
            first_argument = token.word == "(" && var_end == Some((token.row, token.column));
            var_end = token
                .word
                .eq_ignore_ascii_case("var")
                .then_some((token.row, token.column + 3));
            match token.word {
                "(" => parens += 1,
                ")" => parens = parens.saturating_sub(1),
                "{" if parens == 0 => depth += 1,
                "}" if parens == 0 => depth = depth.saturating_sub(1),
                _ => {}
            }
            last = token.word;
            if (reference || declaration) && valid(token.word) {
                let next = tokens.peek().map(|t| t.word);
                if (declaration && next == Some(":"))
                    || (reference
                        && (matches!(next, Some(")" | ","))
                            || (query == Query::Cursor && next.is_none())))
                {
                    return Some(token);
                }
            }
        }
    })
}

/// Both inputs are zero-based. A caret immediately after a name is accepted.
pub fn variable_at(text: &str, row: usize, col: usize) -> Option<String> {
    if text.len() > MAX_FILE {
        return None;
    }
    symbols(text, Query::Cursor)
        .take_while(|t| (t.row, t.column) <= (row, col))
        .find(|t| t.row == row && col <= t.column + t.word.chars().count())
        .map(|t| t.word.to_owned())
}

/// Revalidate a location against the current editor snapshot before navigating.
/// Positions count Unicode scalars and omit the UTF-8 BOM, as in forge-editor.
pub fn in_text(text: &str, name: &str) -> Result<Vec<(usize, usize)>, String> {
    positions(text, name, Query::Declarations)
}

/// Locate literal uses in the first argument of var(), including nested fallbacks.
pub fn references_in_text(text: &str, name: &str) -> Result<Vec<(usize, usize)>, String> {
    positions(text, name, Query::References)
}

fn positions(text: &str, name: &str, query: Query) -> Result<Vec<(usize, usize)>, String> {
    if text.len() > MAX_FILE {
        return Err(BUDGET.into());
    }
    if !valid(name) {
        return Err("无效的 CSS 自定义属性名".into());
    }
    let positions: Vec<_> = symbols(text, query)
        .filter(|t| t.word == name)
        .take(LIMIT + 1)
        .map(|t| (t.row, t.column))
        .collect();
    if positions.len() > LIMIT {
        return Err(BUDGET.into());
    }
    Ok(positions)
}

#[cfg(windows)]
fn device_name(name: &str) -> bool {
    // Even with an extension these can resolve to a DOS device on Windows.
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|device| base.eq_ignore_ascii_case(device))
    {
        return true;
    }
    base.strip_suffix([
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
    ])
    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
}

fn local(path: &Path) -> Option<&Path> {
    let raw = path.to_str()?;
    #[cfg(windows)]
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    if raw.len() > 4096
        || raw.starts_with("//")
        || raw.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    let path = Path::new(raw);
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(Component::Prefix(p))
        if matches!(p.kind(), std::path::Prefix::Disk(_)))
    {
        return None;
    }
    if !path.is_absolute() {
        return None;
    }
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let name = part.to_str()?;
                if name.contains([':', '\\']) || !public_name(name) {
                    return None;
                }
                #[cfg(windows)]
                if name.ends_with([' ', '.'])
                    || name.contains(['*', '?', '"', '<', '>', '|'])
                    || device_name(name)
                {
                    return None;
                }
            }
            Component::ParentDir | Component::CurDir => return None,
            _ => {}
        }
    }
    Some(path)
}

fn safe_path(root: &Path, path: &Path) -> bool {
    // Check from the root down; inspecting only the leaf follows a parent junction.
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let Ok(meta) = ancestor.symlink_metadata() else {
            return false;
        };
        if is_link(&meta) {
            return false;
        }
        #[cfg(windows)]
        if ancestor != root && ancestor.starts_with(root) {
            use std::os::windows::fs::MetadataExt;
            const HIDDEN: u32 = 0x2;
            if meta.file_attributes() & HIDDEN != 0 {
                return false;
            }
        }
        if path != root && ancestor == path {
            return meta.is_file() && meta.len() <= MAX_FILE as u64;
        }
        if !meta.is_dir() {
            return false;
        }
    }
    path == root
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| extensions.iter().any(|kind| ext.eq_ignore_ascii_case(kind)))
}

fn stylesheet(path: &Path) -> bool {
    has_extension(path, &["css", "scss", "less"])
}

/// Recheck containment, file type, size and links immediately before opening.
/// This is a synchronous filesystem operation; perform it off the UI thread.
pub fn allowed(root: &Path, path: &Path) -> bool {
    stylesheet(path) && allowed_file(root, path)
}

/// Validate a local language-server target off the UI thread, immediately
/// before navigation. Apply the project searcher's content exclusions as well.
pub fn allowed_source(root: &Path, path: &Path) -> bool {
    source_text(root, path).is_some()
}

/// Return one bounded snapshot for all positions in this source file.
pub fn source_text(root: &Path, path: &Path) -> Option<String> {
    const SOURCE: &[&str] = &[
        "rs", "c", "h", "cc", "hh", "cxx", "hxx", "cpp", "hpp", "m", "mm", "js", "mjs", "cjs",
        "jsx", "ts", "tsx", "mts", "cts",
    ];
    if !has_extension(path, SOURCE) || !allowed_file(root, path) {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buffer = Vec::new();
    file.take((MAX_FILE + 1) as u64)
        .read_to_end(&mut buffer)
        .ok()?;
    if buffer.len() > MAX_FILE || super::binary_or_private(&buffer) {
        return None;
    }
    String::from_utf8(buffer).ok()
}

fn allowed_file(root: &Path, path: &Path) -> bool {
    location(root, path).is_some_and(|(root, path)| safe_path(root, path))
}

fn location<'a>(root: &'a Path, path: &'a Path) -> Option<(&'a Path, &'a Path)> {
    let (root, path) = (local(root)?, local(path)?);
    let relative = path.strip_prefix(root).ok()?;
    (root.parent().is_some()
        && !relative.as_os_str().is_empty()
        && !relative
            .components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with('.')))
    .then_some((root, path))
}

/// Returns all matching declarations, with stable ordering. Cancellation discards
/// partial results. Excessive search breadth never masquerades as a unique match.
pub fn definitions(
    root: &Path,
    name: &str,
    cancel: &AtomicBool,
) -> Result<Vec<Definition>, String> {
    project_matches(root, name, cancel, Query::Declarations)
}

/// Search project stylesheets using the same budgets and ordering as definitions.
pub fn references(root: &Path, name: &str, cancel: &AtomicBool) -> Result<Vec<Definition>, String> {
    project_matches(root, name, cancel, Query::References)
}

fn project_matches(
    root: &Path,
    name: &str,
    cancel: &AtomicBool,
    query: Query,
) -> Result<Vec<Definition>, String> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Ok(Vec::new());
    }
    if !valid(name) {
        return Err("无效的 CSS 自定义属性名".into());
    }
    let root = local(root)
        .filter(|p| p.parent().is_some() && safe_path(p, p))
        .ok_or("请选择本机普通项目目录，不能包含链接")?;
    let walker = WalkBuilder::new(root)
        .require_git(false)
        .parents(false)
        .git_global(false)
        .git_exclude(false)
        .follow_links(false)
        .filter_entry(include)
        .max_filesize(Some(MAX_FILE as u64))
        .build();
    let mut files = Vec::new();
    for (seen, item) in walker.enumerate() {
        if cancelled() {
            return Ok(Vec::new());
        }
        if seen >= MAX_ENTRIES {
            return Err(BUDGET.into());
        }
        let entry = match item {
            Ok(entry) => entry,
            Err(e) if e.depth() == Some(0) => return Err(e.to_string()),
            Err(_) => continue,
        };
        let path = entry.path();
        if !entry.file_type().is_some_and(|t| t.is_file()) || !stylesheet(path) {
            continue;
        }
        if files.len() == MAX_FILES || path.as_os_str().len() > 4096 {
            return Err(BUDGET.into());
        }
        files.push(entry.into_path());
    }
    // Revalidate every ancestor directly before opening each file. Windows
    // can reuse pinned directory handles, but never a previous safety result.
    let bytes = AtomicUsize::new(MAX_TOTAL);
    let results = AtomicUsize::new(LIMIT);
    let reserve = |budget: &AtomicUsize, n| {
        budget
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(n)
            })
            .map_err(|_| BUDGET.to_owned())
    };
    let scan = |chunk: &[PathBuf]| -> Result<Vec<Definition>, String> {
        let mut hits = Vec::new();
        let mut buffer = Vec::new();
        let finder = memchr::memmem::Finder::new(name);
        #[cfg(windows)]
        let mut parents = parents::Batch::default();
        for path in chunk {
            if cancelled() {
                return Ok(Vec::new());
            }
            #[cfg(windows)]
            let Some(file) = parents.open(root, path) else {
                continue;
            };
            #[cfg(not(windows))]
            let file = {
                if !allowed(root, path) {
                    continue;
                }
                let Ok(file) = File::open(path) else { continue };
                file
            };
            let meta = file.metadata().map_err(|e| e.to_string())?;
            #[cfg(windows)]
            if !parents::visible(&meta) {
                continue;
            }
            if !meta.is_file() || meta.len() > MAX_FILE as u64 {
                return Err(BUDGET.into());
            }
            let len = meta.len() as usize;
            reserve(&bytes, len)?;
            buffer.clear();
            file.take(meta.len() + 1)
                .read_to_end(&mut buffer)
                .map_err(|e| e.to_string())?;
            if buffer.len() != len {
                return Err("文件在扫描期间发生变化，请重试".into());
            }
            if finder.find(&buffer).is_none() {
                continue;
            }
            let Some(text) = searchable_text(&buffer) else {
                continue;
            };
            for token in symbols(text, query).filter(|t| t.word == name) {
                reserve(&results, 1)?;
                hits.push(Definition {
                    path: path.clone(),
                    row: token.row,
                    column: token.column,
                });
            }
        }
        Ok(hits)
    };
    let mut hits = if files.len() < 64 {
        scan(&files)?
    } else {
        std::thread::scope(|scope| -> Result<_, String> {
            let mut chunks = files.chunks(files.len().div_ceil(4));
            let first = chunks.next().unwrap();
            let mut handles = Vec::new();
            for paths in chunks {
                handles.push(
                    std::thread::Builder::new()
                        .name("css-search".into())
                        .spawn_scoped(scope, move || scan(paths))
                        .map_err(|e| e.to_string())?,
                );
            }
            let mut hits = scan(first)?;
            for handle in handles {
                hits.extend(handle.join().map_err(|_| "CSS 搜索线程异常")??);
            }
            Ok(hits)
        })?
    };
    if cancelled() {
        return Ok(Vec::new());
    }
    hits.sort_unstable_by(|a, b| (&a.path, a.row, a.column).cmp(&(&b.path, b.row, b.column)));
    Ok(hits)
}

#[cfg(test)]
mod tests;
