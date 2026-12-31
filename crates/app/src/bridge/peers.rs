//! Terminal-editor peer tracking, project terminal docking, escape return,
//! and tab-strip projection.
use super::*;

impl Workspace {
    pub(crate) fn track_peer(&mut self) {
        let Some(shell) = self.desk_index() else {
            if self.panels.section == Section::Remote {
                self.panels.section = Section::Sessions;
            }
            return;
        };
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i != shell
                && let Some(desk) = tab.desk_mut()
            {
                desk.index.revoke();
            }
        }
        if let Content::Code(editor) = &self.tabs[self.active].content {
            let id = Rc::downgrade(&editor.read_id);
            if let Some(d) = self.tabs[shell].desk_mut() {
                d.last = id;
                d.compile_return = Weak::new();
            }
        }
    }
    pub(crate) fn peer_index(&self) -> Option<usize> {
        let shell = self.desk_index()?;
        if shell != self.active {
            return Some(shell);
        }
        self.last_editor(shell)
    }
    fn last_editor(&self, shell: usize) -> Option<usize> {
        let desk = self.tabs.get(shell)?.desk()?;
        // A newer tab can be hidden. After closing the focused editor,
        // prefer a surviving pane before choosing a background document.
        let layout = self
            .split
            .as_ref()
            .filter(|tree| tree.contains(shell))
            .or(desk.parked.as_ref());
        let mut visible = None;
        let mut fallback = None;
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(e) = desk.editor(t) {
                let last = desk.last.ptr_eq(&Rc::downgrade(&e.read_id));
                if layout.is_some_and(|tree| tree.contains(i)) {
                    if last {
                        return Some(i);
                    }
                    visible.get_or_insert(i);
                } else if last || fallback.is_none() {
                    fallback = Some(i);
                }
                if last && layout.is_none() {
                    return Some(i);
                }
            }
        }
        visible.or(fallback)
    }

    // Session rows return to the project. Explicit tab selection, Esc and
    // compile shortcuts must still be able to target the PTY directly.
    pub(crate) fn select_session(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.project_terminal() != Some(index)
            && self.paint.tab_names.groups.group(index).is_none()
            && let Some(editor) = self.last_editor(index)
        {
            self.pin_project_session(index);
            self.select(editor);
        } else {
            self.select(index);
        }
    }

    pub(crate) fn park_other_project(&mut self, target: usize) -> bool {
        let Some(shell) = self.project_terminal() else {
            return false;
        };
        let (Some(desk), Some(tab)) = (self.tabs[shell].desk(), self.tabs.get(target)) else {
            return false;
        };
        // Local files and Git views must not replace the pinned PTY either.
        if desk.editor(tab).is_some() {
            return false;
        }
        let parked = self.split.as_ref().and_then(|tree| {
            tree.remap(&|i| (i == shell || desk.editor(self.tabs.get(i)?).is_some()).then_some(i))
        });
        if let Some(desk) = self.tabs[shell].desk_mut() {
            desk.parked = parked.filter(|t| matches!(t, tiles::Tree::Cut { .. }));
        }
        true
    }
    fn is_ft_pair(&self, shell: usize) -> bool {
        let [Some(left), Some(right), None, None] = self.visible() else {
            return false;
        };
        left == shell
            && !self.stack()
            && self.tabs[shell]
                .desk()
                .and_then(|d| d.ft_pair.as_ref())
                .is_some_and(|(id, pct)| {
                    self.split_ratio() == *pct
                        && matches!(self.tabs.get(right).map(|t| &t.content),
                        Some(Content::Code(e)) if id.ptr_eq(&Rc::downgrade(&e.read_id)))
                })
    }
    pub(crate) fn forget_ft_pair(&mut self) {
        if let Some(i) = self.desk_index()
            && let Some(d) = self.tabs[i].desk_mut()
        {
            d.ft_pair = None;
        }
    }
    /// A key repeat after a focus change still belongs to the editor.
    /// A fresh press in the SSH shell always follows normal PTY routing.
    pub(crate) fn returning_escape(&mut self, held: bool) -> bool {
        let Some(desk) = self.tabs.get_mut(self.active).and_then(Tab::desk_mut) else {
            return false;
        };
        if !held {
            desk.returned_by_escape = false;
        }
        desk.returned_by_escape
    }
    pub(crate) fn escape_to_ssh(&mut self) -> bool {
        let Some(Content::Code(e)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return false;
        };
        if e.doc.selection().is_some() || e.doc.secondary_selections().next().is_some() {
            return false;
        }
        let Some(shell) = self.desk_index() else {
            return false;
        };
        if !matches!(&self.tabs[shell].content, Content::Shell(sh) if !sh.term.exited()) {
            return false;
        }
        let temporary = self.is_ft_pair(shell);
        if temporary {
            self.single();
        } else {
            self.forget_ft_pair();
        }
        self.select(shell);
        if let Some(desk) = self.tabs[shell].desk_mut() {
            desk.returned_by_escape = true;
        }
        true
    }
    pub(crate) fn switch_peer(&mut self, cx: &mut Context<Self>) {
        if let Some(peer) = self.peer_index() {
            self.focus_compile_peer(peer);
        } else if self.visible_all()[2].is_some() {
            self.next_tile(false);
        } else if self.desk().is_some() {
            if self.desk().is_some_and(|d| d.folder.is_some()) {
                self.reveal_section(Section::Remote);
                self.status = "选择一个远程文件开始编辑".into();
            } else {
                self.remote_prompt(cx);
            }
        } else {
            self.status = "没有关联的 SSH 终端。请从 SSH 标签打开远程项目".into();
        }
    }
    fn focus_compile_peer(&mut self, peer: usize) {
        let active = self.active;
        if self.visible_all().contains(&Some(peer)) {
            self.select(peer);
            return;
        }

        if let Content::Code(editor) = &self.tabs[active].content {
            let editor_id = Rc::downgrade(&editor.read_id);
            if self.swap_compile_pane(peer)
                && let Some(desk) = self.tabs[peer].desk_mut()
            {
                desk.compile_return = editor_id;
            }
        } else if self.tabs[active].desk().is_some_and(|desk| {
            matches!(&self.tabs[peer].content, Content::Code(editor)
                if desk.compile_return.ptr_eq(&Rc::downgrade(&editor.read_id)))
        }) {
            self.swap_compile_pane(peer);
        } else {
            self.select(peer);
        }
    }

    // A hidden shell borrows the focused editor's pane. Restore that same
    // pane on return, leaving the other editors and their splits in place.
    pub(crate) fn swap_compile_pane(&mut self, peer: usize) -> bool {
        let Some(tree) = &self.split else {
            self.select(peer);
            return false;
        };
        self.split = tree.remap(&|i| Some(if i == self.active { peer } else { i }));
        self.select(peer);
        true
    }

    pub(crate) fn project_terminal(&self) -> Option<usize> {
        let Some(tiles::Tree::Cut {
            down: true,
            children,
            ..
        }) = &self.split
        else {
            return None;
        };
        let tiles::Tree::Leaf(shell) = children[1] else {
            return None;
        };
        self.tabs
            .get(shell)?
            .desk()?
            .terminal_pinned
            .then_some(shell)
    }

    pub(crate) fn pin_project_session(&mut self, shell: usize) {
        if let Some(desk) = self.tabs[shell].desk_mut() {
            desk.terminal_pinned = true;
        }
        self.paint.tab_names.groups.extract(shell);
    }

    pub(crate) fn keep_project_terminal(&mut self) {
        let Some(shell) = self.desk_index() else {
            return;
        };
        if !self.tabs[shell]
            .desk()
            .is_some_and(|desk| desk.terminal_pinned)
        {
            return;
        }
        if self.project_terminal() == Some(shell) {
            self.layout.maximized = false;
            return;
        }
        // Explicit manual terminal groups and full four-pane groups take
        // precedence. Never evict a member to manufacture a fifth pane.
        let groups = &self.paint.tab_names.groups;
        if groups.group(shell).is_some()
            || groups
                .group(self.active)
                .is_some_and(|tree| tree.leaves()[3].is_some())
            || (shell == self.active && self.split.is_some())
        {
            return;
        }
        let previous_editor = self.last_editor(shell);
        let parked = self.tabs[shell].desk_mut().and_then(|d| d.parked.take());
        if let Some(mut tree) = parked
            && tree.valid(shell, self.tabs.len())
            && groups.group(self.active).is_none()
            && tree
                .leaves()
                .into_iter()
                .flatten()
                .all(|i| groups.group(i).is_none())
        {
            // Clicking a hidden file of a parked session changes only its
            // formerly focused pane. Keep sibling panes and divider ratios.
            if !tree.contains(self.active)
                && let Some(old) = previous_editor
                && tree.contains(old)
                && let Some(updated) = tree.remap(&|i| Some(if i == old { self.active } else { i }))
            {
                tree = updated;
            }
            if tree.contains(self.active) {
                self.split = Some(tree);
                self.layout.maximized = false;
                return;
            }
        }
        if shell == self.active {
            // Direct terminal shortcuts still focus the PTY, but a pinned
            // shell cannot be left full-screen with no visible active tab.
            if let Some(editor) = previous_editor {
                self.split = Some(tiles::Tree::pair(editor, shell, true, 70));
                self.layout.maximized = false;
            }
            return;
        }
        let previous = self.project_terminal();
        let mut upper = self
            .split
            .as_ref()
            .and_then(|tree| tree.remap(&|i| (i != shell && Some(i) != previous).then_some(i)))
            .unwrap_or(tiles::Tree::Leaf(self.active));
        if let Some(last) = upper.leaves()[3] {
            let spare = if last == self.active {
                upper.leaves()[2].unwrap_or(last)
            } else {
                last
            };
            upper = upper
                .remap(&|i| (i != spare).then_some(i))
                .expect("three panes retained");
        }
        self.split = Some(tiles::Tree::branch(
            upper,
            tiles::Tree::Leaf(shell),
            true,
            70,
        ));
        self.layout.maximized = false;
    }

    pub(crate) fn tab_strip_entries(&self) -> Vec<usize> {
        let groups = &self.paint.tab_names.groups;
        // An inactive project's terminal remains represented by its editor
        // tabs. Session identity distinguishes two connections to one host.
        let owners: std::collections::HashSet<_> = self
            .tabs
            .iter()
            .filter_map(|tab| {
                let Content::Code(ed) = &tab.content else {
                    return None;
                };
                let (file, owner) = ed.origin.peer()?;
                Some((file.host.as_str(), owner.as_ptr()))
            })
            .collect();
        (0..groups.count(self.tabs.len()))
            .map(|slot| groups.at(slot))
            .filter(|&i| {
                !self.tabs[i].desk().is_some_and(|desk| {
                    groups.group(i).is_none()
                        && desk.terminal_pinned
                        && owners.contains(&(desk.host.as_str(), Rc::as_ptr(&desk.id)))
                })
            })
            .collect()
    }

    pub(crate) fn tab_strip_active(&self) -> usize {
        let groups = &self.paint.tab_names.groups;
        if groups.group(self.active).is_none()
            && self
                .tabs
                .get(self.active)
                .and_then(Tab::desk)
                .is_some_and(|desk| desk.terminal_pinned)
            && let Some(editor) = self.peer_index()
        {
            groups.at(groups.slot(editor))
        } else {
            self.active
        }
    }
}
