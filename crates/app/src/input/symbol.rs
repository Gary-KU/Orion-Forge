//! Editor links are a local hit test. Only a click invokes the F12 action,
//! including its project/owner checks, authorization and history handling.
use super::*;

fn chord(m: Modifiers) -> bool {
    m.secondary() && m.number_of_modifiers() == 1
}

fn history_direction(button: MouseButton) -> Option<bool> {
    match button {
        MouseButton::Navigate(NavigationDirection::Back) => Some(false),
        MouseButton::Navigate(NavigationDirection::Forward) => Some(true),
        _ => None,
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) struct Mark {
    pub row: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Copy, Clone)]
struct Pane {
    index: usize,
    origin: Point<Pixels>,
    grid: (u16, u16),
}

impl Pane {
    /// Check eligibility when establishing the hover region and again at
    /// click time. Pointer motion never searches open sessions.
    fn eligible(self, ws: &Workspace) -> bool {
        let Some(Content::Code(ed)) = ws.tabs.get(self.index).map(|tab| &tab.content) else {
            return false;
        };
        if ed.doc.page().is_some() {
            return false;
        }
        match &ed.origin {
            Origin::Log { .. } => false,
            Origin::Local(path) => {
                forge_tools::workspace::language(path).is_some()
                    || path.extension().is_some_and(|e| {
                        ["css", "scss", "less"]
                            .iter()
                            .any(|s| e.eq_ignore_ascii_case(s))
                    })
            }
            // Inactive panes need their own SSH owner, not the active desk.
            Origin::Remote { owner, file, .. } => ws.tabs.iter().any(|tab| {
                let Content::Shell(sh) = &tab.content else {
                    return false;
                };
                let Some(desk) = sh.desk.as_deref() else {
                    return false;
                };
                !sh.term.exited()
                    && desk.owner().ptr_eq(owner)
                    && desk
                        .bound_project()
                        .is_some_and(|root| root.host() == file.host && root.contains(&file.path))
            }),
        }
    }

    fn cell(self, ws: &Workspace, position: Point<Pixels>) -> Option<(usize, usize)> {
        let face = ws.face(self.index);
        let x = f32::from(position.x - self.origin.x) / face.cell();
        let y = f32::from(position.y - self.origin.y) / f32::from(face.height);
        if x < 0. || y < 0. || x >= f32::from(self.grid.0) || y >= f32::from(self.grid.1) {
            return None;
        }
        Some((y as usize, x as usize))
    }
    fn hit(self, ws: &Workspace, position: Point<Pixels>) -> Option<(Mark, (usize, usize))> {
        let (row, cell) = self.cell(ws, position)?;
        let Content::Code(ed) = &ws.tabs.get(self.index)?.content else {
            return None;
        };
        symbol(ed, &ws.prefs, self.grid, row, cell)
    }
}

/// Work in physical tab stops, then clip the underline in visual cells.
/// The LSP/ctags position remains a scalar column even on a wrapped row.
fn symbol(
    ed: &Editor,
    prefs: &appearance::Options,
    grid: (u16, u16),
    row: usize,
    cell: usize,
) -> Option<(Mark, (usize, usize))> {
    let ty = ed.typography(prefs.ty);
    let numbers = gutter(ty.numbers, grid.0);
    if cell < numbers || cell >= usize::from(grid.0) || row >= usize::from(grid.1) {
        return None;
    }
    let (line, start, end, mut x, left) = if prefs.wrap {
        let r = wrapped::Wrap::new(grid, ty).visible(ed, row + 1).nth(row)?;
        (r.line, r.start, r.end, r.column, r.column)
    } else {
        let line_count = ed.doc.line_count();
        let line = if ed.folding.state.is_empty() {
            ed.top + row
        } else {
            let mut cur = ed.folding.state.snap_forward(ed.top, line_count)?;
            for _ in 0..row {
                cur = ed.folding.state.next_visible(cur, line_count)?;
            }
            cur
        };
        if line >= line_count {
            return None;
        }
        (line, 0, usize::MAX, 0, ed.left)
    };
    let path = ed.origin.syntax_path();
    let hyphen = path.extension().is_some_and(|e| {
        ["dts", "dtsi", "css", "scss", "less"]
            .iter()
            .any(|s| e.eq_ignore_ascii_case(s))
    });
    let target = left + cell - numbers;
    let right = left + usize::from(grid.0) - numbers;
    let mut begin = None;
    let mut clicked = None;
    for (offset, ch) in ed
        .doc
        .line_chars_from(line, start)
        .take(end - start)
        .enumerate()
    {
        let next = x + edit_width(ch, x, ty.tab_width);
        let word = ch.is_alphanumeric() || matches!(ch, '_' | '$') || (hyphen && ch == '-');
        if word {
            begin.get_or_insert((x, ch.is_numeric()));
        } else if next > x {
            if clicked.is_some() {
                break;
            }
            begin = None;
        }
        if x <= target && target < next {
            if !word || begin?.1 {
                return None;
            }
            clicked = Some(start + offset);
        }
        x = next;
        if x >= right {
            break;
        }
    }
    let col = clicked?;
    let mark = Mark {
        row,
        start: numbers + begin?.0.saturating_sub(left),
        end: numbers + x.min(right) - left,
    };
    Some((mark, (line, col)))
}

impl Workspace {
    pub(super) fn click_symbol(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        if !chord(e.modifiers) || e.click_count != 1 || !self.interaction.marked.is_empty() {
            return false;
        }
        let pane = Pane {
            index: self.active,
            origin: self.origin,
            grid: self.grid,
        };
        if !pane.eligible(self) {
            return false;
        }
        let Some((_, (row, col))) = pane.hit(self, e.position) else {
            return false;
        };
        let Content::Code(ed) = &mut self.tabs[self.active].content else {
            return false;
        };
        ed.doc.set_cursor(row, col);
        ed.reveal(self.grid, &self.prefs);
        self.interaction.selection = None;
        self.act(Action::Definition, cx);
        true
    }

    pub(crate) fn mouse_history(
        &mut self,
        e: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(forward) = history_direction(e.button) else {
            return;
        };
        if !forward
            && self.prompt.is_none()
            && self.picker.is_none()
            && !self.drawer_focused()
            && self.interaction.marked.is_empty()
            && let Some(repo) = self.active_git()
        {
            let can_back = repo.model.borrow().can_back();
            if can_back {
                self.git_op(&repo, crate::git::Op::Back, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if self.prompt.is_none()
            && self.picker.is_none()
            && !self.drawer_focused()
            && self.interaction.marked.is_empty()
            && self.can_navigate(forward)
        {
            self.travel(forward);
            cx.stop_propagation();
            cx.notify();
        }
    }
}

/// Built for the current frame only. No persistent hover to invalidate on
/// scrolling, owner changes, closing a tab or dragging a divider.
pub(crate) struct Symbols {
    pointer: Point<Pixels>,
    held: bool,
    editor: bool,
    panes: Vec<Pane>,
    hover: Option<(usize, Mark)>,
}

impl Symbols {
    pub(crate) fn new(w: &Window) -> Self {
        Self {
            pointer: w.mouse_position(),
            held: chord(w.modifiers()),
            editor: false,
            panes: Vec::new(),
            hover: None,
        }
    }
    pub(crate) fn track(
        &mut self,
        ws: &Workspace,
        index: usize,
        origin: Point<Pixels>,
        grid: (u16, u16),
    ) -> Option<Mark> {
        if ws.prompt.is_some()
            || ws.picker.is_some()
            || !ws.interaction.marked.is_empty()
            || !matches!(ws.tabs.get(index)?.content, Content::Code(_))
        {
            return None;
        }
        self.editor = true;
        if !self.held {
            return None;
        }
        let pane = Pane {
            index,
            origin,
            grid,
        };
        if !pane.eligible(ws) {
            return None;
        }
        self.panes.push(pane);
        let (mark, _) = pane.hit(ws, self.pointer)?;
        self.hover = Some((index, mark));
        Some(mark)
    }
    pub(crate) fn bind(self, d: Div, cx: &mut Context<Workspace>) -> Div {
        if !self.editor {
            return d;
        }
        let held = self.held;
        let d = d.on_modifiers_changed(cx.listener(move |_, e: &ModifiersChangedEvent, _, cx| {
            if chord(e.modifiers) != held {
                cx.notify();
            }
        }));
        if self.panes.is_empty() {
            return d;
        }
        d.on_mouse_move(cx.listener(move |ws, e: &MouseMoveEvent, _, cx| {
            // Crossing glyphs in the same identifier doesn't need another
            // rope traversal or a redraw, even on a long minified line.
            let changed = if let Some((index, mark)) = self.hover {
                !self.panes.iter().any(|p| {
                    p.index == index
                        && p.cell(ws, e.position).is_some_and(|(row, x)| {
                            row == mark.row && (mark.start..mark.end).contains(&x)
                        })
                })
            } else {
                self.panes.iter().any(|p| p.hit(ws, e.position).is_some())
            };
            if changed || !chord(e.modifiers) {
                cx.notify();
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn editor(file: &str, text: &str) -> Box<Editor> {
        let source = RemoteFile {
            host: "fixture".into(),
            path: file.into(),
        };
        let Content::Code(ed) = Tab::from_remote(source, text.into()).unwrap().content else {
            unreachable!()
        };
        ed
    }

    #[test]
    fn platform_modifier_and_side_buttons_follow_keyboard_navigation() {
        let shortcut = Modifiers::secondary_key();
        assert!(chord(shortcut));
        assert!(!chord(Modifiers::none()));
        assert!(!chord(Modifiers {
            shift: true,
            ..shortcut
        }));
        assert!(!chord(Modifiers {
            alt: true,
            ..shortcut
        }));
        assert_eq!(
            history_direction(MouseButton::Navigate(NavigationDirection::Back)),
            Some(false)
        );
        assert_eq!(
            history_direction(MouseButton::Navigate(NavigationDirection::Forward)),
            Some(true)
        );
        assert_eq!(history_direction(MouseButton::Middle), None);
    }

    #[test]
    fn c_gutter_tab_and_second_half_of_cjk_use_scalar_coordinates() {
        let e = editor("./demo.c", "\t中x + _foo12();");
        let p = appearance::Options::default();
        let hit = |x| symbol(&e, &p, (40, 3), 0, x);
        let first = Mark {
            row: 0,
            start: 17,
            end: 20,
        };
        assert_eq!(hit(18), Some((first, (0, 1))));
        assert_eq!(hit(19), Some((first, (0, 2))));
        assert_eq!(
            hit(28),
            Some((
                Mark {
                    row: 0,
                    start: 23,
                    end: 29
                },
                (0, 11)
            ))
        );
        for x in [0, 8, 9, 16, 20, 21, 29, 39, 40] {
            assert_eq!(hit(x), None, "x={x}");
        }
        assert_eq!(symbol(&e, &p, (40, 3), 1, 19), None);
    }

    #[test]
    fn wrapped_name_clips_underline_but_not_definition_column() {
        let mut e = editor("./Main.java", "abc launch_event()");
        let mut p = appearance::Options {
            wrap: true,
            ..Default::default()
        };
        p.ty.numbers = false;
        let grid = (7, 6);
        for (row, end, col) in [(1, 7, 5), (2, 5, 12)] {
            assert_eq!(
                symbol(&e, &p, grid, row, 1),
                Some((Mark { row, start: 0, end }, (0, col)))
            );
        }
        assert_eq!(symbol(&e, &p, grid, 3, 1), None);
        e.left = 6;
        p.wrap = false;
        assert_eq!(
            symbol(&e, &p, grid, 0, 5),
            Some((
                Mark {
                    row: 0,
                    start: 0,
                    end: 7
                },
                (0, 11)
            ))
        );
    }

    #[test]
    fn dts_hyphens_are_not_c_operators_and_hover_never_moves_caret() {
        let p = appearance::Options::default();
        for (file, hit) in [("./board.dtsi", true), ("./driver.c", false)] {
            let e = editor(file, "a-b 123 0xA");
            let before = e.doc.stamp();
            assert_eq!(symbol(&e, &p, (32, 1), 0, 10).is_some(), hit);
            assert!(symbol(&e, &p, (32, 1), 0, 14).is_none());
            assert!(symbol(&e, &p, (32, 1), 0, 19).is_none());
            assert_eq!(before, e.doc.stamp());
        }
    }

    #[test]
    fn unwrapped_symbol_hit_skips_collapsed_fold_lines() {
        let mut e = editor(
            "./demo.c",
            "void a(void) {\n    int hidden1 = 1;\n    int hidden2 = 2;\n}\nint target_fn(void);\n",
        );
        assert!(e.toggle_fold(0));
        let p = appearance::Options::default();
        // Visual row 0 = header (line 0), row 1 = closing `}` (line 3), row 2 = `int target_fn` (line 4).
        let hit = symbol(&e, &p, (40, 5), 2, 13);
        assert_eq!(hit.map(|(_, pos)| pos), Some((4, 4)));
    }
}
