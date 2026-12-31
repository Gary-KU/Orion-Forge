//! Tree-click editor placement and remote tab activation.
use super::*;

pub(crate) struct TreeOpen {
    file: RemoteFile,
    anchor: Option<Weak<()>>,
    // A fast read may finish between the two clicks. Retain one clean
    // predecessor for this gesture so a double click can restore its tab.
    replaced: std::cell::RefCell<Option<(Weak<()>, Tab)>>,
    new_tab: std::cell::Cell<bool>,
    pub ticket: std::cell::RefCell<std::sync::Weak<()>>,
}

impl TreeOpen {
    fn matches_anchor(&self, editor: &Editor) -> bool {
        self.anchor
            .as_ref()
            .is_some_and(|id| id.ptr_eq(&Rc::downgrade(&editor.read_id)))
    }

    // Closing an editor while its terminal has focus need not change the
    // active tab or cancel the SSH request. Never reuse a recycled slot.
    pub(crate) fn still_current(&self, workspace: &Workspace) -> bool {
        let Some(desk) = workspace.desk() else {
            return false;
        };
        desk.tree_open
            .as_deref()
            .is_some_and(|current| std::ptr::eq(current, self))
            && (self.anchor.is_none()
                || workspace.visible_all().into_iter().flatten().any(|i| {
                    desk.editor(&workspace.tabs[i])
                        .is_some_and(|ed| self.matches_anchor(ed))
                }))
    }
}

impl Workspace {
    fn bind_remote_editor(&mut self, i: usize, link: Option<Weak<()>>) -> bool {
        if let Some(link) = link
            && let Some(Tab {
                content: Content::Code(editor),
                ..
            }) = self.tabs.get_mut(i)
            && let Origin::Remote { owner, .. } = &mut editor.origin
        {
            if owner.upgrade().is_some() && !owner.ptr_eq(&link) {
                self.status = open::CONFLICT.into();
                return false;
            }
            *owner = link;
        }
        true
    }

    pub(crate) fn activate_remote(&mut self, i: usize, link: Option<Weak<()>>) -> bool {
        if !self.bind_remote_editor(i, link) {
            return false;
        }
        if self.active != i {
            self.remember_location();
        }
        self.select(i);
        true
    }

    pub(super) fn tree_open_intent(&mut self, file: RemoteFile, new_tab: bool) -> Option<Rc<TreeOpen>> {
        let shell = self.desk_index()?;
        let desk = self.tabs[shell].desk()?;
        if new_tab
            && let Some(open) = &desk.tree_open
            && open.file == file
            && (self.tabs[self.active].remote_file() == Some(&file)
                || self.jobs.operation.as_ref().is_some_and(|ticket| {
                    open.ticket
                        .borrow()
                        .ptr_eq(&std::sync::Arc::downgrade(ticket))
                }))
        {
            open.new_tab.set(true);
            return Some(open.clone());
        }
        // The last editor can have been closed or moved behind a different
        // tab while the terminal kept focus. Anchor only to a visible pane.
        let anchor = self
            .visible_all()
            .into_iter()
            .flatten()
            .filter_map(|i| {
                let ed = desk.editor(&self.tabs[i])?;
                let id = Rc::downgrade(&ed.read_id);
                Some(((i == self.active, desk.last.ptr_eq(&id)), id))
            })
            .max_by_key(|(priority, _)| *priority)
            .map(|(_, id)| id);
        let open = Rc::new(TreeOpen {
            file,
            anchor,
            replaced: Default::default(),
            new_tab: std::cell::Cell::new(new_tab),
            ticket: Default::default(),
        });
        self.tabs[shell].desk_mut()?.tree_open = Some(open.clone());
        Some(open)
    }

    pub(crate) fn install_tree_editor(&mut self, mut tab: Tab, owner: Weak<()>, open: &TreeOpen) {
        let Some(shell) = self.desk_index() else {
            return;
        };
        let Some(desk) = self.tabs[shell].desk() else {
            return;
        };
        let anchor = self.visible_all().into_iter().flatten().find(|&i| {
            desk.editor(&self.tabs[i])
                .is_some_and(|ed| open.matches_anchor(ed))
        });
        if !open.new_tab.get()
            && let Some(i) = anchor
            && self.tabs[i].remote_file().is_some()
            && !self.tabs[i].dirty()
            && !self.is_publishing_at(i)
            && let Content::Code(next) = &mut tab.content
            && let Origin::Remote { owner: link, .. } = &mut next.origin
        {
            *link = owner;
            let id = Rc::downgrade(&next.read_id);
            self.remember_location();
            self.dismiss_autocomplete();
            self.clear_jump_mark();
            let old = std::mem::replace(&mut self.tabs[i], tab);
            *open.replaced.borrow_mut() = Some((id, old));
            self.pin_project_session(shell);
            self.select(i);
            return;
        }
        self.tabs.push(tab);
        self.show_tree_editor(self.tabs.len() - 1, owner, open);
    }

    pub(crate) fn show_tree_editor(&mut self, mut index: usize, owner: Weak<()>, open: &TreeOpen) {
        let Some(shell) = self.desk_index() else {
            return;
        };
        if !self.bind_remote_editor(index, Some(owner)) {
            return;
        }
        if open.new_tab.get()
            && self.active == index
            && let Some((id, old)) = open.replaced.take()
            && matches!(&self.tabs[index].content, Content::Code(ed)
                if id.ptr_eq(&Rc::downgrade(&ed.read_id)))
            && !self
                .tabs
                .iter()
                .any(|tab| tab.remote_file() == old.remote_file())
        {
            let target = std::mem::replace(&mut self.tabs[index], old);
            index = self.tabs.len();
            self.tabs.push(target);
        }
        let active = self.active;
        let panes = self.visible_all();
        let anchor = self.tabs.iter().position(|tab| {
            self.tabs[shell]
                .desk()
                .and_then(|desk| desk.editor(tab))
                .is_some_and(|ed| open.matches_anchor(ed))
        });
        let anchor = anchor.filter(|&i| i != index);
        let move_shell = active == shell && self.project_terminal() != Some(shell);
        let mut tree = self.split.clone().or(Some(tiles::Tree::Leaf(active)));
        if move_shell {
            tree = tree.and_then(|tree| tree.remap(&|i| (i != shell).then_some(i)));
        }

        // Both gestures use the same pane. Only the tab lifetime differs.
        if let Some(layout) = &mut tree {
            if let Some(anchor) = anchor
                && layout.contains(anchor)
                && !layout.contains(index)
            {
                *layout = layout
                    .remap(&|i| Some(if i == anchor { index } else { i }))
                    .expect("all panes retained");
            }
            if move_shell && !layout.contains(index) {
                // A previously arranged terminal leaves a slot for the editor.
                tree = self
                    .split
                    .as_ref()
                    .and_then(|tree| tree.remap(&|i| Some(if i == shell { index } else { i })));
            }
        }
        self.pin_project_session(shell);
        if let Some(layout) = tree {
            if layout.contains(index) {
                self.split = matches!(layout, tiles::Tree::Cut { .. }).then_some(layout);
            }
        } else {
            self.split = None;
        }
        if move_shell || panes[1].is_none() {
            self.layout.maximized = false;
        }
        self.remember_location();
        self.select(index);
    }
}
