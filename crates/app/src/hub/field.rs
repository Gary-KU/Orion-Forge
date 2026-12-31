//! A single-line editor for SSH names, destinations and list filters.
//! The prompt stores only committed text. Caret offsets are UTF-8 byte indices.
use super::*;
use std::cell::RefCell;
use unicode_segmentation::UnicodeSegmentation;

const LIMIT: usize = 1024;
const LINE: f32 = fonts::FIELD_LINE;

/// Non-modal session search. It owns a distinct caret so a prompt can safely
/// cover the drawer without exposing prompt text to the session filter.
#[derive(Default)]
pub(super) struct Drawer {
    pub(super) value: String,
    terms: Vec<String>,
    selected: bool,
    focused: bool,
    caret: usize,
}

impl Drawer {
    pub(super) fn active(&self) -> bool {
        !self.terms.is_empty()
    }

    pub(super) fn matches(&self, fields: &[&str]) -> bool {
        self.terms.iter().all(|term| {
            fields
                .iter()
                .any(|field| field.to_lowercase().contains(term))
        })
    }

    pub(super) fn update_terms(&mut self) {
        self.terms = self
            .value
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
    }
}

fn floor(value: &str, offset: usize) -> usize {
    if offset >= value.len() {
        return value.len();
    }
    value
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .take_while(|&i| i <= offset)
        .last()
        .unwrap_or(0)
}

fn next(value: &str, offset: usize) -> usize {
    value
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .find(|&i| i > offset)
        .unwrap_or(value.len())
}

pub(crate) fn edit(value: &mut String, caret: &mut usize, selected: &mut bool, key: &str) {
    let at = floor(value, *caret);
    let left = floor(value, at.saturating_sub(1));
    let right = next(value, at);
    *caret = match key {
        "home" => 0,
        "end" => value.len(),
        "left" => {
            if *selected {
                0
            } else {
                left
            }
        }
        "right" => {
            if *selected {
                value.len()
            } else {
                right
            }
        }
        "backspace" | "delete" if *selected => {
            value.clear();
            0
        }
        "backspace" => {
            value.replace_range(left..at, "");
            floor(value, left)
        }
        "delete" => {
            value.replace_range(at..right, "");
            floor(value, at)
        }
        _ => return,
    };
    *selected = false;
}

pub(crate) fn insert(
    value: &mut String,
    caret: &mut usize,
    selected: &mut bool,
    text: &str,
) -> Result<(), &'static str> {
    if text.is_empty() {
        return Ok(());
    }
    let kept = if *selected { 0 } else { value.len() };
    if text.len() > LIMIT.saturating_sub(kept) {
        return Err("输入过长，最多 1024 字节");
    }
    if text.chars().any(|c| {
        c.is_control()
            || matches!(c,
        '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }) {
        return Err("请输入单行文本，不能含控制字符");
    }
    if *selected {
        value.clear();
    }
    let at = floor(value, *caret);
    value.insert_str(at, text);
    *selected = false;
    // The new text and the old suffix can form a single grapheme.
    *caret = next(value, at + text.len() - 1);
    Ok(())
}

fn menu_page(
    index: usize,
    count: usize,
    page: usize,
    down: bool,
    enabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    // Clamp at the edge while skipping disabled entries, unlike cyclic arrows.
    let last = count.checked_sub(1)?;
    let index = index.min(last);
    if down {
        let target = index.saturating_add(page).min(last);
        (target..count)
            .find(|&i| enabled(i))
            .or_else(|| (index..target).rev().find(|&i| enabled(i)))
    } else {
        let target = index.saturating_sub(page);
        (0..=target)
            .rev()
            .find(|&i| enabled(i))
            .or_else(|| (target + 1..=index).find(|&i| enabled(i)))
    }
}

fn menu_step(
    index: usize,
    count: usize,
    down: bool,
    enabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    (1..=count)
        .map(|n| (index.min(count - 1) + if down { n } else { count - n }) % count)
        .find(|&i| enabled(i))
}

impl Hub {
    pub(crate) fn active_drawer_query(&self) -> Option<&str> {
        self.drawer.active().then_some(&self.drawer.value)
    }
}

impl Workspace {
    pub(crate) fn drawer_focused(&self) -> bool {
        self.hub.drawer.focused
            && self.panels.section == Section::Sessions
            && !self.panels.sidebar_hidden
            && self.prompt.is_none()
            && self.picker.is_none()
            && self.welcome.is_none()
    }

    pub(crate) fn drawer_query(&self) -> Option<&str> {
        self.hub.active_drawer_query()
    }

    pub(crate) fn drawer_matches(&self, fields: &[&str]) -> bool {
        self.hub.drawer.matches(fields)
    }

    pub(crate) fn focus_drawer_filter(&mut self) {
        if self.prompt.is_none() && self.picker.is_none() && self.welcome.is_none() {
            self.interaction.marked.clear();
            self.hub.drawer.focused = true;
            self.hub.drawer.caret = self.hub.drawer.value.len();
        }
    }

    pub(crate) fn blur_drawer_filter(&mut self) {
        if self.drawer_focused() {
            self.interaction.marked.clear();
        }
        self.hub.drawer.focused = false;
        self.hub.drawer.selected = false;
    }

    fn update_drawer_query(&mut self) {
        self.hub.drawer.update_terms();
        self.hub.refresh_groups(None);
        self.paint.motion.filter_list(self.hub.drawer.active());
    }

    fn clear_drawer_query(&mut self) {
        let d = &mut self.hub.drawer;
        d.value.clear();
        d.selected = false;
        d.caret = 0;
        self.update_drawer_query();
    }

    pub(crate) fn drawer_insert(&mut self, text: &str) {
        let d = &mut self.hub.drawer;
        if let Err(err) = insert(&mut d.value, &mut d.caret, &mut d.selected, text) {
            self.status = err.into();
        } else {
            self.update_drawer_query();
        }
    }

    pub(crate) fn drawer_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if !self.interaction.marked.is_empty() {
            if k == "escape" && !m.modified() {
                self.interaction.marked.clear();
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        let accel = (m.control || m.platform) && !m.alt;
        let d = &mut self.hub.drawer;
        match k {
            "escape" if !event.is_held => {
                if d.value.is_empty() {
                    self.toggle_sidebar(cx);
                } else {
                    self.clear_drawer_query();
                }
            }
            "b" if accel && m.shift && !event.is_held => self.toggle_sidebar(cx),
            // Never run a command or auto-connect an SSH match on Enter.
            "enter" => {}
            "down" | "tab" if !m.shift => self.focus_panel_results(cx),
            "tab" => self.focus_region(crate::focus::Region::Left, cx),
            "a" if accel => {
                d.selected = !d.value.is_empty();
                d.caret = d.value.len();
            }
            "c" | "x" if accel => {
                if d.selected {
                    cx.write_to_clipboard(ClipboardItem::new_string(d.value.clone()));
                    if k == "x" {
                        self.clear_drawer_query();
                    }
                }
            }
            "v" if accel => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.drawer_insert(&text);
                }
            }
            "home" | "end" | "left" | "right" | "backspace" | "delete" => {
                edit(&mut d.value, &mut d.caret, &mut d.selected, k);
                if matches!(k, "backspace" | "delete") {
                    self.update_drawer_query();
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn hub_insert(&mut self, text: &str) {
        if matches!(self.hub.page, Page::History(_)) {
            self.hub.menu_index = 0;
        }
        let normalized;
        let text = if matches!(self.hub.page, Page::Commands) {
            if self.hub.shortcuts.blocked() {
                return;
            }
            self.hub.shortcuts.index = 0;
            self.hub.shortcuts.scroll.scroll_to_item(0);
            normalized = text.replace("\r\n", "\n").replace(['\r', '\n'], "↵");
            &normalized
        } else {
            text
        };
        if self.hub.busy
            || matches!(self.hub.page, Page::Guide | Page::Confirm(_))
            || matches!(&self.hub.page, Page::Menu { kind, .. } if !matches!(kind, Menu::Bar(_))
            )
        {
            return;
        }
        let Some(Prompt {
            mode: Mode::Hub,
            value,
        }) = self.prompt.as_mut()
        else {
            return;
        };
        self.hub.error = insert(value, &mut self.hub.caret, &mut self.hub.selected, text)
            .err()
            .unwrap_or_default()
            .to_owned();
        self.reset_menu_selection();
    }

    fn directory_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let m = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let hidden = matches!(self.hub.page, Page::Hidden);
        if self.hub.busy || m.alt || m.platform || (m.shift && key != "tab") {
            return false;
        }
        let op = match (key, m.control) {
            ("tab", true) => Op::Directory(!hidden),
            ("n", true) => Op::Edit(None),
            ("f5", false) => Op::Reload,
            ("tab" | "up" | "down", false) => {
                let rows: Vec<_> = self.directory_rows(hidden).map(|(_, h)| h).collect();
                let n = rows.len();
                if n > 0 {
                    let current = rows
                        .iter()
                        .position(|h| Some(&h.id) == self.hub.directory_id.as_ref());
                    let i = if key == "up" || m.shift {
                        current.unwrap_or(n).checked_sub(1).unwrap_or(n - 1)
                    } else {
                        current.map_or(0, |i| (i + 1) % n)
                    };
                    self.hub.directory_id = Some(rows[i].id.clone());
                    self.hub.directory_scroll.scroll_to_item(i);
                }
                return true;
            }
            ("enter" | "f2", false) | ("delete", true) => {
                let Some((_, h)) = self
                    .directory_rows(hidden)
                    .find(|(_, h)| Some(&h.id) == self.hub.directory_id.as_ref())
                else {
                    return true;
                };
                match (hidden, key) {
                    (true, "enter") => Op::Restore(h.id.clone()),
                    (true, _) => return true,
                    (false, "delete") => Op::Remove(h.clone()),
                    _ => Op::Edit(Some(h.clone())),
                }
            }
            _ => return false,
        };
        if !event.is_held {
            self.hub_action(op, cx);
        }
        true
    }

    pub(crate) fn hub_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if !self.interaction.marked.is_empty() {
            // Let the input method confirm or dismiss its candidate first.
            // No workspace or terminal actions may run during composition.
            return;
        }
        if matches!(self.hub.page, Page::Hosts | Page::Hidden) && self.directory_key(event, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(self.hub.page, Page::History(_)) && self.history_key(event, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(self.hub.page, Page::Commands) && self.command_key(event, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(self.hub.page, Page::Guide) {
            if matches!(key, "escape" | "f1") && !event.is_held {
                self.close_hub();
                cx.notify();
            } else if key == "enter"
                && !event.is_held
                && m.control
                && !m.shift
                && !m.alt
                && !m.platform
            {
                self.ft_guide_action(cx);
            } else if !m.modified() {
                let scroll = &self.hub.guide_scroll;
                let mut offset = scroll.offset();
                let page = scroll.bounds().size.height;
                offset.y = match key {
                    "up" => offset.y + px(36.),
                    "down" => offset.y - px(36.),
                    "pageup" => offset.y + page,
                    "pagedown" => offset.y - page,
                    "home" => px(0.),
                    "end" => -scroll.max_offset().height,
                    _ => offset.y,
                };
                scroll.set_offset(offset);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if let Page::Query { replace, .. } = &mut self.hub.page
            && !self.hub.busy
            && !event.is_held
            && !m.platform
            && m.control
            && matches!(
                self.keys
                    .resolve(key, m.shift, m.alt, crate::bindings::KeyContext::Editor),
                crate::bindings::Resolution::Command(crate::bindings::CommandId::Replace)
            )
        {
            *replace = true;
            self.hub_action(Op::Field(true), cx);
            self.hub.selected = self.prompt.as_ref().is_some_and(|p| !p.value.is_empty());
            self.hub.error.clear();
        } else if matches!(self.hub.page, Page::Query { .. })
            && !self.hub.busy
            && !m.platform
            && !m.alt
            && !m.control
            && key == "f3"
        {
            self.hub_action(
                Op::Search(if m.shift {
                    SearchAction::Previous
                } else {
                    SearchAction::Next
                }),
                cx,
            );
        } else if let Page::Query { replace, .. } = &self.hub.page
            && !event.is_held
            && !m.platform
            && !m.shift
            && !self.hub.busy
            && let Some(action) = match (key, m.alt, m.control) {
                ("c", true, false) => Some(SearchAction::Case),
                ("enter", false, true) if *replace => Some(SearchAction::Replace),
                ("enter", true, true) if *replace => Some(SearchAction::All),
                _ => None,
            }
        {
            self.hub_action(Op::Search(action), cx);
        } else if key == "escape" {
            self.hub_action(Op::Cancel, cx);
        } else if matches!(self.hub.page, Page::Confirm(_)) {
            if key == "enter"
                && !event.is_held
                && m.control
                && !m.shift
                && !m.alt
                && !m.platform
                && !self.hub.busy
            {
                self.accept_hub(cx);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        } else if key == "enter" {
            if m.shift && matches!(self.hub.page, Page::Query { .. }) {
                self.hub_action(Op::Search(SearchAction::Previous), cx);
            } else if !event.is_held && !m.control && !m.alt && !m.platform && !m.shift {
                self.accept_hub(cx);
            }
        } else if let Page::Menu { kind, .. } = &self.hub.page
            && (!matches!(kind, Menu::Bar(_))
                || matches!(key, "up" | "down" | "tab" | "pageup" | "pagedown")
                || (matches!(key, "left" | "right" | "home" | "end")
                    && self.prompt.as_ref().is_none_or(|p| p.value.is_empty())))
        {
            if matches!(
                key,
                "up" | "down" | "tab" | "home" | "end" | "pageup" | "pagedown"
            ) && !m.control
                && !m.alt
                && !m.platform
            {
                let items = self.menu_items(kind);
                let forward = matches!(key, "down" | "home") || (key == "tab" && !m.shift);
                let start = match key {
                    "home" => items.len().saturating_sub(1),
                    "end" => 0,
                    _ => self.hub.menu_index,
                };
                let next = if matches!(key, "pageup" | "pagedown") {
                    let h = f32::from(self.hub.menu_scroll.bounds().size.height);
                    let page = ((h / menu::MENU_ROW) as usize).saturating_sub(1).max(1);
                    menu_page(start, items.len(), page, key == "pagedown", |i| {
                        items[i].enabled
                    })
                } else {
                    menu_step(start, items.len(), forward, |i| items[i].enabled)
                };
                if let Some(i) = next {
                    self.hub.menu_index = i;
                    // Separators are list children too, while the heading stays pinned.
                    self.hub
                        .menu_scroll
                        .scroll_to_item(menu::scroll_row(&items, i));
                }
            } else if let Menu::Bar(index) = kind
                && matches!(key, "left" | "right")
                && !m.modified()
                && let Page::Menu { at, .. } = &self.hub.page
            {
                let n = menu::HEADINGS.len();
                let next = (*index + if key == "left" { n - 1 } else { 1 }) % n;
                self.open_menu(Menu::Bar(next), *at, cx);
            }
        } else if self.hub.busy {
            cx.stop_propagation();
            return;
        } else if key == "tab" {
            if let Page::Edit { address, .. }
            | Page::Query {
                address,
                replace: true,
                ..
            } = &self.hub.page
            {
                self.hub_action(Op::Field(!*address), cx);
                self.hub.error.clear();
            }
        } else if let Some(Prompt {
            mode: Mode::Hub,
            value,
        }) = self.prompt.as_mut()
        {
            let accel = (m.control || m.platform) && !m.alt;
            match key {
                "a" if accel => {
                    self.hub.selected = !value.is_empty();
                    self.hub.caret = value.len();
                }
                "c" | "x" if accel => {
                    if self.hub.selected {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                        if key == "x" {
                            value.clear();
                            self.hub.selected = false;
                            self.hub.caret = 0;
                            self.hub.error.clear();
                            self.reset_menu_selection();
                        }
                    }
                }
                "v" if accel => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.hub_insert(&text);
                    }
                }
                "home" | "end" | "left" | "right" | "backspace" | "delete" => {
                    edit(value, &mut self.hub.caret, &mut self.hub.selected, key);
                    self.hub.error.clear();
                    if matches!(key, "backspace" | "delete") {
                        self.reset_menu_selection();
                    }
                }
                // Printable text arrives only through the GPUI input handler.
                _ => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn hub_field(&self, hint: &'static str, cx: &Context<Self>) -> Div {
        self.line_field(hint, false, cx)
    }

    pub(crate) fn drawer_filter(&self, cx: &Context<Self>) -> Div {
        let skin = self.theme.palette();
        let focused = self.drawer_focused();
        let value = &self.hub.drawer.value;
        let hint = "筛选会话或主机";
        let field = if focused {
            self.line_field(hint, true, cx)
        } else {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .font_family(fonts::mono())
                .text_size(px(fonts::FIELD_SIZE))
                .text_color(rgb(if value.is_empty() {
                    skin.secondary
                } else {
                    skin.primary
                }))
                .child(if value.is_empty() {
                    hint.into()
                } else {
                    value.clone()
                })
        };
        div()
            .flex_none()
            .mx(px(8.))
            .mb(px(4.))
            .h(px(36.))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(9.))
            .rounded(px(crate::view::R_SM))
            .border_1()
            .border_color(if focused {
                rgb(skin.accent)
            } else {
                rgba(skin.edge)
            })
            .cursor_text()
            .bg(rgb(if focused { skin.active } else { skin.elevated }))
            .child(crate::icons::icon(
                "search",
                crate::icons::IconSize::Control,
                if focused { skin.accent } else { skin.secondary },
            ))
            .child(field)
            .when(value.is_empty(), |d| d.pr(px(8.)))
            .when(!value.is_empty(), |d| {
                d.child(
                    div()
                        .id("clear-session-filter")
                        .flex()
                        .flex_none()
                        .size(px(32.))
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::view::R_SM))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(skin.hover)))
                        .child(crate::icons::icon(
                            "close",
                            crate::icons::IconSize::Control,
                            skin.secondary,
                        ))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|s, _, w, cx| {
                                if s.prompt.is_none() && s.picker.is_none() {
                                    w.focus(&s.focus);
                                    s.clear_drawer_query();
                                    s.focus_drawer_filter();
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            }),
                        ),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    w.focus(&s.focus);
                    s.focus_drawer_filter();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .when(focused, |d| {
                d.on_mouse_down_out(cx.listener(|s, _, _, cx| {
                    s.blur_drawer_filter();
                    cx.notify();
                }))
            })
    }

    fn line_field(&self, hint: &'static str, drawer: bool, cx: &Context<Self>) -> Div {
        let skin = self.theme.palette();
        let entity = cx.entity();
        let focus = self.focus.clone();
        let (value, selected, caret) = if drawer {
            let d = &self.hub.drawer;
            (d.value.as_str(), d.selected, d.caret)
        } else if let Some(Prompt {
            mode: Mode::Connect(form),
            value,
        }) = &self.prompt
        {
            (value.as_str(), form.selected, form.caret)
        } else {
            (
                self.prompt.as_ref().map_or("", |p| p.value.as_str()),
                self.hub.selected,
                self.hub.caret,
            )
        };
        let empty = value.is_empty() && self.interaction.marked.is_empty();
        let selected = selected && !value.is_empty();
        let caret = floor(value, caret);
        let start = if selected && !self.interaction.marked.is_empty() {
            0
        } else {
            caret
        };
        let end = start + self.interaction.marked.len();
        let text = if empty {
            hint.to_owned()
        } else if selected && !self.interaction.marked.is_empty() {
            self.interaction.marked.clone()
        } else {
            format!(
                "{}{}{}",
                &value[..caret],
                self.interaction.marked,
                &value[caret..]
            )
        };
        // Match hit testing to the exact glyph advances and horizontal scroll
        // used by this paint. No second shaping pass or global geometry state.
        let hit = Rc::new(RefCell::new(None));
        let painted = hit.clone();
        let field = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let run = TextRun {
                    len: text.len(),
                    font: font(fonts::mono()),
                    color: rgb(if empty { skin.secondary } else { skin.primary }).into(),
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
                let advance = line.x_for_index(end);
                let inset = (advance + px(3.) - bounds.size.width).max(px(0.));
                let x = bounds.left() - inset;
                let y = bounds.top();
                let cursor =
                    Bounds::new(point(x + advance, y + px(1.)), size(px(1.5), px(LINE - 2.)));
                if selected && start == end {
                    window.paint_quad(fill(
                        Bounds::new(point(x, y), size(line.width, px(LINE))),
                        rgba(skin.soft),
                    ));
                }
                if end > start {
                    let at = line.x_for_index(start);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(x + at, y + px(LINE - 1.)),
                            size((advance - at).max(px(1.)), px(1.)),
                        ),
                        rgb(skin.accent),
                    ));
                }
                let _ = line.paint(
                    point(x + if empty { px(4.) } else { px(0.) }, y),
                    px(LINE),
                    window,
                    cx,
                );
                window.paint_quad(fill(cursor, rgb(skin.accent)));
                entity.update(cx, |s, _| s.interaction.ime = cursor);
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                *painted.borrow_mut() = Some((x, line));
            },
        )
        .w_full()
        .h(px(LINE));
        div()
            .flex()
            .items_center()
            .when(drawer, |d| d.flex_1().min_w_0().h_full())
            .when(!drawer && self.session_open(), |d| {
                d.flex_1().min_w_0().h_full()
            })
            .when(!drawer && !self.session_open(), |d| {
                d.bg(rgb(skin.canvas))
                    .border_1()
                    .border_color(rgb(skin.accent))
                    .rounded(px(6.))
                    .map(|d| {
                        if matches!(
                            self.hub.page,
                            Page::Menu {
                                kind: Menu::Bar(_),
                                ..
                            }
                        ) {
                            d.h(px(30.)).px(px(8.))
                        } else if matches!(self.hub.page, Page::Query { .. } | Page::Goto) {
                            d.h(px(28.)).px(px(8.))
                        } else {
                            // Match the resting sibling field (34px) so Tab
                            // between inputs never makes the row jump.
                            d.h(px(34.)).px(px(12.))
                        }
                    })
            })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    w.focus(&s.focus);
                    cx.stop_propagation();
                    if !s.interaction.marked.is_empty() || (!drawer && s.hub.busy) {
                        return;
                    }
                    if drawer {
                        if let Some((x, line)) = hit.borrow().as_ref() {
                            let d = &mut s.hub.drawer;
                            d.selected = e.click_count > 1 && !d.value.is_empty();
                            d.caret = if d.selected {
                                d.value.len()
                            } else {
                                floor(&d.value, line.closest_index_for_x(e.position.x - *x))
                            };
                            cx.notify();
                        }
                        return;
                    }
                    if let Some(Prompt {
                        mode: Mode::Connect(form),
                        value,
                    }) = &mut s.prompt
                    {
                        if let Some((x, line)) = hit.borrow().as_ref() {
                            form.selected = e.click_count > 1 && !value.is_empty();
                            form.caret = if form.selected {
                                value.len()
                            } else {
                                floor(value, line.closest_index_for_x(e.position.x - *x))
                            };
                            cx.notify();
                        }
                        return;
                    }
                    let Some(Prompt {
                        mode: Mode::Hub,
                        value,
                    }) = s.prompt.as_ref()
                    else {
                        return;
                    };
                    if let Some((x, line)) = hit.borrow().as_ref() {
                        s.hub.selected = e.click_count > 1 && !value.is_empty();
                        s.hub.caret = if s.hub.selected {
                            value.len()
                        } else {
                            floor(value, line.closest_index_for_x(e.position.x - *x))
                        };
                        cx.notify();
                    }
                }),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().child(field))
    }
}

#[cfg(test)]
mod tests {
    use super::{LIMIT, edit, insert, menu_step};

    #[test]
    fn editing_preserves_graphemes_and_fixes_misaligned_offsets() {
        let mut value = String::from("a界e\u{301}👩‍💻!");
        let mut caret = 2;
        let mut selected = false;
        edit(&mut value, &mut caret, &mut selected, "right");
        assert_eq!(&value[..caret], "a界");
        edit(&mut value, &mut caret, &mut selected, "delete");
        assert_eq!(value, "a界👩‍💻!");
        edit(&mut value, &mut caret, &mut selected, "right");
        edit(&mut value, &mut caret, &mut selected, "backspace");
        assert_eq!(value, "a界!");
        insert(&mut value, &mut caret, &mut selected, "名称").unwrap();
        assert_eq!(value, "a界名称!");
        assert_eq!(&value[..caret], "a界名称");
        edit(&mut value, &mut caret, &mut selected, "home");
        edit(&mut value, &mut caret, &mut selected, "backspace");
        assert_eq!(caret, 0);
        edit(&mut value, &mut caret, &mut selected, "end");
        assert_eq!(caret, value.len());
    }

    #[test]
    fn bad_paste_preserves_selection_until_valid_replacement() {
        let mut value = String::from("build");
        let mut caret = value.len();
        let mut selected = true;
        for text in [
            "host\nrun",
            "host\tname",
            "x\u{202e}y",
            &"x".repeat(LIMIT + 1),
        ] {
            assert!(insert(&mut value, &mut caret, &mut selected, text).is_err());
            assert_eq!(value, "build");
            assert!(selected);
        }
        insert(&mut value, &mut caret, &mut selected, "user@host").unwrap();
        assert_eq!(value, "user@host");
        assert_eq!(caret, value.len());
        assert!(!selected);
    }

    #[test]
    fn menu_pages_clamp_and_skip_disabled_items() {
        use super::menu_page;
        assert_eq!(menu_page(0, 0, 8, true, |_| true), None);
        assert_eq!(menu_page(1, 10, 4, true, |i| i != 5), Some(6));
        assert_eq!(menu_page(9, 10, 4, true, |_| true), Some(9));
        assert_eq!(menu_page(6, 10, 4, false, |i| i != 2), Some(1));
        assert_eq!(menu_page(4, 8, 5, true, |i| i < 6), Some(5));
        assert_eq!(menu_page(5, 8, 5, false, |i| i > 2), Some(3));
    }
    #[test]
    fn menu_wraps_and_never_selects_unavailable_commands() {
        assert_eq!(menu_step(0, 0, true, |_| true), None);
        assert_eq!(menu_step(1, 3, false, |_| false), None);
        assert_eq!(menu_step(0, 4, false, |i| i != 3), Some(2));
        assert_eq!(menu_step(2, 4, true, |i| i == 1), Some(1));
    }
}
