use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
#[derive(Default)]
pub struct Project {
    pub hits: Vec<forge_project::Hit>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Project {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Workspace {
    pub fn search(&mut self, query: String, cx: &mut Context<Self>) {
        self.project = Project::default();
        let cancel = self.project.cancel.clone();
        let root = self.cwd.clone();
        self.status = "正在扫描项目…".into();
        cx.spawn(async move |this, cx| {
            let token = cancel.clone();
            let found = cx
                .background_executor()
                .spawn(async move { forge_project::search(&root, &query, &token) })
                .await;
            let _ = this.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                match found {
                    Ok(hits) => {
                        s.status = format!("{} 项结果，最多显示 100 项", hits.len());
                        s.project.hits = hits;
                    }
                    Err(err) => s.status = err,
                }
                cx.notify();
            });
        })
        .detach();
    }
}
impl Workspace {
    pub fn move_page(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(Tab {
            content: Content::Code(e),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return;
        };
        let Some((page, count)) = e.doc.page() else {
            if matches!(key, "home" | "end") {
                if key == "home" {
                    e.doc.set_cursor(0, 0);
                } else {
                    e.doc.set_cursor(usize::MAX, usize::MAX);
                }
                e.reveal(self.grid);
            }
            return;
        };
        let next = match key {
            "home" => 0,
            "end" => count - 1,
            "pageup" => page.saturating_sub(1),
            _ => (page + 1).min(count - 1),
        };
        let Origin::Local(path) = &e.origin else {
            return;
        };
        let path = path.clone();
        e.read_id = Rc::new(());
        let id = Rc::downgrade(&e.read_id);
        if next == page {
            return;
        }
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Document::load_page(path, next) })
                .await;
            let Some(id) = id.upgrade() else { return };
            let _ = this.update(cx, |s, cx| {
                for t in &mut s.tabs {
                    if let Content::Code(e) = &mut t.content
                        && Rc::ptr_eq(&id, &e.read_id)
                    {
                        match result {
                            Ok(doc) => {
                                e.doc = doc;
                                e.top = 0;
                                e.left = 0;
                            }
                            Err(err) => s.status = err,
                        }
                        cx.notify();
                        break;
                    }
                }
            });
        })
        .detach();
    }
}
