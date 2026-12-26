//! Pull syntax on demand from the two visible editors. There is no queue of
//! stale keystrokes: a busy editor is sampled again on the next notification.
use super::*;
use forge_editor::{Syntax, diff::Gutter};
use std::cell::Cell;
use std::sync::Arc;

type Pair = ((usize, usize), (usize, usize));
type BracketCache = ((u64, usize, usize), Option<Pair>);

#[derive(Default)]
pub struct Coloring {
    tree: Option<Arc<Syntax>>,
    requested: Option<u64>,
    changes: Option<((u64, u64), Gutter)>,
    brackets: Cell<Option<BracketCache>>,
    busy: bool,
}
impl Coloring {
    pub(crate) fn update_gutter(&mut self, doc: &Document, key: (u64, u64), marks: Gutter) {
        if doc.gutter_stamp() == Some(key) {
            self.changes = Some((key, marks));
        }
    }
    pub fn gutter(&self, doc: &Document) -> Option<&Gutter> {
        let key = doc.gutter_stamp()?;
        self.changes
            .as_ref()
            .filter(|(saved, _)| *saved == key)
            .map(|(_, marks)| marks)
    }
    pub fn pair(&self, doc: &Document, path: &std::path::Path) -> Option<Pair> {
        let key = doc.stamp();
        if let Some((stamp, pair)) = self.brackets.get()
            && key == stamp
        {
            return pair;
        }
        let pair = doc.bracket_pair(path);
        self.brackets.set(Some((key, pair)));
        pair
    }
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
        let visible = self.visible();
        if self.paint.visible_editors != Some(visible) {
            self.paint.visible_editors = Some(visible);
            for (index, tab) in self.tabs.iter_mut().enumerate() {
                if !visible.contains(&Some(index))
                    && let Content::Code(e) = &mut tab.content
                    && !e.colors.busy
                {
                    e.colors = Coloring::default();
                }
            }
        }
        for index in visible.into_iter().flatten() {
            if self.jobs.syntax_jobs >= 2 {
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
            if editor.colors.busy {
                continue;
            }
            // Sample the same revision for both jobs. A pending result must
            // match the saved baseline too, including asynchronous publishes.
            let changes = match editor.doc.gutter_stamp() {
                None => {
                    editor.colors.changes = None;
                    None
                }
                Some(key) if editor.colors.gutter(&editor.doc).is_none() => {
                    let original = match &editor.origin {
                        Origin::Remote { original, .. } => Some(original.clone()),
                        Origin::Local(_) | Origin::Log { .. } => None,
                    };
                    editor.doc.gutter_input(original).map(|input| (key, input))
                }
                _ => None,
            };
            let parse = if editor.colors.requested != Some(revision)
                && editor.colors.at(revision).is_none()
            {
                editor.colors.requested = Some(revision);
                let path = editor.origin.language_path();
                if Syntax::supported(&path) {
                    let input = editor.doc.syntax_input();
                    if input.is_none() {
                        editor.colors.tree = None;
                    }
                    input.map(|input| (path, input, editor.colors.tree.clone()))
                } else {
                    None
                }
            } else {
                None
            };
            if changes.is_none() && parse.is_none() {
                continue;
            }
            let ticket = Rc::downgrade(&editor.read_id);
            self.jobs.syntax_jobs += 1;
            editor.colors.busy = true;
            cx.spawn(async move |this, cx| {
                let (result, changes) = cx
                    .background_executor()
                    .spawn(async move {
                        let changes = changes.map(|(key, input)| (key, input.compute()));
                        let result = parse.map(|(path, input, previous)| {
                            forge_editor::analyze(&path, input, previous.as_deref())
                        });
                        (result, changes)
                    })
                    .await;
                let _ = this.update(cx, |s, cx| {
                    s.jobs.syntax_jobs -= 1;
                    let visible = s.visible();
                    if let Some(id) = ticket.upgrade() {
                        for (index, tab) in s.tabs.iter_mut().enumerate() {
                            if let Content::Code(e) = &mut tab.content
                                && Rc::ptr_eq(&id, &e.read_id)
                            {
                                if visible.contains(&Some(index)) {
                                    if let Some(result) = result {
                                        e.colors.finish(e.doc.stamp().0, revision, result);
                                    } else {
                                        e.colors.busy = false;
                                    }
                                    if let Some((key, marks)) = changes {
                                        e.colors.update_gutter(&e.doc, key, marks);
                                    }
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
