//! Local, bounded fallback for literal CSS custom properties. The caller chooses
//! the project root; a language server cannot supply a file name to this walker.
use super::{LIMIT, include, is_link, public_name, searchable_text};
use ignore::WalkBuilder;
use std::{
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_FILE: usize = 1024 * 1024;
const MAX_TOTAL: usize = 32 * MAX_FILE;
const MAX_FILES: usize = 2048;
const MAX_ENTRIES: usize = 20_000;
const BUDGET: &str = "CSS 搜索超出上限，请打开更小的项目目录";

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
    let mut parens = 0usize;
    std::iter::from_fn(move || {
        loop {
            let mut chars = input.chars();
            let first = chars.next()?;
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
                '/' if parens == 0 && chars.as_str().starts_with('/') => {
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
                '(' => parens += 1,
                ')' => parens = parens.saturating_sub(1),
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
            if !skip {
                return Some(token);
            }
        }
    })
}

fn symbols(text: &str, references: bool) -> impl Iterator<Item = Token<'_>> {
    let mut tokens = tokens(text).peekable();
    let (mut previous, mut last) = ("", "");
    let (mut depth, mut parens) = (0usize, 0usize);
    std::iter::from_fn(move || {
        loop {
            let token = tokens.next()?;
            let reference = references && last == "(" && previous.eq_ignore_ascii_case("var");
            let declaration = depth > 0 && parens == 0 && matches!(last, "{" | "}" | ";");
            match token.word {
                "(" => parens += 1,
                ")" => parens = parens.saturating_sub(1),
                "{" if parens == 0 => depth += 1,
                "}" if parens == 0 => depth = depth.saturating_sub(1),
                _ => {}
            }
            (previous, last) = (last, token.word);
            if (reference || declaration) && valid(token.word) {
                let next = tokens.peek().map(|t| t.word);
                if (declaration && next == Some(":"))
                    || (reference && matches!(next, Some(")" | ",") | None))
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
    symbols(text, true)
        .take_while(|t| (t.row, t.column) <= (row, col))
        .find(|t| t.row == row && col <= t.column + t.word.chars().count())
        .map(|t| t.word.to_owned())
}

/// Revalidate a location against the current editor snapshot before navigating.
/// Positions count Unicode scalars and omit the UTF-8 BOM, as in forge-editor.
pub fn in_text(text: &str, name: &str) -> Result<Vec<(usize, usize)>, String> {
    if text.len() > MAX_FILE {
        return Err(BUDGET.into());
    }
    if !valid(name) {
        return Err("无效的 CSS 自定义属性名".into());
    }
    let positions: Vec<_> = symbols(text, false)
        .filter(|t| t.word == name)
        .take(LIMIT + 1)
        .map(|t| (t.row, t.column))
        .collect();
    if positions.len() > LIMIT {
        return Err(BUDGET.into());
    }
    Ok(positions)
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
                if !public_name(name) {
                    return None;
                }
                #[cfg(windows)]
                if name.ends_with([' ', '.']) || name.contains([':', '*', '?', '"', '<', '>', '|'])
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

fn safe_path(path: &Path, file: bool) -> bool {
    // Check from the root down; inspecting only the leaf follows a parent junction.
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let Ok(meta) = ancestor.symlink_metadata() else {
            return false;
        };
        if is_link(&meta) {
            return false;
        }
        if file && ancestor == path {
            return meta.is_file() && meta.len() <= MAX_FILE as u64;
        }
        if !meta.is_dir() {
            return false;
        }
    }
    !file
}

fn stylesheet(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["css", "scss", "less"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
}

/// Recheck containment, file type, size and links immediately before opening.
/// This is a synchronous filesystem operation; perform it off the UI thread.
pub fn allowed(root: &Path, path: &Path) -> bool {
    let (Some(root), Some(path)) = (local(root), local(path)) else {
        return false;
    };
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    root.parent().is_some()
        && !relative.as_os_str().is_empty()
        && !relative
            .components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
        && stylesheet(path)
        && safe_path(path, true)
}

/// Returns all matching declarations, with stable ordering. Cancellation discards
/// partial results. Excessive search breadth never masquerades as a unique match.
pub fn definitions(
    root: &Path,
    name: &str,
    cancel: &AtomicBool,
) -> Result<Vec<Definition>, String> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Ok(Vec::new());
    }
    if !valid(name) {
        return Err("无效的 CSS 自定义属性名".into());
    }
    let root = local(root)
        .filter(|p| p.parent().is_some() && safe_path(p, false))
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
    let mut hits = Vec::new();
    let mut buffer = Vec::new();
    let mut remaining = MAX_TOTAL;
    let mut files = 0usize;
    let finder = memchr::memmem::Finder::new(name);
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
        files += 1;
        if files > MAX_FILES {
            return Err(BUDGET.into());
        }
        if !allowed(root, path) {
            continue;
        }
        let Ok(file) = File::open(path) else { continue };
        buffer.clear();
        let read = file
            .take((MAX_FILE.min(remaining) + 1) as u64)
            .read_to_end(&mut buffer);
        remaining = remaining.checked_sub(buffer.len()).ok_or(BUDGET)?;
        if read.is_err() || buffer.len() > MAX_FILE || finder.find(&buffer).is_none() {
            continue;
        }
        let Some(text) = searchable_text(&buffer) else {
            continue;
        };
        for token in symbols(text, false).filter(|t| t.word == name) {
            if hits.len() == LIMIT {
                return Err(BUDGET.into());
            }
            hits.push(Definition {
                path: path.to_owned(),
                row: token.row,
                column: token.column,
            });
        }
    }
    if cancelled() {
        return Ok(Vec::new());
    }
    hits.sort_unstable_by(|a, b| (&a.path, a.row, a.column).cmp(&(&b.path, b.row, b.column)));
    Ok(hits)
}

#[cfg(test)]
mod tests;
