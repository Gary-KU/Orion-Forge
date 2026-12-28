//! Per-editor code folding cache, actions, and visual-row hit-test overlay.
//! Never mutates `Document::stamp()`.
use crate::{Editor, workspace_state::Interaction};
use forge_editor::folding::{FoldReport, FoldState};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RowFoldMeta {
    pub line: usize,
    pub is_first_visual_row: bool,
    pub is_last_visual_row: bool,
    pub foldable: bool,
    pub collapsed: bool,
    pub hidden_lines: usize,
    pub leading_cols: usize,
    pub pill_cells: Option<(usize, usize)>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CodeFoldOverlay {
    pub gutter_cells: usize,
    pub tab_width: usize,
    pub scroll_left: usize,
    pub rows: Vec<RowFoldMeta>,
    pub pair_cells: Vec<(usize, usize, usize)>,
}

#[derive(Clone, Default)]
pub(crate) struct EditorFold {
    pub state: FoldState,
    pub report: FoldReport,
    path_key: PathBuf,
    initialized: bool,
    pub overlay: Rc<RefCell<CodeFoldOverlay>>,
}

impl EditorFold {
    pub(crate) fn clear(&mut self) {
        self.state.unfold_all();
        self.report = FoldReport::default();
        self.path_key.clear();
        self.initialized = false;
        let mut overlay = self.overlay.borrow_mut();
        overlay.rows.clear();
        overlay.pair_cells.clear();
    }

    pub(crate) fn active_state(&self, enabled: bool) -> Option<&FoldState> {
        (enabled && !self.state.is_empty()).then_some(&self.state)
    }
}

fn first_non_blank_col(doc: &forge_editor::Document, line: usize) -> usize {
    if line >= doc.line_count() {
        return 0;
    }
    let mut col = 0usize;
    for ch in doc.line_chars(line) {
        if ch == ' ' || ch == '\t' {
            col += 1;
        } else {
            return col;
        }
    }
    0
}

impl Editor {
    pub(crate) fn sync_folds(&mut self) {
        let rev = self.doc.stamp().0;
        let path = self.origin.language_path();
        if self.folding.initialized
            && self.folding.report.revision == rev
            && self.folding.path_key == path
        {
            return;
        }
        let report = self.doc.folding_ranges(&path);
        if self.folding.initialized && self.folding.path_key == path {
            self.folding
                .state
                .reconcile(&report.ranges, self.doc.line_count(), rev);
        } else {
            self.folding.state.unfold_all();
        }
        self.folding.report = report;
        self.folding.path_key = path;
        self.folding.initialized = true;
    }

    fn snap_cursor_out_of_folds(&mut self) {
        let row = self.doc.cursor().0;
        if self.folding.state.is_hidden(row) {
            let safe = self.folding.state.snap_backward(row);
            let col = first_non_blank_col(&self.doc, safe);
            self.doc.set_cursor(safe, col);
        }
        if self.folding.state.is_hidden(self.top) {
            self.top = self.folding.state.snap_backward(self.top);
            self.wrap_start = 0;
            self.wrap_column = 0;
        }
    }

    pub(crate) fn toggle_fold(&mut self, line: usize) -> bool {
        self.sync_folds();
        let changed = self.folding.state.toggle(line, &self.folding.report.ranges);
        if changed {
            self.snap_cursor_out_of_folds();
        }
        changed
    }

    pub(crate) fn toggle_fold_recursive(&mut self, line: usize) -> bool {
        self.sync_folds();
        let changed = self
            .folding
            .state
            .toggle_recursive(line, &self.folding.report);
        if changed {
            self.snap_cursor_out_of_folds();
        }
        changed
    }

    pub(crate) fn unfold_line(&mut self, line: usize) -> bool {
        self.folding.state.unfold(line)
    }

    pub(crate) fn fold_at_cursor(&mut self) -> bool {
        self.sync_folds();
        let row = self.doc.cursor().0;
        let Some(range) = self
            .folding
            .report
            .enclosing_uncollapsed(row, &self.folding.state)
        else {
            return false;
        };
        let changed = self.folding.state.fold(range);
        if changed && self.folding.state.is_hidden(row) {
            let col = first_non_blank_col(&self.doc, range.start);
            self.doc.set_cursor(range.start, col);
        }
        changed
    }

    pub(crate) fn unfold_at_cursor(&mut self) -> bool {
        self.sync_folds();
        let row = self.doc.cursor().0;
        if self.folding.state.unfold(row) {
            return true;
        }
        if self.folding.state.unfold_enclosing(row) {
            return true;
        }
        if let Some(range) = self.folding.report.enclosing(row) {
            return self.folding.state.unfold(range.start);
        }
        false
    }

    pub(crate) fn fold_all(&mut self) -> bool {
        self.sync_folds();
        if self.folding.report.ranges.is_empty() {
            return false;
        }
        let rev = self.doc.stamp().0;
        self.folding
            .state
            .fold_all(&self.folding.report.ranges, rev);
        self.snap_cursor_out_of_folds();
        true
    }

    pub(crate) fn unfold_all(&mut self) -> bool {
        if self.folding.state.is_empty() {
            return false;
        }
        self.folding.state.unfold_all();
        true
    }
}

pub(crate) fn clear_hover(interaction: &mut Interaction) {
    interaction.gutter_hover = None;
    interaction.pill_hover = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Content, Tab, appearance};

    fn c_editor(text: &str) -> Box<Editor> {
        let source = crate::RemoteFile {
            host: "fixture".into(),
            path: "demo.c".into(),
        };
        let Content::Code(ed) = Tab::from_remote(source, text.into()).unwrap().content else {
            unreachable!()
        };
        ed
    }

    #[test]
    fn fold_unfold_reveal_and_stamp_invariance() {
        let src = "int foo(void) {\n    int a = 1;\n    int b = 2;\n    return a + b;\n}\n";
        let mut ed = c_editor(src);
        let stamp_before = ed.doc.stamp();
        ed.doc.set_cursor(2, 4);
        assert!(ed.fold_at_cursor());
        assert!(ed.folding.state.is_collapsed(0));
        assert!(ed.folding.state.is_hidden(2));
        // Cursor snaps out of hidden interior to the header row.
        assert_eq!(ed.doc.cursor().0, 0);
        // Folding never modifies document revision or dirty state.
        assert_eq!(ed.doc.stamp(), stamp_before);
        assert!(!ed.doc.dirty());
        // Jumping/revealing a line inside a collapsed block auto-unfolds it.
        ed.doc.set_cursor(2, 4);
        ed.reveal((40, 10), &appearance::Options::default());
        assert!(!ed.folding.state.is_collapsed(0));
        assert!(!ed.folding.state.is_hidden(2));
        assert!(ed.fold_all());
        assert!(ed.folding.state.is_collapsed(0));
        assert!(ed.unfold_all());
        assert!(ed.folding.state.is_empty());
    }

    #[test]
    fn fold_all_clamps_scroll_minimap_and_toggle_snaps_cursor() {
        // Mimic a long DTSI file folded well below viewport height.
        let mut src = String::new();
        for i in 0..8 {
            src.push_str(&format!("&i2c{i} {{\n"));
            for j in 0..30 {
                src.push_str(&format!("    prop{j} = <{j}>;\n"));
            }
            src.push_str("};\n");
        }
        let source = crate::RemoteFile {
            host: "fixture".into(),
            path: "custom_camera.dtsi".into(),
        };
        let Content::Code(mut ed) = Tab::from_remote(source, src).unwrap().content else {
            unreachable!()
        };
        let rev0 = ed.folding.state.fold_rev();
        assert!(ed.doc.line_count() > 250);
        // Place cursor inside a block and collapse via gutter toggle.
        ed.doc.set_cursor(10, 4);
        assert!(ed.toggle_fold(0));
        assert!(ed.folding.state.fold_rev() > rev0);
        assert_eq!(ed.doc.cursor().0, 0);
        // Fold all from deep in the file clamps both unwrapped and wrapped viewports back to 0.
        ed.top = 200;
        let prefs = appearance::Options::default();
        assert!(ed.fold_all());
        ed.clamp_top((80, 40), &prefs);
        assert_eq!(ed.top, 0);
        let (vis_top, vis_total) = ed.top_visual();
        assert_eq!(vis_top, 0);
        assert!(
            vis_total <= 40,
            "expected <= 40 visible lines, got {vis_total}"
        );
        // Minimap layout for folded file reports full-height thumb & zero scroll travel.
        let layout = crate::view::minimap::Layout::compute(vis_total, vis_top, 40, 0, 500., None);
        assert_eq!(layout.thumb_h, 500.);
        assert_eq!(layout.scroll_frac(100., 0.), 0.);
        // Wrapped mode also clamps EOF cleanly when everything is folded.
        let mut wrap_prefs = prefs;
        wrap_prefs.wrap = true;
        ed.top = 200;
        ed.clamp_top((80, 40), &wrap_prefs);
        assert_eq!(ed.top, 0);
    }

    #[test]
    fn fold_at_cursor_climbs_out_of_already_collapsed_inner_block() {
        let src =
            "void outer(void) {\n    if (1) {\n        int x = 1;\n        int y = 2;\n    }\n}\n";
        let mut ed = c_editor(src);
        ed.doc.set_cursor(2, 8);
        assert!(ed.fold_at_cursor());
        assert!(ed.folding.state.is_collapsed(1));
        assert!(!ed.folding.state.is_collapsed(0));
        // Cursor lands on first non-whitespace column of `    if (1) {`.
        assert_eq!(ed.doc.cursor(), (1, 4));
        // Second Ctrl+Shift+[ on the collapsed inner header climbs to outer block.
        assert!(ed.fold_at_cursor());
        assert!(ed.folding.state.is_collapsed(0));
    }

    #[test]
    fn active_state_respects_disabled_flag_and_clear_resets_safely() {
        let src = "void f(void) {\n    int x = 1;\n    int y = 2;\n}\n";
        let mut ed = c_editor(src);
        assert!(ed.folding.active_state(true).is_none());
        assert!(ed.fold_all());
        assert!(ed.folding.active_state(true).is_some());
        assert!(ed.folding.active_state(false).is_none());
        ed.folding.clear();
        assert!(ed.folding.active_state(true).is_none());
        assert!(!ed.unfold_all());
    }
}
