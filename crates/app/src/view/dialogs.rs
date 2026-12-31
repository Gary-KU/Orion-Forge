//! Shared picker and single-field prompts. Protocol-specific forms live in session_dialog.
use super::*;

mod picker_row;
mod picker_view;
mod prompt_actions;
mod prompt_meta;
mod prompt_view;

impl Workspace {
    fn inline_entry_prompt(&self, p: &Prompt) -> bool {
        if self.panels.sidebar_hidden || self.panels.rail.folded_left {
            return false;
        }
        match &p.mode {
            Mode::NewRemoteEntry { host, .. } => {
                self.panels.section == Section::Remote
                    && self
                        .desk()
                        .is_some_and(|d| d.folder.is_some() && &d.host == host)
            }
            Mode::NewLocalEntry { .. } => {
                self.panels.section == Section::Project
                    && self.project.has_tree
                    && self.project.show_tree
            }
            _ => false,
        }
    }

    pub(crate) fn overlay(&self, room: f32, top: f32, panel: Div) -> Div {
        // Inline tree creation renders in the sidebar without blocking the terminal.
        // Also short-circuit here so composition.rs does not mount an occluding backdrop.
        if self.picker.is_none()
            && self
                .prompt
                .as_ref()
                .is_some_and(|p| self.inline_entry_prompt(p))
        {
            return div().absolute().w_0().h_0();
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px((top - self.paint.motion.overlay_y().round()).max(0.)))
            .pb(px(12.))
            .occlude()
            .bg(rgba(self.theme.palette().modal_scrim()))
            .child(panel.w(px(overlay_width(room))))
    }

    pub(crate) fn prompt_input(
        &self,
        p: &Prompt,
        hint: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let skin = self.theme.palette();
        let focus = self.focus.clone();
        let entity = cx.entity();
        let empty = p.value.is_empty() && self.interaction.marked.is_empty();
        let text = if empty {
            hint.to_owned()
        } else {
            format!("{}{}", p.value, self.interaction.marked)
        };
        let field = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let run = TextRun {
                    len: text.len(),
                    font: font(fonts::mono()),
                    color: rgb(if empty {
                        skin.secondary
                    } else {
                        skin.primary
                    })
                    .into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    text.into(),
                    px(fonts::FIELD_SIZE),
                    &[run],
                    None,
                );
                // Input is append-only. Keep the tail visible and anchor the OS
                // candidate window to the actual glyph advance, even in split view.
                let advance = if empty { px(0.) } else { line.width };
                let inset = (advance + px(2.) - bounds.size.width).max(px(0.));
                let x = bounds.left() - inset;
                let caret = Bounds::new(
                    point(x + advance, bounds.top() + px(1.)),
                    size(px(1.5), px(H - 2.)),
                );
                let origin = point(x, bounds.top());
                let _ = line.paint(origin, px(H), window, cx);
                window.paint_quad(fill(caret, rgb(skin.accent)));
                entity.update(cx, |s, _| s.interaction.ime = caret);
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            },
        )
        .w_full()
        .h(px(H));

        div()
            .flex()
            .items_center()
            .bg(rgb(skin.canvas))
            .border_1()
            .border_color(rgb(if p.field_error().is_some() {
                skin.error
            } else {
                skin.accent
            }))
            .rounded(px(R_SM))
            .h(px(40.))
            .px(px(12.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, _| w.focus(&s.focus)),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().child(field))
    }
}
