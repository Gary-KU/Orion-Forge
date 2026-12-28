//! A bounded lookup for the bracket at either edge of a caret. This is a
//! local visual aid, not validation of a whole translation unit.
use crate::{
    Document,
    highlight::{COMMENT, STRING, highlight_for_path},
};
use std::path::Path;

type Position = (usize, usize);
type Pair = (Position, Position);
const LINES: usize = 512;
const BYTES: usize = 64 * 1024;
const DEPTH: usize = 256;

fn bracket(c: char) -> bool {
    matches!(c, '(' | ')' | '{' | '}' | '[' | ']')
}

impl Document {
    pub fn bracket_pair(&self, path: &Path) -> Option<Pair> {
        let (line, col) = self.cursor();
        let text = &self.state.text;
        let here = self.offset();
        let (at, token) = if let Some(c) = text.get_char(here).filter(|&c| bracket(c)) {
            ((line, col), c)
        } else {
            (
                (line, col.checked_sub(1)?),
                text.get_char(here - 1).filter(|&c| bracket(c))?,
            )
        };
        let opening = matches!(token, '(' | '[' | '{');
        let first = line.saturating_sub(if opening { 8 } else { LINES });
        let last = if opening {
            (line + LINES).min(self.line_count() - 1)
        } else {
            line
        };
        let mut budget = BYTES;
        let mut stack = Vec::new();
        let mut block = false;
        for row in first..=last {
            budget = budget.checked_sub(text.line(row).len_bytes())?;
            let source = self.line(row);
            let mut start = 0;
            if block {
                let Some(end) = source.find("*/") else {
                    continue;
                };
                start = end + 2;
                block = false;
            }
            let mut index = source[..start].chars().count();
            for (span, kind) in highlight_for_path(path, &source[start..]) {
                if kind == COMMENT || kind == STRING {
                    block = kind == COMMENT && span.starts_with("/*") && !span.ends_with("*/");
                    index += span.chars().count();
                    continue;
                }
                for c in span.chars() {
                    let pos = (row, index);
                    index += 1;
                    if !bracket(c) || (opening && pos < at) {
                        continue;
                    }
                    if matches!(c, '(' | '[' | '{') {
                        if stack.len() >= DEPTH {
                            return None;
                        }
                        stack.push((c, pos));
                    } else if let Some((open, from)) = stack.pop() {
                        if !matches!((open, c), ('(', ')') | ('[', ']') | ('{', '}')) {
                            if opening {
                                return None;
                            }
                            stack.clear();
                        } else if from == at || pos == at {
                            return Some((from, pos));
                        }
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_pairs_ignore_literals_and_comments_in_both_directions() {
        let path = Path::new("driver.c");
        let mut d = Document::from_remote("中(a[0], /* )\r\n ) */ \")\", x) // (").unwrap();
        d.set_cursor(0, 1);
        assert_eq!(d.bracket_pair(path), Some(((0, 1), (1, 12))));
        d.set_cursor(1, 13);
        assert_eq!(d.bracket_pair(path), Some(((0, 1), (1, 12))));
        d.set_cursor(1, 7);
        assert!(d.bracket_pair(path).is_none());
        d.set_cursor(0, 3);
        assert_eq!(d.bracket_pair(path), Some(((0, 3), (0, 5))));
    }

    #[test]
    fn mismatches_and_oversized_lines_have_no_false_partner() {
        for s in ["([)]".into(), format!("({})", "x".repeat(BYTES))] {
            let d = Document::from_remote(&s).unwrap();
            assert!(d.bracket_pair(Path::new("a.c")).is_none());
        }
    }

    #[test]
    fn long_function_matches_across_200_plus_lines_in_both_directions() {
        let path = Path::new("drivers/media/hal_probe.c");
        let header = "static int hal_probe(struct device *dev) ";
        let open_col = header.chars().count();
        let mut src = format!("{header}{{\n");
        for i in 0..240 {
            src.push_str(&format!("    ret += hal_write_reg(dev, 0x{i:04x}, val);\n"));
        }
        src.push_str("    return ret;\n}\n");
        let close_line = 242;
        let mut d = Document::from_remote(&src).unwrap();
        d.set_cursor(0, open_col);
        assert_eq!(d.bracket_pair(path), Some(((0, open_col), (close_line, 0))));
        d.set_cursor(close_line, 0);
        assert_eq!(d.bracket_pair(path), Some(((0, open_col), (close_line, 0))));
        d.set_cursor(close_line, 1);
        assert_eq!(d.bracket_pair(path), Some(((0, open_col), (close_line, 0))));

        // Beyond the 512-line safety bound, lookup stops cleanly without false matches.
        let far = format!("{{\n{}}}\n", "\n".repeat(LINES + 2));
        let mut over = Document::from_remote(&far).unwrap();
        over.set_cursor(0, 0);
        assert!(over.bracket_pair(path).is_none());
        over.set_cursor(LINES + 3, 0);
        assert!(over.bracket_pair(path).is_none());
    }
}
