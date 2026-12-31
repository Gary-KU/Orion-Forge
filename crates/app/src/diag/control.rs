//! Controlled workspace actions for the opt-in local diagnostics channel.
//! Only reachable when `allow_control` is explicitly enabled by the user.
use super::*;
use crate::appearance::Choice;
use crate::bindings::{CommandId, Resolution};
use crate::focus::Route;

const MAX_SEND_TEXT_BYTES: usize = 4096;
const MAX_KEY_BYTES: usize = 32;
const MAX_PATH_BYTES: usize = 1024;

fn command_from_id(id: &str) -> Option<CommandId> {
    Some(match id {
        "new_terminal" => CommandId::NewTerminal,
        "open" => CommandId::Open,
        "open_remote" => CommandId::OpenRemote,
        "switch_peer" => CommandId::SwitchPeer,
        "switch_tab" => CommandId::SwitchTab,
        "sidebar" => CommandId::Sidebar,
        "theme" => CommandId::Theme,
        "search" => CommandId::Search,
        "close" => CommandId::Close,
        "save" => CommandId::Save,
        "save_copy" => CommandId::SaveCopy,
        "next_tab" => CommandId::NextTab,
        "settings" => CommandId::Settings,
        "goto" => CommandId::Goto,
        "replace" => CommandId::Replace,
        "comment" => CommandId::Comment,
        "fold" => CommandId::Fold,
        "unfold" => CommandId::Unfold,
        "fold_all" => CommandId::FoldAll,
        "unfold_all" => CommandId::UnfoldAll,
        "zoom_in" => CommandId::ZoomIn,
        "zoom_out" => CommandId::ZoomOut,
        "zoom_reset" => CommandId::ZoomReset,
        "minimap" => CommandId::Minimap,
        "timestamps" => CommandId::Timestamps,
        "next_error" => CommandId::NextDiagnostic,
        "prev_error" => CommandId::PrevDiagnostic,
        _ => return None,
    })
}

fn pref_choice(key: &str) -> Option<Choice> {
    Some(match key {
        "terminal_numbers" => Choice::TerminalNumbers,
        "terminal_timestamps" => Choice::TerminalTimestamps,
        "minimap" => Choice::Minimap,
        "code_folding" => Choice::CodeFolding,
        "indent_guides" => Choice::IndentGuides,
        "rainbow_brackets" => Choice::RainbowBrackets,
        "weather_feedback" => Choice::WeatherFeedback,
        "wrap" => Choice::Wrap,
        "crlf" => Choice::Crlf,
        "glass" => Choice::Glass,
        "dense" => Choice::Option(3),
        "ft_tab" => Choice::FtTab,
        "fast_save" => Choice::FastSave,
        "hide_sidebar" => Choice::SidebarVisible,
        _ => return None,
    })
}

fn validate_send_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("参数 text 不能为空".into());
    }
    if text.len() > MAX_SEND_TEXT_BYTES {
        return Err(format!("参数 text 超过 {MAX_SEND_TEXT_BYTES} 字节限制"));
    }
    if text.contains('\0') {
        return Err("参数 text 不能包含空字符".into());
    }
    if text.chars().any(char::is_control) {
        return Err("参数 text 不能包含控制字符".into());
    }
    Ok(())
}

fn parse_optional_page(params: &Value) -> Result<Option<usize>, String> {
    match params.get("page") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let page = value
                .as_u64()
                .ok_or_else(|| "参数 page 必须为整数".to_owned())?;
            if page > 8 {
                return Err(format!("参数 page 超出范围（0..=8）：{page}"));
            }
            Ok(Some(page as usize))
        }
    }
}

fn scalar_offset(
    chars: impl Iterator<Item = char>,
    origin: usize,
    cells: f32,
    tab: usize,
    word: bool,
) -> usize {
    let mut x = 0usize;
    let mut col = 0usize;
    for ch in chars {
        let width = crate::input::edit_width(ch, origin + x, tab);
        let threshold = if word {
            width as f32
        } else {
            width as f32 * 0.5
        };
        if width > 0 && cells < x as f32 + threshold {
            break;
        }
        x += width;
        col += 1;
    }
    col
}

fn editor_hit_pos(
    ed: &Editor,
    y: usize,
    x: f32,
    prefs: &appearance::Options,
    grid: (u16, u16),
    word: bool,
) -> (usize, usize) {
    let ty = ed.typography(prefs.ty);
    let cells = (x - crate::input::gutter(ty.numbers, grid.0) as f32).max(0.0);
    if prefs.wrap {
        let wrap = crate::wrapped::Wrap::new(grid, ty);
        if let Some(r) = wrap.visible(ed, y.saturating_add(1)).last() {
            return (
                r.line,
                r.start
                    + scalar_offset(
                        ed.doc
                            .line_chars_from(r.line, r.start)
                            .take(r.end.saturating_sub(r.start)),
                        r.column,
                        cells,
                        ty.tab_width,
                        word,
                    ),
            );
        }
    }
    let line_count = ed.doc.line_count();
    let last_line = line_count.saturating_sub(1);
    let row = if ed.folding.state.is_empty() {
        ed.top.saturating_add(y).min(last_line)
    } else {
        let mut cur = ed
            .folding
            .state
            .snap_forward(ed.top, line_count)
            .unwrap_or(last_line);
        for _ in 0..y {
            let Some(next) = ed.folding.state.next_visible(cur, line_count) else {
                break;
            };
            cur = next;
        }
        cur
    };
    (
        row,
        scalar_offset(
            ed.doc.line_chars(row),
            0,
            cells + ed.left as f32,
            ty.tab_width,
            word,
        ),
    )
}

impl Workspace {
    pub(crate) fn diag_control(
        &mut self,
        method: &str,
        params: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        match method {
            "select_tab" => self.diag_select_tab(params, cx),
            "open_settings" => self.diag_open_settings(params, cx),
            "close_settings" => {
                self.close_settings(cx);
                Ok(serde_json::json!({ "closed": !self.appearance_open() }))
            }
            "execute_command" => self.diag_execute_command(params, cx),
            "set_pref" => self.diag_set_pref(params, cx),
            "send_text" => self.diag_send_text(params, cx),
            "send_key" => self.diag_send_key(params, cx),
            "click" => self.diag_click(params, cx),
            "trigger_f12" => {
                if self.appearance_open() {
                    self.close_settings(cx);
                }
                self.welcome = None;
                self.act(Action::Definition, cx);
                Ok(serde_json::json!({
                    "triggered": true,
                    "active": self.active,
                }))
            }
            "toggle_follow" => self.diag_toggle_follow(cx),
            "set_remote_root" => self.diag_set_remote_root(params, cx),
            other => Err(format!("不支持的控制方法：{other}")),
        }
    }

    fn diag_select_tab(&mut self, params: &Value, cx: &mut Context<Self>) -> Result<Value, String> {
        let raw = params
            .get("index")
            .and_then(Value::as_u64)
            .ok_or_else(|| "缺少整数参数 index".to_owned())?;
        let index = usize::try_from(raw).map_err(|_| format!("无效标签索引：{raw}"))?;
        if index >= self.tabs.len() {
            return Err(format!(
                "标签索引超出范围：{index}（当前共 {} 个标签）",
                self.tabs.len()
            ));
        }
        if self.appearance_open() {
            self.close_settings(cx);
        }
        self.welcome = None;
        self.select(index);
        self.reveal_active_file_if_enabled(cx);
        Ok(serde_json::json!({ "active": self.active }))
    }

    fn diag_open_settings(
        &mut self,
        params: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let page = parse_optional_page(params)?;
        self.open_appearance(cx);
        if let Some(p) = page {
            self.style_choice(Choice::Page(p), cx);
        }
        Ok(serde_json::json!({
            "open": self.appearance_open(),
            "page": self.appearance.page,
        }))
    }

    fn diag_execute_command(
        &mut self,
        params: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let id = params
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "缺少字符串参数 id".to_owned())?;
        let cmd = command_from_id(id).ok_or_else(|| format!("未知命令：{id}"))?;
        let allowed = self.focus_route().allows_commands();
        let enabled = self.command_enabled(cmd);
        if !allowed {
            return Err(format!("当前焦点状态不允许执行命令：{id}"));
        }
        if !enabled {
            return Err(format!("命令当前不可用：{id}"));
        }
        self.execute_command(cmd, cx);
        Ok(serde_json::json!({
            "id": id,
            "command": cmd.id(),
            "allowed": allowed,
            "enabled": enabled,
        }))
    }

    fn diag_set_pref(&mut self, params: &Value, cx: &mut Context<Self>) -> Result<Value, String> {
        let key = params
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| "缺少字符串参数 key".to_owned())?;
        let value = params
            .get("value")
            .and_then(Value::as_bool)
            .ok_or_else(|| "缺少布尔参数 value".to_owned())?;
        let choice = pref_choice(key).ok_or_else(|| format!("不支持的设置项：{key}"))?;
        if self.config_file.manages(choice) {
            return Err(format!("{}：{key}", crate::config_file::MANAGED));
        }
        match key {
            "terminal_numbers" => self.prefs.terminal_numbers = value,
            "terminal_timestamps" => {
                self.prefs.terminal_timestamps = value;
                self.apply_terminal_timestamps(value);
            }
            "minimap" => {
                self.prefs.minimap = value;
                self.sync_minimap_from_prefs();
            }
            "code_folding" => self.prefs.code_folding = value,
            "indent_guides" => self.prefs.indent_guides = value,
            "rainbow_brackets" => self.prefs.rainbow_brackets = value,
            "weather_feedback" => self.prefs.weather_feedback = value,
            "wrap" => self.prefs.wrap = value,
            "crlf" => self.prefs.crlf = value,
            "glass" => self.prefs.glass = value,
            "dense" => self.prefs.dense = value,
            "ft_tab" => self.prefs.ft_tab = value,
            "fast_save" => {
                self.prefs.fast_save = value;
                self.apply_fast_save_all(value);
            }
            "hide_sidebar" => {
                self.prefs.hide_sidebar = value;
                self.panels.sidebar_hidden = value;
                if !value {
                    self.reveal_left();
                }
            }
            _ => return Err(format!("不支持的设置项：{key}")),
        }
        self.layout.reveal_layout = true;
        self.persist_options_toggle(cx);
        Ok(serde_json::json!({
            "key": key,
            "value": value,
        }))
    }

    fn diag_send_text(&mut self, params: &Value, cx: &mut Context<Self>) -> Result<Value, String> {
        let text = params
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| "缺少字符串参数 text".to_owned())?;
        let append_enter = match params.get("append_enter") {
            None | Some(Value::Null) => false,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| "参数 append_enter 必须为布尔值".to_owned())?,
        };
        validate_send_text(text)?;
        self.insert(text);
        if append_enter {
            self.diag_send_key(&serde_json::json!({ "key": "enter" }), cx)?;
        }
        Ok(serde_json::json!({
            "sent": text.len(),
            "append_enter": append_enter,
        }))
    }

    fn diag_send_key(&mut self, params: &Value, cx: &mut Context<Self>) -> Result<Value, String> {
        let raw_key = params
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| "缺少字符串参数 key".to_owned())?;
        if raw_key.is_empty()
            || raw_key.len() > MAX_KEY_BYTES
            || raw_key.chars().any(char::is_control)
        {
            return Err("参数 key 无效".into());
        }
        let key = raw_key.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Err("参数 key 不能为空".into());
        }
        let ctrl = params.get("ctrl").and_then(Value::as_bool).unwrap_or(false);
        let shift = params
            .get("shift")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let alt = params.get("alt").and_then(Value::as_bool).unwrap_or(false);
        let route = self.focus_route();

        if ctrl
            && route.allows_commands()
            && let Resolution::Command(cmd) =
                self.keys.resolve(&key, shift, alt, self.key_context())
        {
            self.execute_command(cmd, cx);
            return Ok(serde_json::json!({
                "key": key,
                "ctrl": ctrl,
                "shift": shift,
                "alt": alt,
                "command": cmd.id(),
            }));
        }

        match key.as_str() {
            "escape" => {
                if self.appearance_open() {
                    self.close_settings(cx);
                } else if route == Route::TerminalSearch {
                    self.close_term_search();
                } else if self.prompt.is_some() {
                    self.prompt_key("escape", cx);
                } else if self.picker.is_some() {
                    self.dismiss();
                } else if self.interaction.crumb_menu {
                    self.interaction.crumb_menu = false;
                } else if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Code(_))
                ) && !ctrl
                    && !shift
                    && !alt
                {
                    if !self.escape_to_ssh()
                        && let Some(Content::Code(ed)) =
                            self.tabs.get_mut(self.active).map(|t| &mut t.content)
                    {
                        ed.doc.clear_selection();
                    }
                } else if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                    self.send_to_shells(b"\x1b", true);
                } else {
                    self.dismiss();
                }
            }
            "enter" => {
                if self.prompt.is_some() {
                    self.prompt_key("enter", cx);
                } else if route == Route::TerminalSearch {
                    self.step_term_search(shift);
                } else if route == Route::Picker {
                    self.picker_key("enter", cx);
                } else if let Some(Content::Code(ed)) =
                    self.tabs.get_mut(self.active).map(|t| &mut t.content)
                {
                    ed.doc.newline();
                    ed.reveal(self.grid, &self.prefs);
                } else if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                    self.insert("\r");
                }
            }
            "f12" => {
                if ctrl
                    && !shift
                    && !alt
                    && self
                        .tabs
                        .get(self.active)
                        .and_then(Tab::remote_file)
                        .is_some()
                {
                    self.dismiss();
                    self.ask_intel(true, cx);
                } else if shift {
                    self.act(Action::References, cx);
                } else {
                    self.act(Action::Definition, cx);
                }
            }
            "tab" => {
                if ctrl {
                    self.cycle_tab(shift);
                } else if route == Route::Picker {
                    self.picker_key(if shift { "backtab" } else { "tab" }, cx);
                } else if let Some(Content::Code(ed)) =
                    self.tabs.get_mut(self.active).map(|t| &mut t.content)
                {
                    let ty = ed.typography(self.prefs.ty);
                    ed.doc.indent(shift, ty.tab_width, ty.spaces);
                    ed.reveal(self.grid, &self.prefs);
                } else if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                    let bytes: &[u8] = if shift { b"\x1b[Z" } else { b"\t" };
                    self.send_to_shells(bytes, true);
                }
            }
            "backspace" => {
                if route == Route::TerminalSearch {
                    if self.interaction.term_search.backspace(ctrl && !shift && !alt) {
                        self.refresh_term_search(true);
                    }
                } else if self.prompt.as_ref().is_some_and(Prompt::editable) {
                    if let Some(p) = &mut self.prompt {
                        p.value.pop();
                    }
                } else if let Some(Content::Code(ed)) =
                    self.tabs.get_mut(self.active).map(|t| &mut t.content)
                {
                    if ctrl && !shift && !alt {
                        ed.doc.delete_word_backward();
                    } else {
                        ed.doc.backspace();
                    }
                    ed.reveal(self.grid, &self.prefs);
                } else if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                    let bytes: &[u8] = if ctrl { b"\x17" } else { b"\x7f" };
                    self.send_to_shells(bytes, true);
                }
            }
            "delete" => {
                if let Some(Content::Code(ed)) =
                    self.tabs.get_mut(self.active).map(|t| &mut t.content)
                {
                    ed.doc.delete();
                    ed.reveal(self.grid, &self.prefs);
                } else if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                    self.send_to_shells(b"\x1b[3~", true);
                }
            }
            "up" | "down" | "left" | "right" => {
                if self.appearance_open() {
                    self.appearance_key(&key, cx);
                } else if route == Route::Picker {
                    self.picker_key(&key, cx);
                } else if matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::Switch(_)))
                    && matches!(key.as_str(), "up" | "down")
                {
                    self.move_switcher(if key == "up" { -1 } else { 1 });
                } else if let Some(Content::Code(ed)) =
                    self.tabs.get_mut(self.active).map(|t| &mut t.content)
                {
                    if ctrl && !alt && matches!(key.as_str(), "left" | "right") {
                        ed.doc.move_word(key == "right", shift);
                    } else {
                        let (dx, dy) = match key.as_str() {
                            "left" => (-1, 0),
                            "right" => (1, 0),
                            "up" => (0, -1),
                            _ => (0, 1),
                        };
                        if shift {
                            ed.doc.extend_by(dx, dy);
                        } else {
                            ed.doc.move_by(dx, dy);
                        }
                    }
                    ed.reveal(self.grid, &self.prefs);
                } else if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                    let bytes: &[u8] = match (key.as_str(), ctrl, alt) {
                        ("up", _, _) => b"\x1b[A",
                        ("down", _, _) => b"\x1b[B",
                        ("right", true, false) => b"\x1b[1;5C",
                        ("right", false, true) => b"\x1bf",
                        ("right", _, _) => b"\x1b[C",
                        ("left", true, false) => b"\x1b[1;5D",
                        ("left", false, true) => b"\x1bb",
                        _ => b"\x1b[D",
                    };
                    self.send_to_shells(bytes, true);
                }
            }
            "home" | "end" => {
                if route == Route::Picker {
                    self.picker_key(&key, cx);
                } else if let Some(Content::Code(ed)) =
                    self.tabs.get_mut(self.active).map(|t| &mut t.content)
                {
                    let row = ed.doc.cursor().0;
                    let col = if key == "home" { 0 } else { usize::MAX };
                    if shift {
                        ed.doc.extend_cursor(row, col);
                    } else {
                        ed.doc.set_cursor(row, col);
                    }
                    ed.reveal(self.grid, &self.prefs);
                } else if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                    let bytes: &[u8] = if key == "home" { b"\x1b[H" } else { b"\x1b[F" };
                    self.send_to_shells(bytes, true);
                }
            }
            "pageup" | "pagedown" => {
                if route == Route::Picker {
                    self.picker_key(&key, cx);
                } else if let Some(Content::Code(ed)) =
                    self.tabs.get_mut(self.active).map(|t| &mut t.content)
                {
                    let page = self.grid.1.max(1) as i32;
                    let dy = if key == "pageup" { -page } else { page };
                    if shift {
                        ed.doc.extend_by(0, dy);
                    } else {
                        ed.doc.move_by(0, dy);
                    }
                    ed.reveal(self.grid, &self.prefs);
                } else if matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                ) {
                    let bytes: &[u8] = if key == "pageup" {
                        b"\x1b[5~"
                    } else {
                        b"\x1b[6~"
                    };
                    self.send_to_shells(bytes, true);
                }
            }
            k if ctrl && !alt && k.len() == 1 && k.as_bytes()[0].is_ascii_alphabetic() => {
                let is_shell = matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Shell(_))
                );
                let is_code = matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Code(_))
                );
                if is_shell {
                    let byte = [k.as_bytes()[0] & 31];
                    self.send_to_shells(&byte, true);
                } else if is_code {
                    match k {
                        "a" if !shift => {
                            if let Some(Content::Code(ed)) =
                                self.tabs.get_mut(self.active).map(|t| &mut t.content)
                            {
                                ed.doc.select_all();
                                ed.reveal(self.grid, &self.prefs);
                            }
                        }
                        "z" if !shift => {
                            if let Some(Content::Code(ed)) =
                                self.tabs.get_mut(self.active).map(|t| &mut t.content)
                            {
                                ed.doc.undo();
                                ed.reveal(self.grid, &self.prefs);
                            }
                        }
                        "y" if !shift => {
                            if let Some(Content::Code(ed)) =
                                self.tabs.get_mut(self.active).map(|t| &mut t.content)
                            {
                                ed.doc.redo();
                                ed.reveal(self.grid, &self.prefs);
                            }
                        }
                        "z" if shift => {
                            if let Some(Content::Code(ed)) =
                                self.tabs.get_mut(self.active).map(|t| &mut t.content)
                            {
                                ed.doc.redo();
                                ed.reveal(self.grid, &self.prefs);
                            }
                        }
                        "c" => self.copy(cx),
                        "x" if !shift => self.copy_code(true, cx),
                        _ => return Err(format!("不支持的按键组合：ctrl+{k}")),
                    }
                } else {
                    return Err(format!("当前视图不支持按键组合：ctrl+{k}"));
                }
            }
            other => return Err(format!("不支持的按键：{other}")),
        }

        Ok(serde_json::json!({
            "key": key,
            "ctrl": ctrl,
            "shift": shift,
            "alt": alt,
            "handled": true,
        }))
    }

    fn diag_click(&mut self, params: &Value, cx: &mut Context<Self>) -> Result<Value, String> {
        let x = params
            .get("x")
            .and_then(Value::as_f64)
            .ok_or_else(|| "缺少数值参数 x".to_owned())? as f32;
        let y = params
            .get("y")
            .and_then(Value::as_f64)
            .ok_or_else(|| "缺少数值参数 y".to_owned())? as f32;
        if !x.is_finite() || !y.is_finite() {
            return Err("参数 x 和 y 必须为有限数值".into());
        }
        let button = match params.get("button") {
            None | Some(Value::Null) => "left",
            Some(v) => v
                .as_str()
                .ok_or_else(|| "参数 button 必须为 \"left\" 或 \"right\"".to_owned())?,
        };
        if !matches!(button, "left" | "right") {
            return Err(format!("不支持的鼠标按键：{button}"));
        }
        if self.tabs.is_empty() {
            return Err("当前没有打开的标签页".into());
        }

        let face = self.face(self.active);
        let cell_w = face.cell().max(1.0);
        let cell_h = f32::from(face.height).max(1.0);
        let rel_x = x - f32::from(self.origin.x);
        let rel_y = y - f32::from(self.origin.y);
        let max_row = self.grid.1.saturating_sub(1) as usize;
        let row = if rel_y < 0.0 {
            0
        } else {
            (rel_y / cell_h) as usize
        }
        .min(max_row);
        let col_f = (rel_x / cell_w).clamp(0.0, f32::from(self.grid.0));
        let col = col_f.floor() as usize;

        if button == "right" {
            enum RightAction {
                Editor {
                    pos: (usize, usize),
                    selected_hit: Option<(usize, usize)>,
                },
                Terminal,
                Other,
            }
            let action = match self.tabs.get_mut(self.active).map(|t| &mut t.content) {
                Some(Content::Code(ed)) => {
                    let pos = editor_hit_pos(ed, row, col_f, &self.prefs, self.grid, false);
                    let selected_hit =
                        if ed.doc.selection().is_some_and(|(a, b)| a <= pos && pos < b) {
                            Some(pos)
                        } else {
                            ed.doc.set_cursor(pos.0, pos.1);
                            None
                        };
                    RightAction::Editor { pos, selected_hit }
                }
                Some(Content::Shell(_)) => RightAction::Terminal,
                _ => RightAction::Other,
            };
            return match action {
                RightAction::Editor { pos, selected_hit } => {
                    self.interaction.edit_drag = None;
                    self.open_menu(hub::Menu::Surface(selected_hit), point(px(x), px(y)), cx);
                    Ok(serde_json::json!({
                        "row": pos.0,
                        "col": pos.1,
                        "grid_row": row,
                        "grid_col": col,
                        "button": button,
                        "target": "editor_menu",
                    }))
                }
                RightAction::Terminal => {
                    self.open_menu(hub::Menu::Surface(None), point(px(x), px(y)), cx);
                    Ok(serde_json::json!({
                        "row": row,
                        "col": col,
                        "button": button,
                        "target": "terminal_menu",
                    }))
                }
                RightAction::Other => Ok(serde_json::json!({
                    "row": row,
                    "col": col,
                    "button": button,
                    "target": "other",
                })),
            };
        }

        match self.tabs.get_mut(self.active).map(|t| &mut t.content) {
            Some(Content::Code(ed)) => {
                self.interaction.selection = None;
                let pos = editor_hit_pos(ed, row, col_f, &self.prefs, self.grid, false);
                ed.doc.set_cursor(pos.0, pos.1);
                ed.reveal(self.grid, &self.prefs);
                Ok(serde_json::json!({
                    "row": pos.0,
                    "col": pos.1,
                    "grid_row": row,
                    "grid_col": col,
                    "button": button,
                    "target": "editor",
                }))
            }
            Some(Content::Shell(_)) => {
                let pos = (row, col);
                self.interaction.selection = Some((pos, pos));
                Ok(serde_json::json!({
                    "row": row,
                    "col": col,
                    "button": button,
                    "target": "terminal",
                }))
            }
            _ => Ok(serde_json::json!({
                "row": row,
                "col": col,
                "button": button,
                "target": "other",
            })),
        }
    }

    fn diag_toggle_follow(&mut self, cx: &mut Context<Self>) -> Result<Value, String> {
        let Some(desk) = self.desk() else {
            return Err("当前标签未绑定 SSH 远程项目".into());
        };
        let Some(was_enabled) = desk.scope.as_ref().map(|s| s.enabled) else {
            return Err("当前 SSH 项目未确认目录范围，无法切换跟随".into());
        };
        if self.appearance_open() {
            self.close_settings(cx);
        }
        self.welcome = None;
        if was_enabled {
            self.ask_follow();
        } else {
            self.ask_follow();
            if matches!(
                self.prompt.as_ref().map(|p| &p.mode),
                Some(Mode::ConfirmFollow)
            ) {
                self.prompt = None;
            }
            self.enable_follow();
        }
        let enabled = self
            .desk()
            .and_then(|d| d.scope.as_ref())
            .is_some_and(|s| s.enabled);
        Ok(serde_json::json!({ "enabled": enabled }))
    }

    fn diag_set_remote_root(
        &mut self,
        params: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let path = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "缺少字符串参数 path".to_owned())?;
        if path.is_empty() || path.len() > MAX_PATH_BYTES || path.chars().any(char::is_control) {
            return Err("参数 path 无效".into());
        }
        let Some(host) = self.desk().map(|d| d.host.clone()) else {
            return Err("当前标签没有活跃的 SSH 远程会话".into());
        };
        self.open_directory(host.clone(), path.to_owned(), cx);
        Ok(serde_json::json!({
            "host": host,
            "path": path,
            "started": true,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CommandId, MAX_SEND_TEXT_BYTES, command_from_id, parse_optional_page, pref_choice,
        scalar_offset, validate_send_text,
    };

    #[test]
    fn command_ids_cover_all_variants() {
        for (raw, expected) in [
            ("new_terminal", CommandId::NewTerminal),
            ("open", CommandId::Open),
            ("open_remote", CommandId::OpenRemote),
            ("switch_peer", CommandId::SwitchPeer),
            ("switch_tab", CommandId::SwitchTab),
            ("sidebar", CommandId::Sidebar),
            ("theme", CommandId::Theme),
            ("search", CommandId::Search),
            ("close", CommandId::Close),
            ("save", CommandId::Save),
            ("save_copy", CommandId::SaveCopy),
            ("next_tab", CommandId::NextTab),
            ("settings", CommandId::Settings),
            ("goto", CommandId::Goto),
            ("replace", CommandId::Replace),
            ("comment", CommandId::Comment),
            ("fold", CommandId::Fold),
            ("unfold", CommandId::Unfold),
            ("fold_all", CommandId::FoldAll),
            ("unfold_all", CommandId::UnfoldAll),
            ("zoom_in", CommandId::ZoomIn),
            ("zoom_out", CommandId::ZoomOut),
            ("zoom_reset", CommandId::ZoomReset),
            ("minimap", CommandId::Minimap),
            ("timestamps", CommandId::Timestamps),
            ("next_error", CommandId::NextDiagnostic),
            ("prev_error", CommandId::PrevDiagnostic),
        ] {
            assert_eq!(command_from_id(raw), Some(expected), "{raw}");
        }
        assert_eq!(CommandId::ALL.len(), 27);
        assert_eq!(command_from_id("unknown"), None);
    }

    #[test]
    fn pref_keys_map_safely() {
        for key in [
            "terminal_numbers",
            "terminal_timestamps",
            "minimap",
            "code_folding",
            "indent_guides",
            "rainbow_brackets",
            "weather_feedback",
            "wrap",
            "crlf",
            "glass",
            "dense",
            "ft_tab",
            "fast_save",
            "hide_sidebar",
        ] {
            assert!(pref_choice(key).is_some(), "{key}");
        }
        assert!(pref_choice("ssh_password").is_none());
    }

    #[test]
    fn send_text_validation_rejects_empty_long_and_control() {
        assert_eq!(MAX_SEND_TEXT_BYTES, 4096);
        assert!(validate_send_text("echo hello").is_ok());
        assert!(validate_send_text("你好").is_ok());
        assert!(validate_send_text("").is_err());
        assert!(validate_send_text(&"a".repeat(MAX_SEND_TEXT_BYTES)).is_ok());
        assert!(validate_send_text(&"a".repeat(MAX_SEND_TEXT_BYTES + 1)).is_err());
        assert!(validate_send_text("a\nb").is_err());
        assert!(validate_send_text("a\rb").is_err());
        assert!(validate_send_text("a\tb").is_err());
        assert!(validate_send_text("a\x1bb").is_err());
        assert!(validate_send_text("a\0b").is_err());
    }

    #[test]
    fn optional_page_bounds() {
        assert_eq!(parse_optional_page(&serde_json::json!({})), Ok(None));
        assert_eq!(
            parse_optional_page(&serde_json::json!({ "page": null })),
            Ok(None)
        );
        for p in 0..=8 {
            assert_eq!(
                parse_optional_page(&serde_json::json!({ "page": p })),
                Ok(Some(p))
            );
        }
        assert!(parse_optional_page(&serde_json::json!({ "page": 9 })).is_err());
        assert!(parse_optional_page(&serde_json::json!({ "page": -1 })).is_err());
        assert!(parse_optional_page(&serde_json::json!({ "page": "0" })).is_err());
    }

    #[test]
    fn scalar_offset_handles_ascii_wide_and_tabs() {
        assert_eq!(scalar_offset("abcdef".chars(), 0, 2.2, 4, false), 2);
        assert_eq!(scalar_offset("abcdef".chars(), 0, 2.6, 4, false), 3);
        assert_eq!(scalar_offset("A\tB".chars(), 0, 3.8, 4, false), 2);
        assert_eq!(scalar_offset("中a".chars(), 0, 1.2, 4, false), 1);
    }
}
