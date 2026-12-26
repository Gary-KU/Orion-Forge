//! A hidden tab may still share the last editor slot with other files.
//! Plan the replacement against the original tab order, before renumbering.
use super::*;

impl Workspace {
    pub(crate) fn replacement_editor(&mut self, closing: usize) -> Option<usize> {
        let Content::Code(ed) = &self.tabs.get(closing)?.content else {
            return None;
        };
        let (file, owner) = ed.origin.peer()?;
        let (shell, desk) = self.tabs.iter().enumerate().find_map(|(i, tab)| {
            let desk = tab.desk()?;
            (desk.terminal_pinned && desk.owns(file, owner)).then_some((i, desk))
        })?;
        let visible = self.project_terminal() == Some(shell);
        let tree = if visible {
            self.split.as_ref()
        } else {
            desk.parked.as_ref()
        }?;
        if tree.leaves() != [Some(closing), Some(shell), None, None] {
            return None;
        }
        let groups = &self.paint.tab_names.groups;
        let slot = groups.slot(closing);
        let next = (0..slot)
            .rev()
            .chain(slot + 1..groups.count(self.tabs.len()))
            .map(|pos| groups.at(pos))
            .find(|&i| desk.editor(&self.tabs[i]).is_some())?;
        let id = Rc::downgrade(&desk.editor(&self.tabs[next])?.read_id);
        let desk = self.tabs[shell].desk_mut()?;
        // When the terminal or another server owns focus, select() will not
        // run for this editor. Keep the return target in sync explicitly.
        desk.last = id;
        if visible {
            Some(next)
        } else {
            // Keep the old divider ratio. remove_tab remaps all parked trees
            // together after tabs.remove(), including this replacement.
            desk.parked = desk
                .parked
                .as_ref()
                .and_then(|tree| tree.remap(&|i| Some(if i == closing { next } else { i })));
            None
        }
    }
}
