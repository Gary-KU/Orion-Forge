//! A sheet-local focus sequence built in GPUI prepaint order. No application
//! key bindings, polling or work in editor / terminal frames.
use super::*;
use std::cell::{Cell, RefCell};

type Action = Rc<dyn Fn(&mut Workspace, &mut Context<Workspace>)>;
struct Control {
    id: ElementId,
    bounds: Bounds<Pixels>,
    footer: bool,
    run: Action,
}

#[derive(Default)]
pub(crate) struct Controls {
    items: Rc<RefCell<Vec<Control>>>,
    current: RefCell<Option<ElementId>>,
    tools: Cell<bool>,
    pub footer: Cell<bool>,
    pub scroll: ScrollHandle,
}

impl Controls {
    pub fn begin(&self, tools: bool) {
        if self.tools.replace(tools) != tools {
            self.reset();
        }
        self.footer.set(false);
        self.items.borrow_mut().clear();
    }
    pub fn focused(&self) -> bool {
        self.current.borrow().is_some()
    }
    pub fn blur(&self) {
        self.current.take();
    }
    pub fn reset(&self) {
        self.blur();
        self.items.borrow_mut().clear();
        self.scroll.set_offset(point(px(0.), px(0.)));
    }
}

pub(crate) trait SettingClick {
    fn setting_click(
        self,
        owner: &Workspace,
        cx: &Context<Workspace>,
        run: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static,
    ) -> Self;
}
impl SettingClick for Stateful<Div> {
    fn setting_click(
        self,
        owner: &Workspace,
        cx: &Context<Workspace>,
        run: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static,
    ) -> Self {
        let controls = &owner.appearance.controls;
        let action: Action = Rc::new(run);
        let button = self.on_click(cx.listener({
            let action = action.clone();
            move |s, _, window, cx| {
                window.focus(&s.focus);
                s.appearance.controls.blur();
                action(s, cx);
            }
        }));
        let Some(id) = gpui::Element::id(&button) else {
            return button;
        };
        let items = controls.items.clone();
        let footer = controls.footer.get();
        let focused = controls.current.borrow().as_ref() == Some(&id);
        button
            .child(
                canvas(
                    move |bounds, _, _| {
                        items.borrow_mut().push(Control {
                            id,
                            bounds,
                            footer,
                            run: action,
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .when(focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(crate::view::R_SM))
                        .border_2()
                        .border_color(rgb(owner.theme.palette().accent)),
                )
            })
    }
}

fn next_control(current: Option<usize>, count: usize, back: bool) -> Option<usize> {
    if back {
        current.unwrap_or(count).checked_sub(1)
    } else {
        Some(current.map_or(0, |i| i + 1)).filter(|&i| i < count)
    }
}

impl Workspace {
    pub(crate) fn settings_navigation(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = event.keystroke.modifiers;
        let k = event.keystroke.key.as_str();
        if m.control
            || m.alt
            || m.platform
            || (m.shift && k != "tab")
            || !self.interaction.marked.is_empty()
        {
            return false;
        }
        let a = &self.appearance;
        let controls = &a.controls;
        let tools = self.dev_tools_open();
        if controls.tools.get() != tools {
            return false;
        }
        let entering = a.search_focused && matches!(k, "enter" | "down");
        let step = k == "tab"
            || entering
            || (controls.focused() && matches!(k, "up" | "down" | "left" | "right"));
        let activate = controls.focused() && matches!(k, "space" | "enter");
        if !step && !activate {
            return false;
        }
        let items = controls.items.borrow();
        let current = items
            .iter()
            .position(|c| controls.current.borrow().as_ref() == Some(&c.id));
        if activate {
            let run = current.map(|i| items[i].run.clone());
            drop(items);
            if !event.is_held
                && let Some(run) = run
            {
                run(self, cx);
                if self.appearance.font_editor.is_some() || self.appearance.color_editor.is_some() {
                    self.appearance.controls.blur();
                }
            }
        } else {
            let backwards = m.shift || matches!(k, "up" | "left");
            let next = next_control(current, items.len(), backwards).or_else(|| {
                if tools {
                    next_control(None, items.len(), backwards)
                } else {
                    None
                }
            });
            if let Some(c) = next.map(|i| &items[i]) {
                controls.current.replace(Some(c.id.clone()));
                if !c.footer {
                    let handle = if tools {
                        &controls.scroll
                    } else if !a.search.trim().is_empty() {
                        &a.results_scroll
                    } else {
                        match a.page {
                            0 => &a.appearance_scroll,
                            8 => &a.motion_scroll,
                            _ => &controls.scroll,
                        }
                    };
                    let view = handle.bounds();
                    let mut offset = handle.offset();
                    let dy = if c.bounds.top() < view.top() {
                        view.top() - c.bounds.top()
                    } else {
                        (view.bottom() - c.bounds.bottom()).min(px(0.))
                    };
                    offset.y = (offset.y + dy).clamp(-handle.max_offset().height, px(0.));
                    handle.set_offset(offset);
                }
                drop(items);
                self.appearance.search_focused = false;
            } else {
                drop(items);
                controls.blur();
                if !tools && !(a.search.is_empty() && (a.page == 2 || a.log_editor)) {
                    self.focus_settings_search(cx);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::next_control;
    #[test]
    fn focus_returns_to_input_after_last_and_before_first() {
        assert_eq!(next_control(None, 0, true), None);
        assert_eq!(next_control(None, 0, false), None);
        assert_eq!(next_control(None, 3, true), Some(2));
        assert_eq!(next_control(Some(2), 3, false), None);
        assert_eq!(next_control(Some(0), 3, true), None);
        for i in 0..2 {
            assert_eq!(
                next_control(next_control(Some(i), 3, false), 3, true),
                Some(i)
            );
        }
    }
}
