//! Ring buffer of recent F12 / language / build diagnostic traces.
use super::*;

pub(crate) const MAX_TRACES: usize = 32;
const MAX_SYMBOL_CHARS: usize = 64;
const MAX_NOTE_CHARS: usize = 256;

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct TraceEntry {
    pub at_ms: u64,
    pub op: String,
    pub symbol: String,
    pub mode: String,
    pub elapsed_ms: u64,
    pub hits: usize,
    pub note: String,
}

fn truncate_chars(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((idx, _)) => s[..idx].to_owned(),
        None => s.to_owned(),
    }
}

fn push_trace(traces: &mut VecDeque<TraceEntry>, entry: TraceEntry) {
    while traces.len() >= MAX_TRACES {
        traces.pop_front();
    }
    traces.push_back(entry);
}

fn traces_json(traces: &VecDeque<TraceEntry>) -> serde_json::Value {
    let items: Vec<TraceEntry> = traces.iter().rev().cloned().collect();
    serde_json::json!({
        "count": items.len(),
        "items": items,
    })
}

impl Workspace {
    pub(crate) fn record_diag_trace(
        &mut self,
        op: &str,
        symbol: &str,
        mode: &str,
        elapsed_ms: u64,
        hits: usize,
        note: &str,
    ) {
        let entry = TraceEntry {
            at_ms: self.diag.started_at.elapsed().as_millis() as u64,
            op: op.to_owned(),
            symbol: truncate_chars(&super::events::redact(symbol), MAX_SYMBOL_CHARS),
            mode: mode.to_owned(),
            elapsed_ms,
            hits,
            note: truncate_chars(&super::events::redact(note), MAX_NOTE_CHARS),
        };
        push_trace(&mut self.diag.traces, entry);
    }

    pub(crate) fn diag_f12_traces(&self) -> serde_json::Value {
        traces_json(&self.diag.traces)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_NOTE_CHARS, MAX_SYMBOL_CHARS, MAX_TRACES, TraceEntry, VecDeque, push_trace,
        traces_json, truncate_chars,
    };

    #[test]
    fn ring_cap_and_newest_first_order() {
        let mut traces = VecDeque::new();
        let total = MAX_TRACES + 5;
        for i in 0..total {
            push_trace(
                &mut traces,
                TraceEntry {
                    at_ms: i as u64,
                    op: "Definition".to_owned(),
                    symbol: truncate_chars(&format!("sym_{i}"), MAX_SYMBOL_CHARS),
                    mode: "clangd".to_owned(),
                    elapsed_ms: i as u64 * 2,
                    hits: i,
                    note: truncate_chars("ok", MAX_NOTE_CHARS),
                },
            );
        }

        assert_eq!(traces.len(), MAX_TRACES);

        let snap = traces_json(&traces);
        assert_eq!(snap["count"].as_u64(), Some(MAX_TRACES as u64));
        let items = snap["items"].as_array().expect("items should be an array");
        assert_eq!(items.len(), MAX_TRACES);

        for (idx, item) in items.iter().enumerate() {
            let expected = (total - 1 - idx) as u64;
            assert_eq!(item["at_ms"].as_u64(), Some(expected));
            assert_eq!(
                item["symbol"].as_str(),
                Some(format!("sym_{expected}").as_str())
            );
        }

        let long_utf8 = "中".repeat(MAX_NOTE_CHARS + 20);
        assert_eq!(
            truncate_chars(&long_utf8, MAX_SYMBOL_CHARS).chars().count(),
            MAX_SYMBOL_CHARS
        );
        assert_eq!(
            truncate_chars(&long_utf8, MAX_NOTE_CHARS).chars().count(),
            MAX_NOTE_CHARS
        );
    }
}
