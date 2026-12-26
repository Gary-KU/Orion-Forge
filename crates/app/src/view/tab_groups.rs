//! The strip projects tab indices onto cards. A grouped card restores a real
//! split tree, so the ordinary editor, PTY, IME and divider paths stay in use.
use super::*;
use crate::icons::icon;
mod model;
pub(crate) use model::Groups;
use model::{Kind, Place};

#[derive(Clone)]
pub(super) struct Drag {
    index: usize,
    child: bool,
    revision: u64,
    total: usize,
    size: usize,
    label: SharedString,
    theme: theme::Theme,
}

pub(super) struct Preview {
    tab: Drag,
    grip: Point<Pixels>,
}

impl Preview {
    pub(super) fn start(
        tab: &Drag,
        grip: Point<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|_| Self {
            tab: tab.clone(),
            grip,
        })
    }
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.tab.theme.palette();
        // Offset the preview below the pointer, including when the drag
        // began at the far right of a full-width child pane title.
        div()
            .pt((self.grip.y + px(24.)).max(px(0.)))
            .pl((self.grip.x - px(18.)).max(px(0.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .px(px(10.))
                    .h(px(30.))
                    .rounded(px(R_SM))
                    .bg(rgb(p.elevated))
                    .border_1()
                    .border_color(rgba(p.edge))
                    .text_size(px(12.))
                    .text_color(rgb(p.primary))
                    .child(icon(
                        if self.tab.size > 1 { "split" } else { "grip" },
                        crate::icons::IconSize::Small,
                        p.secondary,
                    ))
                    .child(self.tab.label.clone()),
            )
    }
}

impl Workspace {
    // Invoked from tab selection, including the switcher and the session list.
    pub(crate) fn pick_group(&mut self, index: usize) -> bool {
        let groups = &mut self.paint.tab_names.groups;
        let was_group = groups.group(self.active).is_some();
        if !was_group && groups.group(index).is_none() {
            return false;
        }
        groups.remember(self.active, self.split.as_ref());
        groups.focus(index);
        if let Some(tree) = groups.group(index) {
            if self.split.as_ref() != Some(tree) {
                self.split = Some(tree.clone());
                self.layout.maximized = false;
            }
            return true;
        }
        // A close remaps indices before select(). Do not destroy the reduced
        // split when the old index now happens to name a different group.
        if self
            .split
            .as_ref()
            .is_some_and(|t| t.contains(self.active) && !t.contains(index))
        {
            self.split = None;
            self.layout.maximized = false;
        }
        true
    }

    /// Merge a newly opened `ft` code tab into `shell`'s group so code files
    /// opened from a terminal always stay grouped with that terminal.
    pub(crate) fn group_with_terminal(&mut self, shell: usize, code: usize) {
        if shell == code || shell >= self.tabs.len() || code >= self.tabs.len() {
            return;
        }
        let total = self.tabs.len();
        let tabs = &self.tabs;
        let kind_of = |i: usize| match &tabs[i].content {
            Content::Code(_) => Kind::Editor,
            Content::Shell(sh) if sh.term.serial_log().is_some() => Kind::Serial,
            Content::Shell(sh) if sh.desk.is_some() => Kind::Ssh,
            _ => Kind::Other,
        };
        let groups = &mut self.paint.tab_names.groups;
        groups.remember(self.active, self.split.as_ref());
        groups.sync(total);
        if groups.slot(shell) == groups.slot(code) && groups.group(shell).is_some() {
            groups.focus(code);
            self.split = groups.group(code).cloned();
            self.layout.maximized = false;
            return;
        }
        // If shell's group is already at the 4-pane cap, detach its oldest code
        // pane as a standalone tab so the newly requested file joins the group.
        if let Some(tree) = groups.group(shell)
            && tree.leaves().iter().flatten().count() >= 4
            && let Some(evict) =
                tree.leaves().into_iter().flatten().find(|&i| {
                    i != shell && i != code && matches!(tabs[i].content, Content::Code(_))
                })
        {
            let _ = groups.arrange(evict, true, None, Place::After, total, kind_of);
        }
        if let Ok(Some(focus)) =
            groups.arrange(code, false, Some(shell), Place::Merge, total, kind_of)
        {
            self.layout.split_zoom_manual = [false, false];
            self.split = self.paint.tab_names.groups.group(focus).cloned();
            self.layout.maximized = false;
        }
    }

    pub(super) fn tab_drag(&self, index: usize, child: bool) -> Drag {
        let groups = &self.paint.tab_names.groups;
        let size = if child {
            1
        } else {
            groups
                .group(index)
                .map_or(1, |t| t.leaves().iter().flatten().count())
        };
        Drag {
            index,
            child,
            revision: groups.revision,
            total: self.tabs.len(),
            size,
            label: self.paint.tab_names.side[index].clone(),
            theme: self.theme,
        }
    }

    fn drop_tab(
        &mut self,
        drag: &Drag,
        target: Option<usize>,
        place: Place,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_some()
            || self.picker.is_some()
            || self.hub_open()
            || drag.revision != self.paint.tab_names.groups.revision
            || drag.total != self.tabs.len()
        {
            return;
        }
        let groups = &mut self.paint.tab_names.groups;
        groups.remember(self.active, self.split.as_ref());
        let tabs = &self.tabs;
        let result =
            groups.arrange(
                drag.index,
                drag.child,
                target,
                place,
                tabs.len(),
                |i| match &tabs[i].content {
                    Content::Code(_) => Kind::Editor,
                    Content::Shell(sh) if sh.term.serial_log().is_some() => Kind::Serial,
                    Content::Shell(sh) if sh.desk.is_some() => Kind::Ssh,
                    _ => Kind::Other,
                },
            );
        match result {
            Ok(Some(_)) if !drag.child && (target.is_none() || place != Place::Merge) => {
                // Reordering cannot change an existing split, zoom or ft pairing.
                w.focus(&self.focus);
            }
            Ok(Some(focus)) => {
                self.forget_ft_pair();
                self.layout.split_zoom_manual = [false, false];
                self.split = self.paint.tab_names.groups.group(focus).cloned();
                self.layout.maximized = false;
                self.select(focus);
                w.focus(&self.focus);
            }
            Ok(None) => return,
            Err(message) => self.status = message.into(),
        }
        cx.notify();
    }

    pub(super) fn draggable_tab(
        &self,
        tab: Stateful<Div>,
        index: usize,
        left: f32,
        width: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.theme.palette();
        let drag = self.tab_drag(index, false);
        let size = drag.size;
        let members = self
            .paint
            .tab_names
            .groups
            .group(index)
            .map(tiles::Tree::leaves);
        let zone = move |w: &Window| Place::at(f32::from(w.mouse_position().x) - left, width);
        tab.on_drag(drag, Preview::start)
            .drag_over::<Drag>(move |d, info, w, _| {
                if !info.child && info.index == index {
                    return d;
                }
                let own = info.child && members.is_some_and(|ids| ids.contains(&Some(info.index)));
                match zone(w) {
                    Place::Before => d.border_l_2().border_color(rgb(p.accent)),
                    Place::After => d.border_r_2().border_color(rgb(p.accent)),
                    Place::Merge if own => d.border_r_2().border_color(rgb(p.accent)),
                    Place::Merge if size + info.size > 4 => d.border_1().border_color(rgb(p.error)),
                    Place::Merge => d
                        .bg(rgba((p.accent << 8) | 0x40))
                        .border_1()
                        .border_color(rgb(p.accent)),
                }
            })
            .on_drop(cx.listener(move |s, info: &Drag, w, cx| {
                s.drop_tab(info, Some(index), zone(w), w, cx);
            }))
    }

    pub(super) fn tab_tail(
        &self,
        tabs: Stateful<Div>,
        tab: f32,
        offset: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let origin = self.rail_width() + 6. - offset;
        tabs.on_drop(cx.listener(move |s, info: &Drag, w, cx| {
            // Include the 4px gaps in the nearest reorder target. Only the
            // unused tail of the strip appends to the end.
            let x = (f32::from(w.mouse_position().x) - origin).max(0.);
            let slot = (x / tab) as usize;
            let groups = &s.paint.tab_names.groups;
            let target = (slot < groups.count(s.tabs.len())).then(|| groups.at(slot));
            let place = if x % tab < tab * 0.5 {
                Place::Before
            } else {
                Place::After
            };
            s.drop_tab(info, target, place, w, cx);
        }))
    }
}
