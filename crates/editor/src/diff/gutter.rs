//! Compare the loaded or last written content, never the filesystem or Git
//! index. Only the two immutable handles are captured on the UI thread.
use super::{Lines, MAX_BYTES, edit_script};
use crate::Document;
use ropey::Rope;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Added,
    Changed,
    Deleted,
}

#[derive(Default)]
pub struct Gutter(Vec<Option<Mark>>);

impl Gutter {
    pub fn at(&self, line: usize) -> Option<Mark> {
        self.0.get(line).copied().flatten()
    }
}

enum Baseline {
    Local(Rope),
    Remote(Arc<str>),
}

pub struct GutterInput {
    original: Baseline,
    current: Rope,
    crlf: bool,
}

impl Document {
    /// Publishing can change the baseline without changing the live revision.
    pub fn gutter_stamp(&self) -> Option<(u64, u64)> {
        (self.page.is_none() && self.dirty() && self.byte_len() <= MAX_BYTES)
            .then_some((self.state.revision, self.saved_revision))
    }

    pub fn gutter_input(&self, remote: Option<Arc<str>>) -> Option<GutterInput> {
        self.gutter_stamp()?;
        let original = if let Some(local) = &self.local {
            if local.baseline.len_bytes() > MAX_BYTES {
                return None;
            }
            Baseline::Local(local.baseline.clone())
        } else {
            Baseline::Remote(remote.filter(|s| s.len() <= MAX_BYTES)?)
        };
        Some(GutterInput {
            original,
            current: self.state.text.clone(),
            crlf: self.uses_crlf(),
        })
    }
}

impl GutterInput {
    pub fn compute(self) -> Gutter {
        let mut old = match self.original {
            Baseline::Local(text) => text.to_string(),
            Baseline::Remote(text) => text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned(),
        };
        let mut new = self.current.to_string();
        if old == new {
            return Gutter::default();
        }
        // Appending a line must not also mark its previously unterminated
        // predecessor as modified. This projection is for the gutter only.
        for text in [&mut old, &mut new] {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push_str(if self.crlf { "\r\n" } else { "\n" });
            }
        }
        let count = self.current.len_lines();
        let mut marks = vec![None; count];
        if old == new {
            marks[count - 1] = Some(Mark::Changed);
            return Gutter(marks);
        }
        let (changes, grouped) = edit_script(&Lines::new(&old), &Lines::new(&new));
        if grouped {
            // A broad fallback replacement would paint unchanged lines.
            return Gutter::default();
        }
        for hunk in changes {
            let shared = hunk.old.len().min(hunk.new.len());
            for (i, row) in hunk.new.clone().enumerate() {
                if let Some(mark) = marks.get_mut(row) {
                    *mark = Some(if i < shared {
                        Mark::Changed
                    } else {
                        Mark::Added
                    });
                }
            }
            if hunk.old.len() > shared {
                // Anchor a deletion at the next surviving row, or at EOF.
                marks[hunk.new.end.min(count - 1)].get_or_insert(Mark::Deleted);
            }
        }
        Gutter(marks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immutable_snapshot_marks_all_three_kinds_without_preview_clipping() {
        let base = "\u{feff}keep\r\nold\r\nstable\r\nremove\r\nlast";
        let mut d = Document::from_remote(base).unwrap();
        assert!(d.gutter_stamp().is_none());
        d.select_all();
        d.insert("keep\nnew\nextra\nstable\nlast");
        let input = d.gutter_input(Some(base.into())).unwrap();
        let stamp = d.gutter_stamp().unwrap();
        d.insert(" later");
        let marks = input.compute();
        assert_eq!(marks.at(0), None);
        assert_eq!(marks.at(1), Some(Mark::Changed));
        assert_eq!(marks.at(2), Some(Mark::Added));
        assert_eq!(marks.at(3), None);
        assert_eq!(marks.at(4), Some(Mark::Deleted));
        let newer = d.gutter_stamp();
        d.mark_published(stamp.0);
        assert_ne!(d.gutter_stamp(), newer);
        d.undo();
        assert!(d.gutter_stamp().is_none());
    }

    #[test]
    fn local_eof_insert_delete_and_undo_use_the_saved_rope() {
        let mut d = Document::from_text("a", Some("board.c".into()), None);
        d.set_cursor(0, 1);
        d.insert("\nb");
        let marks = d.gutter_input(None).unwrap().compute();
        assert_eq!(marks.at(0), None);
        assert_eq!(marks.at(1), Some(Mark::Added));
        d.undo();
        assert!(d.gutter_input(None).is_none());
        d.select_all();
        d.delete();
        assert_eq!(
            d.gutter_input(None).unwrap().compute().at(0),
            Some(Mark::Deleted)
        );
    }
}
