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
}
