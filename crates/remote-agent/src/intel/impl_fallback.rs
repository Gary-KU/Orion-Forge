//! Pure-Rust AOSP/HIDL/AIDL/C++ interface-to-implementation matcher used when
//! `clangd` `definition` lands on a header declaration (e.g. `IPower::setMode`
//! or a pure virtual `= 0;` method) instead of the concrete implementation.

/// A candidate implementation or override location inside a single source file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImplMatch {
    /// Class or struct owning the matched method (empty when unnamed).
    pub class_name: String,
    /// Matched method identifier.
    pub method_name: String,
    /// 1-based line number of the match in `source_text`.
    pub line: u32,
    /// Ranking score (0..=100, higher is better).
    pub score: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MatchKind {
    OutOfLineDef,
    InlineOverride,
    OverrideDecl,
}

struct ScopeFrame {
    depth: usize,
    class_name: Option<String>,
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_valid_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(is_ident_byte)
        && s.as_bytes().first().is_some_and(|b| !b.is_ascii_digit())
}

fn is_valid_method_name(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix('~') {
        is_valid_ident(rest)
    } else {
        is_valid_ident(s)
    }
}

fn strip_template_args(s: &str) -> &str {
    let s = s.trim_end();
    if !s.ends_with('>') {
        return s;
    }
    let mut depth = 0usize;
    for (idx, ch) in s.char_indices().rev() {
        match ch {
            '>' => depth += 1,
            '<' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return s[..idx].trim_end();
                }
            }
            _ => {}
        }
    }
    s
}

fn last_ident(s: &str) -> Option<&str> {
    let trimmed = s.trim_end();
    let bytes = trimmed.as_bytes();
    let last = *bytes.last()?;
    if !is_ident_byte(last) {
        return None;
    }
    let start = bytes
        .iter()
        .rposition(|b| !is_ident_byte(*b))
        .map_or(0, |idx| idx + 1);
    let tok = &trimmed[start..];
    tok.as_bytes()
        .first()
        .is_some_and(|b| !b.is_ascii_digit())
        .then_some(tok)
}

fn first_ident(s: &str) -> Option<&str> {
    let trimmed = s.trim_start();
    let bytes = trimmed.as_bytes();
    let first = *bytes.first()?;
    if !is_ident_byte(first) || first.is_ascii_digit() {
        return None;
    }
    let end = bytes
        .iter()
        .position(|b| !is_ident_byte(*b))
        .unwrap_or(bytes.len());
    Some(&trimmed[..end])
}

fn contains_word(s: &str, word: &str) -> bool {
    let bytes = s.as_bytes();
    let mut offset = 0usize;
    while let Some(rel) = s[offset..].find(word) {
        let pos = offset + rel;
        let end = pos + word.len();
        let left_ok = pos == 0 || bytes.get(pos - 1).is_none_or(|b| !is_ident_byte(*b));
        let right_ok = bytes.get(end).is_none_or(|b| !is_ident_byte(*b));
        if left_ok && right_ok {
            return true;
        }
        offset = end;
    }
    false
}

fn find_word_positions(s: &str, word: &str) -> Vec<usize> {
    let mut positions = Vec::new();
    let bytes = s.as_bytes();
    let mut offset = 0usize;
    while let Some(rel) = s[offset..].find(word) {
        let pos = offset + rel;
        let end = pos + word.len();
        let left_ok = pos == 0 || bytes.get(pos - 1).is_none_or(|b| !is_ident_byte(*b));
        let right_ok = bytes.get(end).is_none_or(|b| !is_ident_byte(*b));
        if left_ok && right_ok {
            positions.push(pos);
        }
        offset = end;
    }
    positions
}

fn is_control_or_log_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "for"
            | "while"
            | "switch"
            | "return"
            | "else"
            | "do"
            | "case"
            | "goto"
            | "delete"
            | "throw"
            | "catch"
            | "sizeof"
            | "typeof"
            | "decltype"
            | "assert"
            | "static_assert"
            | "co_return"
            | "co_await"
            | "co_yield"
            | "using"
            | "typedef"
            | "LOG"
            | "PLOG"
            | "SLOG"
            | "ALOG"
            | "CHECK"
            | "DCHECK"
    ) || word.starts_with("ALOG")
        || word.starts_with("EXPECT_")
        || word.starts_with("ASSERT_")
}

fn has_balanced_parens(s: &str) -> bool {
    let mut depth = 0i32;
    for ch in s.chars() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn strip_comments_and_strings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_block_comment = false;

    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let bytes = line.as_bytes();
        let mut buf = String::with_capacity(line.len());
        let mut i = 0usize;
        let mut in_quote: Option<u8> = None;

        while i < bytes.len() {
            let b = bytes[i];
            if in_block_comment {
                if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    in_block_comment = false;
                    buf.push_str("  ");
                    i += 2;
                } else {
                    buf.push(' ');
                    i += 1;
                }
                continue;
            }
            if let Some(q) = in_quote {
                if b == b'\\' && i + 1 < bytes.len() {
                    buf.push_str("  ");
                    i += 2;
                } else if b == q {
                    in_quote = None;
                    buf.push(q as char);
                    i += 1;
                } else {
                    buf.push(' ');
                    i += 1;
                }
                continue;
            }
            if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
                break;
            }
            if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                in_block_comment = true;
                buf.push_str("  ");
                i += 2;
                continue;
            }
            if b == b'"' || b == b'\'' {
                in_quote = Some(b);
                buf.push(b as char);
                i += 1;
                continue;
            }
            // Preserve UTF-8 scalar values cleanly when outside comments/strings.
            let Some(ch) = line[i..].chars().next() else {
                break;
            };
            buf.push(ch);
            i += ch.len_utf8();
        }
        out.push(buf);
    }
    out
}

fn strip_single_line_comments_and_strings(line: &str) -> String {
    strip_comments_and_strings(line)
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// Derive likely AOSP/HIDL/AIDL implementation class names from an interface name.
///
/// Examples:
/// - `"IPower"` -> `["Power", "BnPower", "PowerImpl", "PowerService"]`
/// - `"IMtkPower"` -> `["MtkPower", "BnMtkPower", "MtkPowerImpl", "MtkPowerService"]`
/// - `"Foo"` -> `["FooImpl", "FooService", "BnFoo"]`
pub fn derive_impl_class_names(interface_name: &str) -> Vec<String> {
    let trimmed = interface_name.trim();
    let base = trimmed
        .rsplit("::")
        .find(|part| !part.is_empty())
        .unwrap_or(trimmed);
    let base = strip_template_args(base).trim();
    if !is_valid_ident(base) {
        return Vec::new();
    }

    let bytes = base.as_bytes();
    let has_interface_prefix = bytes.first() == Some(&b'I')
        && bytes.get(1).is_some_and(u8::is_ascii_uppercase);

    if has_interface_prefix {
        let stem = &base[1..];
        vec![
            stem.to_owned(),
            format!("Bn{stem}"),
            format!("{stem}Impl"),
            format!("{stem}Service"),
        ]
    } else {
        vec![
            format!("{base}Impl"),
            format!("{base}Service"),
            format!("Bn{base}"),
        ]
    }
}

/// Return `true` if `line` is a C++ pure virtual declaration (`virtual ... = 0;`),
/// ignoring comments and string literals.
pub fn is_pure_virtual_decl(line: &str) -> bool {
    let code = strip_single_line_comments_and_strings(line);
    let trimmed = code.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }

    let Some(vpos) = find_word_positions(trimmed, "virtual").into_iter().next() else {
        return false;
    };
    let rest = &trimmed[vpos + "virtual".len()..];
    let Some(before_semi) = rest.strip_suffix(';') else {
        return false;
    };
    let before_semi = before_semi.trim_end();
    let Some(before_zero) = before_semi.strip_suffix('0') else {
        return false;
    };
    if before_zero
        .as_bytes()
        .last()
        .is_some_and(|b| is_ident_byte(*b))
    {
        return false;
    }
    let before_zero = before_zero.trim_end();
    let Some(before_eq) = before_zero.strip_suffix('=') else {
        return false;
    };
    if before_eq
        .as_bytes()
        .last()
        .is_some_and(|b| matches!(*b, b'=' | b'!' | b'<' | b'>'))
    {
        return false;
    }
    let before_eq = before_eq.trim_end();
    before_eq.contains('(') && before_eq.contains(')') && has_balanced_parens(before_eq)
}

fn extract_class_header(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut i = 0usize;
    let mut tokens: Vec<&str> = Vec::new();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i] == b'(' {
            let mut depth = 1usize;
            i += 1;
            while i < bytes.len() && depth > 0 {
                match bytes[i] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            continue;
        }
        if is_ident_byte(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_ident_byte(bytes[i]) {
                i += 1;
            }
            tokens.push(&segment[start..i]);
            continue;
        }
        if bytes[i] == b':' && bytes.get(i + 1) == Some(&b':') {
            tokens.push("::");
            i += 2;
            continue;
        }
        if bytes[i] == b':' {
            // Base-class list starts after single `:`.
            break;
        }
        if bytes[i] == b',' || bytes[i] == b'=' || bytes[i] == b';' {
            return None;
        }
        i += 1;
    }

    let kw_idx = tokens
        .iter()
        .rposition(|t| matches!(*t, "class" | "struct"))?;
    // Ignore `enum class` / `enum struct`.
    if kw_idx > 0 && tokens.get(kw_idx - 1) == Some(&"enum") {
        return None;
    }
    let after = &tokens[kw_idx + 1..];
    // Skip optional macro/attribute tokens (e.g. `EXPORT Foo`), take last non-`final` ident.
    after
        .iter()
        .rev()
        .copied()
        .find(|t| *t != "final" && *t != "::" && is_valid_ident(t))
        .map(str::to_owned)
}

fn update_scopes(
    line: &str,
    depth: &mut usize,
    scopes: &mut Vec<ScopeFrame>,
    pending_class: &mut Option<String>,
) {
    let mut seg_start = 0usize;
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'{' => {
                let seg = line[seg_start..i].trim();
                let header = if seg.is_empty() {
                    pending_class.take()
                } else {
                    let parsed = extract_class_header(seg);
                    if parsed.is_some() || seg.contains("namespace") {
                        *pending_class = None;
                    }
                    parsed
                };
                *depth += 1;
                if let Some(name) = header {
                    scopes.push(ScopeFrame {
                        depth: *depth,
                        class_name: Some(name),
                    });
                } else if seg.starts_with("namespace") || seg.contains(" namespace ") {
                    scopes.push(ScopeFrame {
                        depth: *depth,
                        class_name: None,
                    });
                }
                seg_start = i + 1;
            }
            b'}' => {
                if let Some(top) = scopes.last()
                    && top.depth == *depth
                {
                    scopes.pop();
                }
                *depth = depth.saturating_sub(1);
                *pending_class = None;
                seg_start = i + 1;
            }
            b';' => {
                *pending_class = None;
                seg_start = i + 1;
            }
            _ => {}
        }
    }

    let tail = line[seg_start..].trim();
    if !tail.is_empty() && !tail.starts_with('#') && let Some(name) = extract_class_header(tail) {
        *pending_class = Some(name);
    }
}

fn current_enclosing_class(scopes: &[ScopeFrame]) -> Option<&str> {
    scopes
        .iter()
        .rev()
        .find_map(|frame| frame.class_name.as_deref())
}

fn extract_owner_class(before_method: &str) -> Option<String> {
    let trimmed = before_method.trim_end();
    let before_scope = trimmed.strip_suffix("::")?;
    let stripped = strip_template_args(before_scope);
    let ident = last_ident(stripped)?;
    is_valid_ident(ident).then(|| ident.to_owned())
}

fn scan_after_params(
    code_lines: &[String],
    start_idx: usize,
    open_paren_offset: usize,
    has_scope_qual: bool,
) -> Option<MatchKind> {
    let mut paren_depth = 0usize;
    let mut saw_open = false;
    let mut after_close = false;
    let mut saw_override = false;
    let mut saw_eq = false;
    let mut saw_arrow = false;
    let mut noexcept_paren_depth = 0usize;
    let mut post_close_lines = 0usize;
    let max_idx = (start_idx + 8).min(code_lines.len());

    for (line_i, line) in code_lines.iter().enumerate().take(max_idx).skip(start_idx) {
        let slice = if line_i == start_idx {
            &line[open_paren_offset..]
        } else {
            line.as_str()
        };
        let bytes = slice.as_bytes();
        let mut i = 0usize;
        let mut had_non_ws = false;

        while i < bytes.len() {
            let b = bytes[i];
            if !b.is_ascii_whitespace() {
                had_non_ws = true;
            }
            if !after_close {
                match b {
                    b'(' => {
                        saw_open = true;
                        paren_depth += 1;
                    }
                    b')' => {
                        if !saw_open {
                            return None;
                        }
                        paren_depth = paren_depth.saturating_sub(1);
                        if paren_depth == 0 {
                            after_close = true;
                        }
                    }
                    b';' | b'{' | b'}' => return None,
                    _ => {}
                }
                i += 1;
                continue;
            }

            if noexcept_paren_depth > 0 {
                match b {
                    b'(' => noexcept_paren_depth += 1,
                    b')' => noexcept_paren_depth -= 1,
                    _ => {}
                }
                i += 1;
                continue;
            }

            if saw_eq {
                if b.is_ascii_whitespace() {
                    i += 1;
                    continue;
                }
                if is_ident_byte(b) {
                    let start = i;
                    while i < bytes.len() && is_ident_byte(bytes[i]) {
                        i += 1;
                    }
                    let tok = &slice[start..i];
                    if matches!(tok, "0" | "default" | "delete") {
                        return None;
                    }
                    return None;
                }
                return None;
            }

            if is_ident_byte(b) {
                let start = i;
                while i < bytes.len() && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                let tok = &slice[start..i];
                if tok == "override" {
                    saw_override = true;
                } else if tok == "noexcept" {
                    let rest = slice[i..].trim_start();
                    if rest.starts_with('(') {
                        let ws = slice[i..].len() - rest.len();
                        noexcept_paren_depth = 1;
                        i += ws + 1;
                        continue;
                    }
                }
                continue;
            }

            match b {
                b'{' => {
                    return if saw_override {
                        Some(MatchKind::InlineOverride)
                    } else if has_scope_qual {
                        Some(MatchKind::OutOfLineDef)
                    } else {
                        None
                    };
                }
                b';' => {
                    return saw_override.then_some(MatchKind::OverrideDecl);
                }
                b'=' => {
                    if bytes.get(i + 1) == Some(&b'=') {
                        return None;
                    }
                    saw_eq = true;
                }
                b'-' if bytes.get(i + 1) == Some(&b'>') => {
                    saw_arrow = true;
                    i += 2;
                    continue;
                }
                b'(' if saw_arrow => return None,
                b'(' | b')' | b'.' | b'?' | b',' | b'}' => return None,
                b'!' if bytes.get(i + 1) == Some(&b'=') => return None,
                b'&' if bytes.get(i + 1) == Some(&b'&') => return None,
                b'|' if bytes.get(i + 1) == Some(&b'|') => return None,
                b'<' if bytes.get(i + 1) == Some(&b'<') => return None,
                b'>' if bytes.get(i + 1) == Some(&b'>') => return None,
                _ => {}
            }
            i += 1;
        }

        if after_close && had_non_ws {
            post_close_lines += 1;
            if post_close_lines >= 5 {
                break;
            }
        }
    }
    None
}

fn score_match(class_name: &str, kind: MatchKind, preferred_classes: &[String]) -> u8 {
    let kind_base: u8 = match kind {
        MatchKind::OutOfLineDef => 50,
        MatchKind::InlineOverride => 45,
        MatchKind::OverrideDecl => 35,
    };

    let mut affinity: u8 = 10;
    if !class_name.is_empty() {
        if let Some(idx) = preferred_classes.iter().position(|p| p == class_name) {
            affinity = 50u8.saturating_sub(idx.min(10) as u8);
        } else if preferred_classes
            .iter()
            .any(|p| p.eq_ignore_ascii_case(class_name))
        {
            affinity = 40;
        } else if preferred_classes
            .iter()
            .any(|p| p.len() >= 3 && class_name.contains(p.as_str()))
            || (preferred_classes.is_empty() && class_name.starts_with("Bn"))
        {
            affinity = 25;
        }
    }

    kind_base.saturating_add(affinity).min(100)
}

fn candidate_on_line(
    code_lines: &[String],
    idx: usize,
    method_name: &str,
    enclosing_class: Option<&str>,
    preferred_classes: &[String],
) -> Option<ImplMatch> {
    let line = code_lines.get(idx)?;
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }

    let mut best: Option<ImplMatch> = None;
    for pos in find_word_positions(line, method_name) {
        let after_method = &line[pos + method_name.len()..];
        let ws_len = after_method.len() - after_method.trim_start().len();
        if !after_method[ws_len..].starts_with('(') {
            continue;
        }
        let open_paren_offset = pos + method_name.len() + ws_len;

        let raw_before = &line[..pos];
        let seg = raw_before
            .rsplit_once('{')
            .map_or(raw_before, |(_, rhs)| rhs)
            .trim_start();
        let seg = seg
            .strip_prefix("public:")
            .or_else(|| seg.strip_prefix("private:"))
            .or_else(|| seg.strip_prefix("protected:"))
            .unwrap_or(seg)
            .trim();

        if let Some(first) = first_ident(seg)
            && is_control_or_log_keyword(first)
        {
            continue;
        }
        if seg.ends_with("->") || seg.ends_with('.') || seg.ends_with(')') {
            continue;
        }
        if !has_balanced_parens(seg) {
            continue;
        }

        let owner_from_qual = extract_owner_class(seg);
        let has_scope_qual = owner_from_qual.is_some();

        let Some(kind) = scan_after_params(code_lines, idx, open_paren_offset, has_scope_qual)
        else {
            continue;
        };

        let class_name = owner_from_qual
            .or_else(|| enclosing_class.map(str::to_owned))
            .unwrap_or_default();

        // Filter out `override` declarations whose enclosing line is pure virtual.
        if kind == MatchKind::OverrideDecl && contains_word(seg, "virtual") && line.contains("= 0")
        {
            continue;
        }

        let line_no = u32::try_from(idx + 1).ok()?;
        let score = score_match(&class_name, kind, preferred_classes);
        let candidate = ImplMatch {
            class_name,
            method_name: method_name.to_owned(),
            line: line_no,
            score,
        };
        if best.as_ref().is_none_or(|cur| candidate.score > cur.score) {
            best = Some(candidate);
        }
    }
    best
}

/// Locate C++ out-of-line definitions (`ClassName::methodName(...) {`) and
/// `override` methods/declarations in `source_text`, ignoring comments, calls,
/// and pure virtual `= 0;` declarations.
///
/// Results are sorted by descending `score`, then ascending 1-based `line`.
pub fn find_override_lines(
    source_text: &str,
    method_name: &str,
    preferred_classes: &[String],
) -> Vec<ImplMatch> {
    if !is_valid_method_name(method_name) || !source_text.contains(method_name) {
        return Vec::new();
    }

    let code_lines = strip_comments_and_strings(source_text);
    let mut matches = Vec::new();
    let mut depth = 0usize;
    let mut scopes: Vec<ScopeFrame> = Vec::new();
    let mut pending_class: Option<String> = None;

    for (idx, code_line) in code_lines.iter().enumerate() {
        if code_line.contains(method_name)
            && let Some(hit) = candidate_on_line(
                &code_lines,
                idx,
                method_name,
                current_enclosing_class(&scopes),
                preferred_classes,
            )
        {
            matches.push(hit);
        }
        update_scopes(code_line, &mut depth, &mut scopes, &mut pending_class);
    }

    matches.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.line.cmp(&b.line)));
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_hidl_aidl_impl_class_names() {
        assert_eq!(
            derive_impl_class_names("IPower"),
            vec!["Power", "BnPower", "PowerImpl", "PowerService"]
        );
        assert_eq!(
            derive_impl_class_names("IMtkPower"),
            vec![
                "MtkPower",
                "BnMtkPower",
                "MtkPowerImpl",
                "MtkPowerService"
            ]
        );
        assert_eq!(
            derive_impl_class_names("android::hardware::power::IPower"),
            vec!["Power", "BnPower", "PowerImpl", "PowerService"]
        );
        assert_eq!(
            derive_impl_class_names("Foo"),
            vec!["FooImpl", "FooService", "BnFoo"]
        );
        assert_eq!(
            derive_impl_class_names("Input"),
            vec!["InputImpl", "InputService", "BnInput"]
        );
        assert!(derive_impl_class_names("").is_empty());
        assert!(derive_impl_class_names("123Bad").is_empty());
    }

    #[test]
    fn detects_pure_virtual_declarations() {
        assert!(is_pure_virtual_decl(
            "virtual ndk::ScopedAStatus setMode(Mode type, bool enabled) = 0;"
        ));
        assert!(is_pure_virtual_decl(
            "    virtual void flush() const noexcept override = 0; // pure"
        ));
        assert!(is_pure_virtual_decl("virtual ~IPower() = 0;"));
        assert!(is_pure_virtual_decl(
            "virtual int compute(int x = 0) const = 0 ;"
        ));

        assert!(!is_pure_virtual_decl("virtual int compute(int x = 0);"));
        assert!(!is_pure_virtual_decl("virtual void foo() override;"));
        assert!(!is_pure_virtual_decl("virtual void foo() = default;"));
        assert!(!is_pure_virtual_decl("virtual void foo() = delete;"));
        assert!(!is_pure_virtual_decl("virtual void foo() = 10;"));
        assert!(!is_pure_virtual_decl("int value = 0;"));
        assert!(!is_pure_virtual_decl("// virtual void foo() = 0;"));
        assert!(!is_pure_virtual_decl("/* virtual void foo() = 0; */"));
        assert!(!is_pure_virtual_decl(
            "const char* msg = \"virtual void foo() = 0;\";"
        ));
    }

    #[test]
    fn finds_out_of_line_and_ranks_preferred_classes_highest() {
        let source = r#"
namespace aidl::android::hardware::power::impl {

// Power::setMode(Mode type, bool enabled) {
/*
 * Power::setMode(Mode type, bool enabled) {
 */
void Helper::setMode(Mode type, bool enabled) {
    const char* s = "Power::setMode(Mode::LAUNCH, true) {";
    (void)s;
    Power::setMode(type, enabled);
    if (Power::setMode(type, enabled)) {
        return;
    }
}

ndk::ScopedAStatus BnPower::setMode(Mode type, bool enabled) {
    return ndk::ScopedAStatus::ok();
}

ndk::ScopedAStatus Power::setMode(Mode type, bool enabled) {
    return ndk::ScopedAStatus::ok();
}

}  // namespace
"#;
        let preferred = derive_impl_class_names("IPower");
        let hits = find_override_lines(source, "setMode", &preferred);

        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].class_name, "Power");
        assert_eq!(hits[0].method_name, "setMode");
        assert_eq!(hits[0].line, 21);
        assert_eq!(hits[1].class_name, "BnPower");
        assert_eq!(hits[1].line, 17);
        assert_eq!(hits[2].class_name, "Helper");
        assert_eq!(hits[2].line, 8);
        assert!(hits[0].score > hits[1].score);
        assert!(hits[1].score > hits[2].score);
    }

    #[test]
    fn finds_override_methods_and_excludes_pure_virtual_and_calls() {
        let header = r#"
class IPower {
public:
    virtual ndk::ScopedAStatus setMode(Mode type, bool enabled) = 0;
    virtual ndk::ScopedAStatus setBoost(
        Boost type,
        int32_t durationMs) = 0;
};

class OtherPower : public IPower {
public:
    ndk::ScopedAStatus setMode(Mode type, bool enabled) override;
};

class Power : public BnPower {
public:
    ndk::ScopedAStatus setMode(Mode type, bool enabled) override {
        return ndk::ScopedAStatus::ok();
    }
};

class AbstractSub : public IPower {
public:
    virtual ndk::ScopedAStatus setMode(Mode type, bool enabled) override = 0;
};
"#;
        let preferred = derive_impl_class_names("IPower");
        let hits = find_override_lines(header, "setMode", &preferred);

        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].class_name, "Power");
        assert_eq!(hits[0].line, 17);
        assert_eq!(hits[1].class_name, "OtherPower");
        assert_eq!(hits[1].line, 12);
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn handles_multiline_signatures_and_templates() {
        let source = r#"
template <typename T>
void PowerImpl<T>::setMode(
    Mode type,
    bool enabled)
{
    (void)type;
    (void)enabled;
}

ndk::ScopedAStatus android::hardware::power::BnPower::setMode(
    Mode type,
    bool enabled) noexcept {
    return ndk::ScopedAStatus::ok();
}

void Power::setMode(Mode type, bool enabled) = delete;
"#;
        let preferred = derive_impl_class_names("IPower");
        let hits = find_override_lines(source, "setMode", &preferred);

        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].class_name, "BnPower");
        assert_eq!(hits[0].line, 11);
        assert_eq!(hits[1].class_name, "PowerImpl");
        assert_eq!(hits[1].line, 3);
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn ignores_calls_control_flow_and_non_matching_methods() {
        let source = r#"
void caller(IPower* p) {
    p->setMode(Mode::LAUNCH, true);
    p.setMode(Mode::LAUNCH, false);
    setMode(Mode::LAUNCH, true);
    return Power::setMode(Mode::LAUNCH, true);
    Power::setMode(Mode::LAUNCH, true);
    auto ptr = &Power::setMode;
    if (Power::setMode(Mode::LAUNCH, true)) {
        ALOGI("Power::setMode(x) {");
    }
    Power::setModeEx(Mode::LAUNCH, true);
}
"#;
        let preferred = derive_impl_class_names("IPower");
        assert!(find_override_lines(source, "setMode", &preferred).is_empty());
        assert!(find_override_lines(source, "", &preferred).is_empty());
    }
}
