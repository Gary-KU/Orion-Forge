use super::{Document, MAX_TEXT, printable};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Navigation {
    Declaration,
    References,
    Preview,
    Rename(String),
}

impl Navigation {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Declaration => "声明",
            Self::References => "引用",
            Self::Preview => "定义预览",
            Self::Rename(_) => "重命名",
        }
    }
    pub fn valid(&self) -> bool {
        !matches!(self, Self::Rename(name) if !identifier(name))
    }
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn identifier(s: &str) -> bool {
    (1..=256).contains(&s.len())
        && printable(s)
        && s.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$'))
        && s.chars().all(word)
}

fn line_and_column(text: &str, row: usize, col: usize) -> Option<(&str, usize)> {
    if text.len() > MAX_TEXT {
        return None;
    }
    let line = text.split_inclusive('\n').nth(row)?;
    let line = line.trim_end_matches(['\n', '\r']);
    let column = line
        .char_indices()
        .map(|(i, _)| i)
        .chain([line.len()])
        .nth(col)?;
    Some((line, column))
}

/// Validates that `text` is within `MAX_TEXT`, `(row, col)` (0-based line and
/// UTF-8 char offset) is in bounds, and the cursor sits on or immediately after
/// a valid C/C++/Java identifier.
#[allow(dead_code)]
pub fn is_valid_symbol_position(text: &str, row: usize, col: usize) -> bool {
    extract_symbol_at(text, row, col).is_some()
}

/// Safely extracts the C/C++/Java identifier at `(row, col)` (0-based line and
/// UTF-8 char offset), returning `None` for empty/whitespace positions, invalid
/// bounds, or identifiers exceeding 256 bytes.
#[allow(dead_code)]
pub fn extract_symbol_at(text: &str, row: usize, col: usize) -> Option<String> {
    let (line, column) = line_and_column(text, row, col)?;
    let anchor = if line[column..].starts_with(word) {
        column
    } else {
        let prev = line[..column].chars().next_back()?;
        if word(prev) {
            column - prev.len_utf8()
        } else {
            return None;
        }
    };
    let start = line[..anchor]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| word(c))
        .last()
        .map_or(anchor, |(i, _)| i);
    let end = line[anchor..]
        .char_indices()
        .take_while(|&(_, c)| word(c))
        .last()
        .map_or(anchor, |(i, c)| anchor + i + c.len_utf8());
    let symbol = &line[start..end];
    identifier(symbol).then(|| symbol.to_owned())
}

/// The SSH client never accepts a server-supplied file path or replacement text.
/// Each byte offset refers to exactly one verified token in the sent snapshot.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenamePlan {
    pub old: String,
    pub new: String,
    pub offsets: Vec<usize>,
}
impl RenamePlan {
    pub(crate) fn valid(&self, doc: &Document) -> bool {
        self.valid_for(&doc.text, doc.row, doc.col)
    }
    pub fn valid_for(&self, text: &str, row: usize, col: usize) -> bool {
        if !identifier(&self.old)
            || !identifier(&self.new)
            || self.old == self.new
            || !(1..=512).contains(&self.offsets.len())
            || text.len() + self.new.len().saturating_sub(self.old.len()) * self.offsets.len()
                > MAX_TEXT
        {
            return false;
        }
        let mut lines = text.split_inclusive('\n');
        let base: usize = lines.by_ref().take(row).map(str::len).sum();
        let Some(line) = lines.next() else {
            return false;
        };
        let line = line.trim_end_matches(['\n', '\r']);
        let Some(column) = line
            .char_indices()
            .map(|(i, _)| i)
            .chain([line.len()])
            .nth(col)
        else {
            return false;
        };
        let cursor = base + column;
        let mut selected = false;
        let mut last_end = 0;
        for &start in &self.offsets {
            let Some(end) = start.checked_add(self.old.len()) else {
                return false;
            };
            if start < last_end
                || text.get(start..end) != Some(self.old.as_str())
                || text[..start].ends_with(word)
                || text[end..].starts_with(word)
            {
                return false;
            }
            selected |= (start..=end).contains(&cursor);
            last_end = end;
        }
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn semantic_actions_and_replies_cannot_switch_targets() {
        use super::super::{Action, Matches, Provider, ResultSet, valid_reply};
        let q = |file: &str, operation| Action::Navigate {
            file: file.into(),
            doc: Document {
                text: "int pin;".into(),
                row: 0,
                col: 4,
            },
            operation,
        };
        let query = q("a.c", Navigation::Rename("port".into()));
        assert!(query.valid());
        assert!(!q("other.txt", Navigation::Preview).valid());
        assert!(!q("../a.c", Navigation::References).valid());
        assert!(!q("a.c", Navigation::Rename("x\n".into())).valid());
        let rename = ResultSet::Rename(RenamePlan {
            old: "pin".into(),
            new: "port".into(),
            offsets: vec![4],
        });
        assert!(valid_reply(&query, &rename));
        assert!(!valid_reply(
            &q("a.c", Navigation::Rename("other".into())),
            &rename
        ));
        assert!(!valid_reply(&q("a.c", Navigation::References), &rename));
        let hits = ResultSet::Matches(Matches {
            fallback: None,
            source: Provider::Clangd,
            note: String::new(),
            items: vec![],
        });
        assert!(!valid_reply(&query, &hits));
        assert!(!valid_reply(&q("Hello.java", Navigation::Preview), &hits));
    }

    #[test]
    fn rename_reply_is_bound_to_cursor_boundaries_and_snapshot() {
        let doc = Document {
            text: "int pin;\r\n🙂 pin(pin2);".into(),
            row: 1,
            col: 2,
        };
        let mut plan = RenamePlan {
            old: "pin".into(),
            new: "port".into(),
            offsets: vec![4, 15],
        };
        assert!(plan.valid(&doc));
        for bad in [
            vec![4],
            vec![4, 15, 19],
            vec![15, 15],
            vec![15, usize::MAX],
            vec![11, 15],
            vec![15, 4],
        ] {
            plan.offsets = bad;
            assert!(!plan.valid(&doc));
        }
        for name in ["1bad", "x; cmd", "x\ny", "\u{202e}x"] {
            assert!(!Navigation::Rename(name.to_owned()).valid());
        }
    }

    #[test]
    fn extract_symbol_handles_word_positions_underscores_dollars_and_cpp_scope() {
        let src = "int pin;\n_foo_1 + $bar$baz;\nFoo::bar";
        // Start, middle, and right after end of `pin`
        assert_eq!(extract_symbol_at(src, 0, 4).as_deref(), Some("pin"));
        assert_eq!(extract_symbol_at(src, 0, 5).as_deref(), Some("pin"));
        assert_eq!(extract_symbol_at(src, 0, 6).as_deref(), Some("pin"));
        assert_eq!(extract_symbol_at(src, 0, 7).as_deref(), Some("pin"));
        assert!(is_valid_symbol_position(src, 0, 4));
        assert!(is_valid_symbol_position(src, 0, 7));

        // Leading `_` and `$` identifiers
        assert_eq!(extract_symbol_at(src, 1, 0).as_deref(), Some("_foo_1"));
        assert_eq!(extract_symbol_at(src, 1, 6).as_deref(), Some("_foo_1"));
        assert_eq!(extract_symbol_at(src, 1, 9).as_deref(), Some("$bar$baz"));
        assert_eq!(extract_symbol_at(src, 1, 17).as_deref(), Some("$bar$baz"));

        // C++ qualified name `Foo::bar`
        assert_eq!(extract_symbol_at(src, 2, 0).as_deref(), Some("Foo"));
        assert_eq!(extract_symbol_at(src, 2, 3).as_deref(), Some("Foo"));
        assert_eq!(extract_symbol_at(src, 2, 4), None);
        assert!(!is_valid_symbol_position(src, 2, 4));
        assert_eq!(extract_symbol_at(src, 2, 5).as_deref(), Some("bar"));
        assert_eq!(extract_symbol_at(src, 2, 8).as_deref(), Some("bar"));
    }

    #[test]
    fn extract_symbol_rejects_non_identifiers_bounds_and_oversized_inputs() {
        let src = "int x = 12345; // 123abc\r\n   \t  ";
        // Non-identifier positions: whitespace, operators, punctuation, numeric tokens
        assert_eq!(extract_symbol_at("", 0, 0), None);
        assert!(!is_valid_symbol_position("", 0, 0));
        assert_eq!(extract_symbol_at(src, 0, 6), None);
        assert_eq!(extract_symbol_at(src, 0, 10), None);
        assert_eq!(extract_symbol_at(src, 0, 14), None);
        assert_eq!(extract_symbol_at(src, 0, 20), None);
        assert_eq!(extract_symbol_at(src, 1, 3), None);

        // Out-of-bounds row/col (including past trimmed CRLF and usize::MAX)
        assert_eq!(extract_symbol_at(src, 0, 25), None);
        assert_eq!(extract_symbol_at(src, 0, usize::MAX), None);
        assert_eq!(extract_symbol_at(src, 2, 0), None);
        assert_eq!(extract_symbol_at(src, usize::MAX, 0), None);

        // Identifier length limit (256 bytes accepted, 257 rejected)
        let exact = "a".repeat(256);
        let too_long = "a".repeat(257);
        assert_eq!(extract_symbol_at(&exact, 0, 0).as_deref(), Some(exact.as_str()));
        assert_eq!(extract_symbol_at(&too_long, 0, 0), None);
        assert!(!is_valid_symbol_position(&too_long, 0, 0));

        // Document exceeding MAX_TEXT
        let huge = "a".repeat(MAX_TEXT + 1);
        assert_eq!(extract_symbol_at(&huge, 0, 0), None);
        assert!(!is_valid_symbol_position(&huge, 0, 0));
    }

    #[test]
    fn extract_symbol_is_utf8_multibyte_safe() {
        let src = "🙂 pin(pin2);\r\ncafé bar";
        assert_eq!(extract_symbol_at(src, 0, 0), None);
        assert_eq!(extract_symbol_at(src, 0, 1), None);
        assert_eq!(extract_symbol_at(src, 0, 2).as_deref(), Some("pin"));
        assert_eq!(extract_symbol_at(src, 0, 5).as_deref(), Some("pin"));
        assert_eq!(extract_symbol_at(src, 0, 6).as_deref(), Some("pin2"));
        assert_eq!(extract_symbol_at(src, 0, 10).as_deref(), Some("pin2"));
        assert_eq!(extract_symbol_at(src, 0, 11), None);
        assert_eq!(extract_symbol_at(src, 0, 12), None);

        // Multi-byte alphabetic char inside identifier
        assert_eq!(extract_symbol_at(src, 1, 3).as_deref(), Some("café"));
        assert_eq!(extract_symbol_at(src, 1, 4).as_deref(), Some("café"));
        assert_eq!(extract_symbol_at(src, 1, 5).as_deref(), Some("bar"));
        assert!(is_valid_symbol_position(src, 1, 4));

        // 200 chars but 300 UTF-8 bytes (> 256 byte limit)
        let multibyte_long = "a\u{00e9}".repeat(100);
        assert_eq!(multibyte_long.chars().count(), 200);
        assert!(multibyte_long.len() > 256);
        assert_eq!(extract_symbol_at(&multibyte_long, 0, 5), None);
    }
}
