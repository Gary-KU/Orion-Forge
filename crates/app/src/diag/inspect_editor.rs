//! Read-only diagnostics snapshot of editor options and open code tabs.
//! Never emits document text or full local/remote home directory paths.
use crate::{Content, Origin, Workspace};
use serde_json::{Value, json};
use std::path::{Component, Path};

const PATH_TAIL_COMPONENTS: usize = 3;

fn path_tail_remote(path: &str) -> String {
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let start = parts.len().saturating_sub(PATH_TAIL_COMPONENTS);
    parts[start..].join("/")
}

fn path_tail_local(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let start = parts.len().saturating_sub(PATH_TAIL_COMPONENTS);
    parts[start..].join("/")
}

impl Workspace {
    pub(crate) fn diag_editor_snapshot(&self) -> Value {
        let p = &self.prefs;
        let ty = &p.ty;
        let editors: Vec<Value> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(tab_index, tab)| {
                let Content::Code(ed) = &tab.content else {
                    return None;
                };
                let (origin_kind, host, path_tail) = match &ed.origin {
                    Origin::Remote { file, .. } => (
                        "remote",
                        Some(file.host.as_str()),
                        path_tail_remote(&file.path),
                    ),
                    Origin::Local(path) => ("local", None, path_tail_local(path)),
                    Origin::Log { file, .. } => (
                        "log",
                        Some(file.host.as_str()),
                        path_tail_remote(&file.path),
                    ),
                };
                let folded_regions = if ed.folding.state.is_empty() {
                    0
                } else {
                    ed.folding
                        .report
                        .ranges
                        .iter()
                        .filter(|r| ed.folding.state.is_collapsed(r.start))
                        .count()
                };
                let read_only = ed.doc.page().is_some() || matches!(ed.origin, Origin::Log { .. });
                Some(json!({
                    "tab_index": tab_index,
                    "active": tab_index == self.active,
                    "name": tab.name,
                    "origin_kind": origin_kind,
                    "host": host,
                    "path_tail": path_tail,
                    "dirty": ed.doc.dirty(),
                    "line_count": ed.doc.line_count(),
                    "cursor": ed.doc.cursor(),
                    "selection": ed.doc.selection(),
                    "folded_regions": folded_regions,
                    "top_row": ed.top,
                    "wrap_start": ed.wrap_start,
                    "read_only": read_only,
                    "syntax_len_ok": ed.doc.syntax_input().is_some(),
                }))
            })
            .collect();

        json!({
            "options": {
                "minimap": p.minimap,
                "code_folding": p.code_folding,
                "indent_guides": p.indent_guides,
                "rainbow_brackets": p.rainbow_brackets,
                "wrap": p.wrap,
                "crlf": p.crlf,
                "line_numbers": ty.numbers,
                "tab_width": ty.tab_width,
                "spaces": ty.spaces,
                "auto_indent": ty.auto_indent,
                "fast_save": p.fast_save,
                "ft_tab": p.ft_tab,
            },
            "minimap_hidden": self.minimap.hidden,
            "editors": editors,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_tail_keeps_at_most_three_components() {
        assert_eq!(
            path_tail_remote("/home/alice/kernel/drivers/i2c.c"),
            "kernel/drivers/i2c.c"
        );
        assert_eq!(path_tail_remote("/etc/hosts"), "etc/hosts");
        assert_eq!(path_tail_remote("demo.rs"), "demo.rs");
        assert_eq!(
            path_tail_local(Path::new("/home/alice/work/repo/src/lib.rs")),
            "repo/src/lib.rs"
        );
        assert_eq!(path_tail_local(Path::new("lib.rs")), "lib.rs");
    }
}
