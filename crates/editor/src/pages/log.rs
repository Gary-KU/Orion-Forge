//! Logs have a small look-ahead for cross-page matches. Only expose
//! the extra bytes if an actual selection crosses the visible seam.
use super::{CHUNK, boundaries};
use crate::{Document, search::Pattern};
use std::ops::Range;

pub struct LogQuery<'a> {
    pub terms: &'a [&'a str],
    pub sensitive: bool,
    pub backward: bool,
    pub from: Option<usize>,
}

pub fn page_index(index: u64, size: u64) -> u64 {
    index.min(size.saturating_sub(1) / CHUNK)
}

pub fn log_range(index: u64, size: u64) -> Range<u64> {
    let start = page_index(index, size) * CHUNK;
    start.saturating_sub(1)..start.saturating_add(CHUNK + 1028).min(size)
}

impl Document {
    pub fn log_offset(&self, backward: bool) -> usize {
        self.selection_offsets()
            .map_or_else(|| self.offset(), |s| s.start + usize::from(!backward))
    }

    pub fn log_page(
        index: u64,
        size: u64,
        data: &[u8],
        query: Option<LogQuery<'_>>,
    ) -> Result<Option<Self>, String> {
        let index = page_index(index, size);
        let range = log_range(index, size);
        if range.end - range.start != data.len() as u64 {
            return Err("日志已轮转或截断".into());
        }
        let start = index * CHUNK;
        let view = boundaries(start, start.saturating_add(CHUNK).min(size), size, data);
        let page = Some((index, size.div_ceil(CHUNK).max(1)));
        let head = String::from_utf8_lossy(&data[view.clone()]);
        let Some(query) = query else {
            return Ok(Some(Self::from_text(&head, None, page)));
        };
        let mut body = head.into_owned();
        let visible =
            body.chars().count() - usize::from(index == 0 && body.starts_with('\u{feff}'));
        body.push_str(&String::from_utf8_lossy(&data[view.end..]));
        let mut doc = Self::from_text(&body, None, page);
        let from = query
            .from
            .unwrap_or(if query.backward { visible } else { 0 })
            .min(visible);
        let best = query
            .terms
            .iter()
            .filter_map(|term| {
                let pattern = Pattern::new(term, query.sensitive)?;
                if query.backward {
                    pattern
                        .matches(&doc.state.text, 0)
                        .take_while(|hit| hit.start < from)
                        .last()
                } else {
                    pattern
                        .matches(&doc.state.text, from)
                        .next()
                        .filter(|hit| hit.start < visible)
                }
            })
            .min_by_key(|hit| {
                if query.backward {
                    usize::MAX - hit.start
                } else {
                    hit.start
                }
            });
        let Some(hit) = best else { return Ok(None) };
        let cutoff = visible.max(hit.end);
        if cutoff < doc.state.text.len_chars() {
            doc.state.text.remove(cutoff..);
        }
        doc.seek(hit.start);
        let anchor = doc.cursor();
        doc.seek(hit.end);
        doc.state.anchor = Some(anchor);
        Ok(Some(doc))
    }
}
