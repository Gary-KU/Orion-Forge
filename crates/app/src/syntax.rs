//! Pull syntax on demand from the two visible editors. There is no queue of
//! stale keystrokes: a busy editor is sampled again on the next notification.
use super::*;
use forge_editor::Syntax;
use std::sync::Arc;

#[derive(Default)]
pub struct Coloring {
    tree: Option<Arc<Syntax>>,
    requested: Option<u64>,
    busy: bool,
}
impl Coloring {
    pub fn at(&self, revision: u64) -> Option<&Syntax> {
        self.tree.as_deref().filter(|s| s.revision() == revision)
    }
    fn finish(&mut self, current: u64, requested: u64, result: Result<Syntax, String>) {
        self.busy = false;
        if current != requested {
            self.requested = None;
            return;
        }
        if let Ok(tree) = result
            && tree.revision() == requested
        {
            self.tree = Some(Arc::new(tree));
        }
        // On error retain lexical colors for this revision. Retrying on every
        // paint would create a busy loop if the parser's time budget expired.
    }
}

impl Workspace {
    pub fn schedule_syntax(&mut self, cx: &mut Context<Self>) {
        // Bound resident trees and in-flight parsing independently of tab count.
        let visible = (self.active, self.split);
        if self.visible_editors != Some(visible) {
            self.visible_editors = Some(visible);
            for (index, tab) in self.tabs.iter_mut().enumerate() {
                if index != self.active
                    && Some(index) != self.split
                    && let Content::Code(e) = &mut tab.content
                    && !e.colors.busy
                {
                    e.colors = Coloring::default();
                }
            }
        }
        for index in [Some(self.active), self.split].into_iter().flatten() {
            if self.syntax_jobs >= 2 {
                break;
            }
            let Some(Tab {
                content: Content::Code(editor),
                ..
            }) = self.tabs.get_mut(index)
            else {
                continue;
            };
            let revision = editor.doc.stamp().0;
            if editor.colors.busy
                || editor.colors.requested == Some(revision)
                || editor.colors.at(revision).is_some()
            {
                continue;
            }
            editor.colors.requested = Some(revision);
            let path = editor.origin.language_path();
            if !Syntax::supported(&path) {
                continue;
            }
            let Some(input) = editor.doc.syntax_input() else {
                editor.colors.tree = None;
                continue;
            };
            let previous = editor.colors.tree.clone();
            let ticket = Rc::downgrade(&editor.read_id);
            self.syntax_jobs += 1;
            editor.colors.busy = true;
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { forge_editor::analyze(&path, input, previous.as_deref()) })
                    .await;
                let _ = this.update(cx, |s, cx| {
                    s.syntax_jobs -= 1;
                    if let Some(id) = ticket.upgrade() {
                        for (index, tab) in s.tabs.iter_mut().enumerate() {
                            if let Content::Code(e) = &mut tab.content
                                && Rc::ptr_eq(&id, &e.read_id)
                            {
                                if index == s.active || s.split == Some(index) {
                                    e.colors.finish(e.doc.stamp().0, revision, result);
                                } else {
                                    e.colors = Coloring::default();
                                }
                                break;
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Coloring;
    use forge_editor::{Document, analyze};
    use std::path::Path;
    #[test]
    fn stale_results_never_color_a_newer_document() {
        let mut d = Document::from_remote("fn a() {}").unwrap();
        let original = d.syntax_input().unwrap();
        d.insert("//");
        let mut colors = Coloring {
            busy: true,
            requested: Some(0),
            ..Coloring::default()
        };
        colors.finish(d.stamp().0, 0, analyze(Path::new("a.rs"), original, None));
        assert!(colors.tree.is_none());
        assert!(!colors.busy && colors.requested.is_none());
    }
}
