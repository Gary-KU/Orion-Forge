use super::*;

#[derive(Clone, Copy)]
pub(crate) enum SearchAction {
    Previous,
    Next,
    Case,
    Replace,
    All,
}

impl Workspace {
    pub(crate) fn editor_prompt(&mut self, replace: Option<bool>, cx: &mut Context<Self>) {
        let Some(Tab {
            content: Content::Code(ed),
            ..
        }) = self.tabs.get(self.active)
        else {
            return;
        };
        let (page, text) = if let Some(replace) = replace {
            let value = ed
                .doc
                .selection()
                .filter(|(a, b)| a.0 == b.0 && b.1 - a.1 <= 128)
                .and_then(|_| ed.doc.selected_text())
                .unwrap_or_default();
            (
                Page::Query {
                    address: false,
                    case: false,
                    replace,
                    other: String::new(),
                },
                value,
            )
        } else {
            (Page::Goto, String::new())
        };
        let selected = !text.is_empty();
        self.show_hub(page, text, cx);
        self.hub.selected = selected;
    }

    pub(super) fn search_action(&mut self, action: SearchAction, cx: &mut Context<Self>) {
        if !self.interaction.marked.is_empty() {
            return;
        }
        let Some(p) = &self.prompt else { return };
        let Some(Tab {
            content: Content::Code(ed),
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return;
        };
        self.hub.error.clear();
        match &mut self.hub.page {
            Page::Goto => {
                let from = language::Place::at(ed);
                if !ed.doc.goto_position(&p.value) {
                    self.hub.error = "请输入有效的行号或行:列".into();
                    return;
                }
                ed.reveal(self.grid, &self.prefs);
                self.navigation.record(from);
                self.close_hub();
                return;
            }
            Page::Query {
                address,
                case,
                other,
                ..
            } => {
                let (query, replacement) = if *address {
                    (other.as_str(), p.value.as_str())
                } else {
                    (p.value.as_str(), other.as_str())
                };
                if matches!(action, SearchAction::Case) {
                    *case = !*case;
                    return;
                }
                if query.is_empty() {
                    self.hub.error = "请输入查找内容".into();
                    return;
                }
                if ed.doc.page().is_some()
                    && matches!(action, SearchAction::Previous | SearchAction::Next)
                {
                    if query.len() > 256 || query.contains(['\r', '\n']) {
                        self.hub.error = "分页查找支持不超过 256 字节的单行文本".into();
                        return;
                    }
                    let text = query.to_owned();
                    let case = *case;
                    self.close_hub();
                    self.search_log(text, case, matches!(action, SearchAction::Previous), cx);
                    return;
                }
                match action {
                    SearchAction::Replace | SearchAction::All => {
                        match ed.doc.replace_query(
                            query,
                            replacement,
                            matches!(action, SearchAction::All),
                            *case,
                        ) {
                            Ok(0) => self.hub.error = "未找到匹配项".into(),
                            Ok(n) => self.status = format!("已替换 {n} 处"),
                            Err(e) => self.hub.error = e,
                        }
                    }
                    _ => {
                        if !ed
                            .doc
                            .search(query, matches!(action, SearchAction::Previous), *case)
                        {
                            self.hub.error = "未找到匹配项".into()
                        }
                    }
                }
            }
            _ => return,
        }
        ed.reveal(self.grid, &self.prefs);
    }
}
