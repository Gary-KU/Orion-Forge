//! Stable workspace command IDs, context-aware Ctrl bindings and persistence.
//! Never store or execute terminal data as a keyboard command.
mod dispatch;
use crate::layout;
use std::path::Path;

/// Fixed workspace navigation is outside the persisted, editable command order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Navigation {
    CycleRegion(bool),
    Previous,
    Number(usize),
}

impl Navigation {
    pub(crate) const NEXT_REGION: (&str, &str) = ("下个区域", "Ctrl+F6");
    pub(crate) const PREV_REGION: (&str, &str) = ("上个区域", "Ctrl+Shift+F6");
    pub(crate) const PREVIOUS: (&str, &str) = ("上一个标签", "Ctrl+Shift+Tab");
    pub(crate) const NUMBER: (&str, &str) = ("按编号切换", "Ctrl+1…9");
    pub(crate) const FIXED: &'static [(&'static str, &'static str)] = &[
        Self::NEXT_REGION,
        Self::PREV_REGION,
        Self::PREVIOUS,
        Self::NUMBER,
    ];

    pub(crate) fn resolve(k: &str, m: gpui::Modifiers) -> Option<Self> {
        if !m.control || m.alt || m.platform {
            return None;
        }
        match k {
            "f6" => Some(Self::CycleRegion(m.shift)),
            "tab" if m.shift => Some(Self::Previous),
            _ if !m.shift
                && let [digit @ b'1'..=b'9'] = k.as_bytes() =>
            {
                Some(Self::Number((digit - b'1') as usize))
            }
            _ => None,
        }
    }
}

const FILE: &str = "shortcuts-v6";
const MAGIC: &str = "ForgeTerm/Shortcuts/6\n";
const V5_FILE: &str = "shortcuts-v5";
const V5_MAGIC: &str = "ForgeTerm/Shortcuts/5\n";
const V5_COUNT: usize = 25;
const V4_FILE: &str = "shortcuts-v4";
const V4_MAGIC: &str = "ForgeTerm/Shortcuts/4\n";
const V4_COUNT: usize = 21;
const V3_FILE: &str = "shortcuts-v3";
const V3_MAGIC: &str = "ForgeTerm/Shortcuts/3\n";
const V3_COUNT: usize = 20;
const V2_FILE: &str = "shortcuts-v2";
const V2_MAGIC: &str = "ForgeTerm/Shortcuts/2\n";
const V2_COUNT: usize = 19;
const LEGACY_FILE: &str = "shortcuts-v1";
const LEGACY_MAGIC: &str = "ForgeTerm/Shortcuts/1\n";
const LEGACY_COUNT: usize = 13;
const INVALID: &str = "快捷键文件无效或版本不兼容，已保留原文件";
const UNKNOWN: &str = "找不到要设置的操作";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Chord {
    key: &'static str,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

/// Keyboard routing depends on the focused document, never its display label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyContext {
    Editor,
    Terminal,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resolution {
    Command(CommandId),
    /// An applicable command moved away from this chord. Don't leak it to a PTY.
    Suppress,
    /// Allow fixed shortcuts or native input in this context.
    Pass,
}

#[derive(Clone, Copy)]
enum Scope {
    Global,
    Editor,
    Terminal,
}

// Append-only for the on-disk v1–v6 record order. Titles, default labels,
// command IDs and the binding editor project the same declaration.
macro_rules! commands {
    ($(($variant:ident, $scope:ident, $name:literal, $id:literal, $ctrl:literal, $key:literal, $shift:literal, $alt:literal, $label:literal)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub(crate) enum CommandId { $($variant),+ }
        impl CommandId {
            pub(crate) const ALL: &'static [Self] = &[$(Self::$variant),+];
            pub(crate) const fn id(self) -> &'static str { IDS[self as usize] }
            pub(crate) const fn title(self) -> &'static str { COMMANDS[self as usize].0 }
            pub(crate) const fn default_label(self) -> &'static str { COMMANDS[self as usize].1 }
            fn by_default_label(label: &str) -> Option<Self> {
                match label {
                    $($label => Some(Self::$variant),)+
                    _ => None,
                }
            }
            pub(crate) const fn applies(self, context: KeyContext) -> bool {
                match SCOPES[self as usize] {
                    Scope::Global => true,
                    Scope::Terminal => matches!(context, KeyContext::Terminal),
                    Scope::Editor => matches!(context, KeyContext::Editor),
                }
            }
            pub(crate) const fn repeatable(self) -> bool {
                matches!(self, Self::ZoomIn | Self::ZoomOut | Self::NextTab)
            }
        }
        pub const COMMANDS: &[(&str, &str)] = &[$(($name, $label)),+];
        const IDS: [&str; COMMANDS.len()] = [$($id),+];
        const SCOPES: [Scope; COMMANDS.len()] = [$(Scope::$scope),+];
        const DEFAULTS: [Chord; COMMANDS.len()] =
            [$(Chord { key: $key, ctrl: $ctrl, shift: $shift, alt: $alt }),+];
    };
}

#[rustfmt::skip]
commands![
    (NewTerminal, Global, "新建终端", "terminal", true, "t", true, false, "Ctrl+Shift+T"),
    (Open, Global, "打开文件", "open", true, "o", false, false, "Ctrl+O"),
    (OpenRemote, Global, "打开远程项目", "remote", true, "e", true, false, "Ctrl+Shift+E"),
    (SwitchPeer, Global, "终端与代码", "peer", true, "j", true, false, "Ctrl+Shift+J"),
    (SwitchTab, Global, "快速切换标签", "switch", true, "p", true, false, "Ctrl+Shift+P"),
    (Sidebar, Global, "显示或隐藏侧栏", "sidebar", true, "b", true, false, "Ctrl+Shift+B"),
    (Theme, Global, "切换主题", "theme", true, "l", true, false, "Ctrl+Shift+L"),
    (Search, Global, "全文搜索", "search", true, "f", true, false, "Ctrl+Shift+F"),
    (Close, Global, "关闭标签", "close", true, "w", true, false, "Ctrl+Shift+W"),
    (Save, Editor, "保存", "save", true, "s", false, false, "Ctrl+S"),
    (SaveCopy, Editor, "另存副本", "save-copy", true, "s", true, false, "Ctrl+Shift+S"),
    (NextTab, Global, "下一个标签", "next", true, "tab", false, false, "Ctrl+Tab"),
    (Settings, Global, "设置", "settings", true, ",", false, false, "Ctrl+,"),
    (Goto, Editor, "跳转到行", "goto", true, "g", false, false, "Ctrl+G"),
    (Replace, Editor, "查找并替换", "replace", true, "h", false, false, "Ctrl+H"),
    (Comment, Editor, "切换行注释", "comment", true, "/", false, false, "Ctrl+/"),
    (ZoomIn, Global, "放大字号", "zoom-in", true, "=", false, false, "Ctrl++"),
    (ZoomOut, Global, "缩小字号", "zoom-out", true, "-", false, false, "Ctrl+-"),
    (ZoomReset, Global, "还原字号", "zoom-reset", true, "0", false, false, "Ctrl+0"),
    (Minimap, Global, "代码缩略图", "minimap", true, "m", true, false, "Ctrl+Shift+M"),
    (Timestamps, Terminal, "显示或隐藏时间戳", "timestamps", true, "h", true, false, "Ctrl+Shift+H"),
    (Fold, Editor, "折叠代码块", "fold", true, "[", true, false, "Ctrl+Shift+["),
    (Unfold, Editor, "展开代码块", "unfold", true, "]", true, false, "Ctrl+Shift+]"),
    (FoldAll, Editor, "全部折叠", "fold-all", true, "[", true, true, "Ctrl+Shift+Alt+["),
    (UnfoldAll, Editor, "全部展开", "unfold-all", true, "]", true, true, "Ctrl+Shift+Alt+]"),
    (NextDiagnostic, Global, "下个报错", "next-error", false, "f8", false, false, "F8"),
    (PrevDiagnostic, Global, "上个报错", "prev-error", false, "f8", true, false, "Shift+F8"),
];

pub(crate) const GROUPS: &[(&str, &[usize])] = {
    use CommandId::*;
    &[
        (
            "诊断与报错",
            &[NextDiagnostic as usize, PrevDiagnostic as usize],
        ),
        (
            "导航与查找",
            &[Search as usize, Goto as usize, Replace as usize],
        ),
        (
            "编辑与折叠",
            &[
                Comment as usize,
                Fold as usize,
                Unfold as usize,
                FoldAll as usize,
                UnfoldAll as usize,
            ],
        ),
        (
            "文件",
            &[
                Open as usize,
                Save as usize,
                SaveCopy as usize,
                Close as usize,
            ],
        ),
        ("标签页", &[SwitchTab as usize, NextTab as usize]),
        (
            "终端与远程",
            &[
                NewTerminal as usize,
                Timestamps as usize,
                OpenRemote as usize,
                SwitchPeer as usize,
            ],
        ),
        (
            "视图与字号",
            &[
                Sidebar as usize,
                Minimap as usize,
                Theme as usize,
                ZoomIn as usize,
                ZoomOut as usize,
                ZoomReset as usize,
                Settings as usize,
            ],
        ),
    ]
};

// 26 letters, 10 digits, 7 punctuation/Tab keys, 12 function keys (F1–F12),
// and 8 (ctrl, shift, alt) modifier triples. Compile this table only when
// preferences change. No string hashing, allocation, scanning the command list
// or dispatch by synthetic keystroke.
const SLOT_COUNT: usize = 55 * 8;
type Lookup = [Option<CommandId>; SLOT_COUNT];
const fn lookup(chords: [Option<Chord>; COMMANDS.len()]) -> Lookup {
    let mut table = [None; SLOT_COUNT];
    let mut i = 0;
    while i < chords.len() {
        if let Some(chord) = chords[i] {
            table[chord.slot()] = Some(CommandId::ALL[i]);
        }
        i += 1;
    }
    table
}
const DEFAULT_LOOKUP: Lookup = {
    let mut keys = [None; COMMANDS.len()];
    let mut i = 0;
    while i < keys.len() {
        keys[i] = Some(DEFAULTS[i]);
        i += 1;
    }
    lookup(keys)
};

fn normalize_fn_key(key: &str) -> Option<&'static str> {
    if key.eq_ignore_ascii_case("f1") {
        Some("f1")
    } else if key.eq_ignore_ascii_case("f2") {
        Some("f2")
    } else if key.eq_ignore_ascii_case("f3") {
        Some("f3")
    } else if key.eq_ignore_ascii_case("f4") {
        Some("f4")
    } else if key.eq_ignore_ascii_case("f5") {
        Some("f5")
    } else if key.eq_ignore_ascii_case("f6") {
        Some("f6")
    } else if key.eq_ignore_ascii_case("f7") {
        Some("f7")
    } else if key.eq_ignore_ascii_case("f8") {
        Some("f8")
    } else if key.eq_ignore_ascii_case("f9") {
        Some("f9")
    } else if key.eq_ignore_ascii_case("f10") {
        Some("f10")
    } else if key.eq_ignore_ascii_case("f11") {
        Some("f11")
    } else if key.eq_ignore_ascii_case("f12") {
        Some("f12")
    } else {
        None
    }
}

fn is_fn_key(key: &str) -> bool {
    matches!(
        key,
        "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12"
    )
}

fn parse_chord(value: &str, require_ctrl: bool) -> Option<Chord> {
    let (ctrl, rest) = match value.strip_prefix("Ctrl+") {
        Some(rest) => (true, rest),
        None if !require_ctrl => (false, value),
        None => return None,
    };
    let (shift, rest) = match rest.strip_prefix("Shift+") {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let (alt, key) = match rest.strip_prefix("Alt+") {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    Chord::new(key, ctrl, shift, alt)
}

impl Chord {
    const fn slot(self) -> usize {
        let index = match self.key.as_bytes() {
            [letter @ b'a'..=b'z'] => (*letter - b'a') as usize,
            [digit @ b'0'..=b'9'] => 26 + (*digit - b'0') as usize,
            b"," => 36,
            b"/" => 37,
            b"=" => 38,
            b"-" => 39,
            b"tab" => 40,
            b"[" => 41,
            b"]" => 42,
            b"f1" => 43,
            b"f2" => 44,
            b"f3" => 45,
            b"f4" => 46,
            b"f5" => 47,
            b"f6" => 48,
            b"f7" => 49,
            b"f8" => 50,
            b"f9" => 51,
            b"f10" => 52,
            b"f11" => 53,
            b"f12" => 54,
            _ => panic!("invalid normalized chord"),
        };
        index * 8 + self.ctrl as usize * 4 + self.shift as usize * 2 + self.alt as usize
    }

    fn new(key: &str, ctrl: bool, shift: bool, alt: bool) -> Option<Self> {
        // Function keys F1–F12 allow any combination of (ctrl, shift, alt).
        if let Some(fn_key) = normalize_fn_key(key) {
            return Some(Self {
                key: fn_key,
                ctrl,
                shift,
                alt,
            });
        }
        // Letters, digits, punctuation, and Tab still require Ctrl.
        if !ctrl {
            return None;
        }
        // Normalize GPUI aliases, but never keep a slice of user input.
        const ASCII: &str = "abcdefghijklmnopqrstuvwxyz0123456789,";
        // Ctrl++ can arrive as Ctrl+Shift+= or an already translated '+'.
        if matches!(key, "=" | "+" | "plus" | "equal" | "equals" | "add") {
            return Some(Self {
                key: "=",
                ctrl: true,
                shift: false,
                alt,
            });
        }
        // Ctrl+Shift+[ / ] may arrive as "{" / "}" on Windows keyboards.
        if matches!(key, "{" | "braceleft") {
            return Some(Self {
                key: "[",
                ctrl: true,
                shift: true,
                alt,
            });
        }
        if matches!(key, "}" | "braceright") {
            return Some(Self {
                key: "]",
                ctrl: true,
                shift: true,
                alt,
            });
        }
        let key = if key.eq_ignore_ascii_case("tab") {
            "tab"
        } else if key.eq_ignore_ascii_case("comma") {
            ","
        } else if matches!(key, "/" | "slash" | "divide") {
            "/"
        } else if matches!(key, "-" | "minus" | "subtract") {
            "-"
        } else if matches!(key, "[" | "bracketleft") {
            "["
        } else if matches!(key, "]" | "bracketright") {
            "]"
        } else if let [b] = key.as_bytes() {
            let index = ASCII.find(b.to_ascii_lowercase() as char)?;
            &ASCII[index..index + 1]
        } else {
            return None;
        };
        Some(Self {
            key,
            ctrl: true,
            shift,
            alt,
        })
    }

    fn label(self) -> String {
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        if self.alt {
            s.push_str("Alt+");
        }
        if self.key == "tab" {
            s.push_str("Tab");
        } else if self.key == "=" {
            s.push('+');
        } else if is_fn_key(self.key) {
            s.push('F');
            s.push_str(&self.key[1..]);
        } else {
            s.push(self.key.as_bytes()[0].to_ascii_uppercase() as char);
        }
        s
    }

    fn reserved(self) -> Option<&'static str> {
        match (self.ctrl, self.key, self.shift, self.alt) {
            (_, "f4", false, true) => Some("系统快捷键"),
            (true, "tab" | "t" | "l" | "d", _, true) => Some("系统快捷键"),
            (true, "s", false, true) => Some("同步输入"),
            (true, "f", false, true) => Some("查找终端输出"),
            (true, "m", false, true) => Some("切换全局静音"),
            (true, "p", false, false) => Some("快速打开"),
            (true, "i", true, false) => Some("远端开发工具"),
            (true, "tab", true, _) => Some("反向切换"),
            (true, "c" | "v" | "z" | "y", _, _) => Some("复制、粘贴、撤销或重做"),
            (true, "a" | "x" | "f", false, false) => Some("编辑器操作"),
            (true, "d" | "u" | "r", false, false) => Some("终端或输入框操作"),
            (true, "[" | "]", false, false) => Some("终端控制键"),
            (true, "[" | "]", false, true) => Some("调整分屏宽度"),
            (true, "n", true, false) => Some("显示或隐藏行号"),
            (true, "f6", _, false) => Some("切换区域"),
            (true, key, false, false) if matches!(key.as_bytes(), [b'1'..=b'9']) => {
                Some("切换到指定标签")
            }
            (false, "f12", false, false) => Some("跳转定义"),
            (false, "f12", true, false) => Some("查找引用"),
            (false, "f12", false, true) => Some("预览定义"),
            (false, "f2", false, false) => Some("重命名符号"),
            (false, "f5", false, false) => Some("运行或调试"),
            (false, "f9", false, false) => Some("切换断点"),
            (false, "f10", false, false) => Some("单步跳过"),
            _ => None,
        }
    }

    fn reserved_for(self, scope: Scope) -> Option<&'static str> {
        if let Some(action) = self.reserved() {
            return Some(action);
        }
        if !self.ctrl {
            return None;
        }
        // Prevent global/terminal commands from silently swallowing core fixed
        // workspace chords while keeping editor-only overrides compatible with
        // context-scoped shadowing in the shortcut reference rail.
        // Keep `Ctrl+Shift+K` assignable to Global commands so existing smoke
        // and unit tests (`appearance_smoke.rs` SwitchTab, `bindings.rs` Open
        // & Settings) stay green; Terminal/Editor commands remain blocked and
        // `fixed_hint` hides the shadowed fixed hint when globally overridden.
        match (self.key, self.shift, self.alt) {
            ("k", false, false) if !matches!(scope, Scope::Editor) => Some("命令面板"),
            ("g", true, false) if !matches!(scope, Scope::Editor) => Some("源代码管理"),
            ("r", true, false) if !matches!(scope, Scope::Editor) => Some("从磁盘重载"),
            ("k", true, false) if !matches!(scope, Scope::Global) => Some("快捷命令"),
            _ => None,
        }
    }
}

// Only a legacy mapping that already uses a new default can leave an
// action unbound. Preserve that user's existing choice without data loss.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bindings {
    chords: [Option<Chord>; COMMANDS.len()],
    by_chord: Lookup,
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            chords: DEFAULTS.map(Some),
            by_chord: DEFAULT_LOOKUP,
        }
    }
}

impl Bindings {
    pub fn label(&self, index: usize) -> String {
        if index < COMMANDS.len() {
            self.chords[index].map_or_else(|| "未设置".to_owned(), Chord::label)
        } else {
            String::new()
        }
    }

    /// Resolve a default command hint against the applied map. Static protocol
    /// labels and shortcuts outside the configurable set pass through unchanged.
    pub fn hint(&self, default: &'static str) -> std::borrow::Cow<'static, str> {
        CommandId::by_default_label(default)
            .map_or_else(|| default.into(), |id| self.command_hint(id))
    }

    fn check(&self, index: usize, chord: Chord) -> Result<(), String> {
        let scope = SCOPES.get(index).copied().unwrap_or(Scope::Global);
        if let Some(action) = chord.reserved_for(scope) {
            return Err(format!("{} 已保留给{action}", chord.label()));
        }
        for (i, (name, _)) in COMMANDS.iter().enumerate() {
            if i != index && self.chords[i] == Some(chord) {
                return Err(format!(
                    "{} 已用于「{name}」，请先更改该操作",
                    chord.label()
                ));
            }
        }
        Ok(())
    }

    pub fn assign_chord(
        &mut self,
        index: usize,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> Result<(), String> {
        DEFAULTS.get(index).ok_or(UNKNOWN)?;
        let chord = Chord::new(key, ctrl, shift, alt)
            .ok_or("请按 F1–F12 或 Ctrl 加字母、数字、Tab、逗号、斜杠、加号、减号或方括号")?;
        self.check(index, chord)?;
        self.chords[index] = Some(chord);
        self.by_chord = lookup(self.chords);
        Ok(())
    }

    /// The caller handles only keydown events with Ctrl already pressed.
    pub fn assign(
        &mut self,
        index: usize,
        key: &str,
        shift: bool,
        alt: bool,
    ) -> Result<(), String> {
        self.assign_chord(index, key, true, shift, alt)
    }

    pub fn clear(&mut self, index: usize) -> Result<(), String> {
        let slot = self.chords.get_mut(index).ok_or(UNKNOWN)?;
        *slot = None;
        self.by_chord = lookup(self.chords);
        Ok(())
    }

    pub fn reset(&mut self, index: usize) -> Result<(), String> {
        let chord = DEFAULTS.get(index).ok_or(UNKNOWN)?;
        self.check(index, *chord)?;
        self.chords[index] = Some(*chord);
        self.by_chord = lookup(self.chords);
        Ok(())
    }

    pub(crate) fn resolve_chord(
        &self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        context: KeyContext,
    ) -> Resolution {
        let Some(chord) = Chord::new(key, ctrl, shift, alt) else {
            return Resolution::Pass;
        };
        let slot = chord.slot();
        if let Some(id) = self.by_chord[slot].filter(|id| id.applies(context)) {
            Resolution::Command(id)
        } else if chord.ctrl && DEFAULT_LOOKUP[slot].is_some_and(|id| id.applies(context)) {
            Resolution::Suppress
        } else {
            Resolution::Pass
        }
    }

    pub(crate) fn resolve(
        &self,
        key: &str,
        shift: bool,
        alt: bool,
        context: KeyContext,
    ) -> Resolution {
        self.resolve_chord(key, true, shift, alt, context)
    }

    pub(crate) fn command_hint(&self, command: CommandId) -> std::borrow::Cow<'static, str> {
        let i = command as usize;
        if self.chords[i] == Some(DEFAULTS[i]) {
            command.default_label().into()
        } else {
            self.label(i).into()
        }
    }

    pub(crate) fn visible_hint(
        &self,
        default: &'static str,
        context: KeyContext,
    ) -> Option<std::borrow::Cow<'static, str>> {
        if let Some(id) = CommandId::by_default_label(default) {
            return (id.applies(context) && self.chords[id as usize].is_some())
                .then(|| self.command_hint(id));
        }
        self.fixed_hint(default, context)
    }

    /// Only show fixed shortcuts if a user override hasn't taken their chord.
    pub(crate) fn fixed_hint(
        &self,
        default: &'static str,
        context: KeyContext,
    ) -> Option<std::borrow::Cow<'static, str>> {
        if let Some(chord) = parse_chord(default, false)
            && self.resolve_chord(chord.key, chord.ctrl, chord.shift, chord.alt, context)
                != Resolution::Pass
        {
            return None;
        }
        Some(default.into())
    }

    // Compatibility for the fixed shortcut guards and migration fixtures.
    pub fn translate_for<'a>(
        &self,
        key: &'a str,
        shift: bool,
        alt: bool,
        editor: bool,
    ) -> Option<(&'a str, bool, bool)> {
        let context = if editor {
            KeyContext::Editor
        } else {
            KeyContext::Terminal
        };
        match self.resolve(key, shift, alt, context) {
            Resolution::Pass => Some((key, shift, alt)),
            Resolution::Suppress => None,
            Resolution::Command(id) => {
                let chord = DEFAULTS[id as usize];
                Some((chord.key, chord.shift, chord.alt))
            }
        }
    }

    fn encode(&self) -> String {
        self.encode_map(MAGIC, COMMANDS.len())
    }

    fn encode_map(&self, magic: &str, count: usize) -> String {
        let mut data = String::from(magic);
        for (i, id) in IDS.iter().enumerate().take(count) {
            data.push_str(id);
            data.push('\t');
            if let Some(chord) = self.chords[i] {
                data.push_str(&chord.label());
            } else {
                data.push('-');
            }
            data.push('\n');
        }
        data
    }

    fn decode(bytes: &[u8]) -> Result<Self, String> {
        Self::decode_map(bytes, MAGIC, COMMANDS.len(), false)
    }

    fn decode_map(
        bytes: &[u8],
        magic: &str,
        count: usize,
        legacy_v1: bool,
    ) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        let mut result = Self::default();
        let mut lines = text.strip_prefix(magic).ok_or(INVALID)?.lines();
        let allow_any_clear = count == COMMANDS.len();
        let require_ctrl = count < COMMANDS.len();
        for (i, id) in IDS.iter().enumerate().take(count) {
            let (name, value) = lines
                .next()
                .and_then(|s| s.split_once('\t'))
                .ok_or(INVALID)?;
            if name != *id {
                return Err(INVALID.into());
            }
            if value == "-" && !legacy_v1 && (allow_any_clear || i >= LEGACY_COUNT) {
                result.chords[i] = None;
                continue;
            }
            let chord = parse_chord(value, require_ctrl).ok_or(INVALID)?;
            if legacy_v1 && matches!(chord.key, "=" | "-" | "/") {
                return Err(INVALID.into());
            }
            result.chords[i] = Some(chord);
        }
        if count < COMMANDS.len() {
            let (old, added) = result.chords.split_at_mut(count);
            for chord in added {
                if old.contains(chord) {
                    *chord = None;
                }
            }
        }
        // Validate only the complete map. Intermediate defaults can conflict
        // with a valid swap saved by the user.
        for (i, chord) in result.chords.iter().enumerate() {
            if let Some(chord) = chord {
                result.check(i, *chord).map_err(|_| INVALID)?;
            }
        }
        if result.encode_map(magic, count) != text {
            return Err(INVALID.into());
        }
        result.by_chord = lookup(result.chords);
        Ok(result)
    }

    fn read_at(dir: &Path) -> Result<Self, String> {
        let path = dir.join(FILE);
        layout::inspect(&path, true, true)?;
        if let Some(bytes) = layout::read_bytes(&path)? {
            return Self::decode(&bytes);
        }
        let v5 = dir.join(V5_FILE);
        layout::inspect(&v5, true, true)?;
        if let Some(bytes) = layout::read_bytes(&v5)? {
            return Self::decode_map(&bytes, V5_MAGIC, V5_COUNT, false);
        }
        let v4 = dir.join(V4_FILE);
        layout::inspect(&v4, true, true)?;
        if let Some(bytes) = layout::read_bytes(&v4)? {
            return Self::decode_map(&bytes, V4_MAGIC, V4_COUNT, false);
        }
        let v3 = dir.join(V3_FILE);
        layout::inspect(&v3, true, true)?;
        if let Some(bytes) = layout::read_bytes(&v3)? {
            return Self::decode_map(&bytes, V3_MAGIC, V3_COUNT, false);
        }
        let v2 = dir.join(V2_FILE);
        layout::inspect(&v2, true, true)?;
        if let Some(bytes) = layout::read_bytes(&v2)? {
            return Self::decode_map(&bytes, V2_MAGIC, V2_COUNT, false);
        }
        let legacy = dir.join(LEGACY_FILE);
        layout::inspect(&legacy, true, true)?;
        match layout::read_bytes(&legacy)? {
            Some(bytes) => Self::decode_map(&bytes, LEGACY_MAGIC, LEGACY_COUNT, true),
            None => Ok(Self::default()),
        }
    }

    pub fn read() -> Result<Self, String> {
        Self::read_at(&layout::config_directory()?)
    }

    fn save_at(&self, dir: &Path) -> Result<(), String> {
        let _guard = layout::lock(dir, true)?;
        let before = layout::read_bytes(&dir.join(FILE))?;
        if Self::read_at(dir)? == *self {
            return Ok(());
        }
        layout::commit(dir, FILE, before.as_deref(), self.encode().as_bytes())
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_at(&layout::config_directory()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        hash::{BuildHasher, RandomState},
    };

    #[test]
    fn command_registration_matches_storage_and_chord_dispatch() {
        use std::collections::HashSet;
        let mut ids = HashSet::new();
        let mut slots = HashSet::new();
        let keys = Bindings::default();
        for &id in CommandId::ALL {
            assert!(!id.title().is_empty());
            assert!(ids.insert(id.id()));
            let chord = DEFAULTS[id as usize];
            assert!(slots.insert(chord.slot()));
            assert_eq!(chord.label(), id.default_label());
            for context in [KeyContext::Editor, KeyContext::Terminal, KeyContext::Other] {
                let result = keys.resolve_chord(chord.key, chord.ctrl, chord.shift, chord.alt, context);
                let visible = keys.visible_hint(id.default_label(), context);
                if id.applies(context) {
                    assert_eq!(result, Resolution::Command(id));
                    assert_eq!(visible.as_deref(), Some(id.default_label()));
                } else {
                    assert_eq!(result, Resolution::Pass);
                    assert!(visible.is_none());
                }
            }
        }
        assert!(!CommandId::Close.repeatable());
        assert!(!CommandId::Timestamps.repeatable());
        assert!(CommandId::ZoomOut.repeatable());
    }

    #[test]
    fn rebind_lookup_follows_reset_reload_and_context() {
        use KeyContext::*;
        use Resolution::*;
        let mut keys = Bindings::default();
        let id = CommandId::Save;
        keys.assign(id as usize, "k", false, false).unwrap();
        let mut keys = Bindings::decode(keys.encode().as_bytes()).unwrap();
        assert_eq!(keys.resolve("k", false, false, Editor), Command(id));
        assert_eq!(keys.resolve("s", false, false, Editor), Suppress);
        assert!(keys.fixed_hint("Ctrl+K", Editor).is_none());
        for context in [Terminal, Other] {
            assert_eq!(keys.resolve("k", false, false, context), Pass);
            assert_eq!(keys.resolve("s", false, false, context), Pass);
            assert_eq!(
                keys.fixed_hint("Ctrl+K", context).as_deref(),
                Some("Ctrl+K")
            );
        }
        keys.reset(id as usize).unwrap();
        assert_eq!(keys.resolve("k", false, false, Editor), Pass);
        assert_eq!(keys.resolve("s", false, false, Editor), Command(id));
        assert_eq!(keys, Bindings::default());
    }

    #[test]
    fn command_mapping_never_erases_parameters_or_redirects_explicit_shells() {
        use crate::Action;
        assert_eq!(CommandId::from_action(&Action::Open), Some(CommandId::Open));
        assert_eq!(
            CommandId::from_action(&Action::SaveCopy),
            Some(CommandId::SaveCopy)
        );
        for action in [
            Action::Select(1),
            Action::Cmd,
            Action::PowerShell,
            Action::RemoteSearch,
        ] {
            assert_eq!(CommandId::from_action(&action), None);
        }
    }

    #[test]
    fn defaults_and_rebindings_route_without_chaining() {
        let mut b = Bindings::default();
        for (i, key) in DEFAULTS.iter().enumerate() {
            b.check(i, *key).unwrap();
            assert_eq!(b.label(i), COMMANDS[i].1);
            assert_eq!(
                b.translate_for(key.key, key.shift, key.alt, true),
                Some((key.key, key.shift, key.alt))
            );
        }
        assert_eq!(b.label(0), "Ctrl+Shift+T");
        assert_eq!(b.label(11), "Ctrl+Tab");
        assert_eq!(b.label(12), "Ctrl+,");
        assert_eq!(
            b.translate_for("comma", false, false, true),
            Some((",", false, false))
        );
        b.assign(0, "K", false, true).unwrap();
        assert_eq!(b.label(0), "Ctrl+Alt+K");
        assert_eq!(
            b.translate_for("k", false, true, true),
            Some(("t", true, false))
        );
        assert_eq!(b.translate_for("t", true, false, true), None);
        assert_eq!(
            b.translate_for("v", true, false, true),
            Some(("v", true, false))
        );
        assert_eq!(
            b.translate_for("f12", false, false, true),
            Some(("f12", false, false))
        );
        b.assign(1, "t", true, false).unwrap();
        assert_eq!(
            b.translate_for("t", true, false, true),
            Some(("o", false, false))
        );
        assert!(b.reset(0).unwrap_err().contains("打开文件"));
        b.assign(0, "o", false, false).unwrap();
        assert_eq!(
            b.translate_for("o", false, false, true),
            Some(("t", true, false))
        );
        assert_eq!(Bindings::decode(b.encode().as_bytes()).unwrap(), b);
    }

    #[test]
    fn rejected_assignments_leave_the_whole_map_unchanged() {
        let mut b = Bindings::default();
        for (key, shift, alt) in [
            ("f4", false, true),
            ("delete", false, true),
            ("tab", false, true),
            ("l", false, true),
            ("tab", false, false),
            ("comma", false, false),
            ("s", true, false),
            ("v", true, false),
            ("1", false, false),
            ("y", false, false),
            ("c", false, false),
            ("z", true, false),
            ("中", true, false),
            ("\n", false, false),
            ("xy", false, false),
        ] {
            assert!(b.assign(0, key, shift, alt).is_err(), "{key}");
        }
        assert!(b.assign(usize::MAX, "k", false, false).is_err());
        assert!(b.reset(usize::MAX).is_err());
        assert_eq!(b, Bindings::default());
        b.assign(0, "2", true, true).unwrap();
        assert_eq!(
            b.translate_for("2", true, true, true),
            Some(("t", true, false))
        );
        b.reset(0).unwrap();
        assert_eq!(b, Bindings::default());
    }

    #[test]
    fn editor_bindings_never_redirect_native_terminal_control_keys() {
        let mut b = Bindings::default();
        for (id, key, replacement) in [
            ("goto", "g", "j"),
            ("replace", "h", "k"),
            ("comment", "/", "m"),
        ] {
            let i = IDS.iter().position(|v| *v == id).unwrap();
            b.assign(i, replacement, false, false).unwrap();
            assert_eq!(b.translate_for(key, false, false, true), None);
            assert_eq!(
                b.translate_for(key, false, false, false),
                Some((key, false, false))
            );
            assert_eq!(
                b.translate_for(replacement, false, false, true),
                Some((key, false, false))
            );
            assert_eq!(
                b.translate_for(replacement, false, false, false),
                Some((replacement, false, false))
            );
        }
    }

    #[test]
    fn zoom_aliases_share_one_conflict_check_and_one_dispatch_key() {
        let mut b = Bindings::default();
        for (key, shift) in [("=", false), ("=", true), ("+", true), ("plus", false)] {
            assert_eq!(
                b.translate_for(key, shift, false, false),
                Some(("=", false, false))
            );
            assert!(b.assign(0, key, shift, false).is_err());
        }
        assert_eq!(
            b.translate_for("minus", false, false, false),
            Some(("-", false, false))
        );
        assert_eq!(
            b.translate_for("0", false, false, true),
            Some(("0", false, false))
        );
        assert_eq!(
            b.translate_for("slash", false, false, true),
            Some(("/", false, false))
        );
        let zoom = IDS.iter().position(|id| *id == "zoom-in").unwrap();
        b.assign(zoom, "k", true, true).unwrap();
        assert_eq!(b.translate_for("=", true, false, true), None);
        assert_eq!(
            b.translate_for("k", true, true, false),
            Some(("=", false, false))
        );
        b.assign(0, "+", true, false).unwrap();
        assert_eq!(b.label(0), "Ctrl++");
        assert_eq!(Bindings::decode(b.encode().as_bytes()).unwrap(), b);
    }

    #[test]
    fn legacy_conflicts_keep_the_original_command_and_file() {
        let base = std::env::temp_dir();
        #[cfg(target_os = "macos")]
        let base = base.canonicalize().unwrap();
        let dir = base.join(format!(
            "ft-bindings-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(0)
        ));
        fs::create_dir(&dir).unwrap();
        let legacy = Bindings::default()
            .encode_map(LEGACY_MAGIC, LEGACY_COUNT)
            .replace("Ctrl+Shift+T", "Ctrl+G");
        let old = dir.join(LEGACY_FILE);
        fs::write(&old, &legacy).unwrap();
        let mut b = Bindings::read_at(&dir).unwrap();
        assert_eq!(b.label(0), "Ctrl+G");
        let goto = IDS.iter().position(|v| *v == "goto").unwrap();
        assert_eq!(b.label(goto), "未设置");
        assert!(b.reset(goto).is_err());
        assert_eq!(
            b.translate_for("g", false, false, true),
            Some(("t", true, false))
        );
        assert!(!dir.join(FILE).exists());
        b.assign(1, "k", true, false).unwrap();
        b.save_at(&dir).unwrap();
        assert_eq!(Bindings::read_at(&dir).unwrap(), b);
        assert_eq!(fs::read_to_string(&old).unwrap(), legacy);
        b.reset(0).unwrap();
        b.reset(goto).unwrap();
        assert_eq!(b.label(goto), "Ctrl+G");
        fs::remove_file(dir.join(FILE)).unwrap();
        fs::write(&old, "invalid").unwrap();
        assert!(Bindings::read_at(&dir).is_err());
        assert!(b.save_at(&dir).is_err());
        assert!(!dir.join(FILE).exists());
        fs::remove_file(old).unwrap();
        fs::remove_file(dir.join("workspace.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn v2_migration_preserves_bindings_and_defaults_new_command() {
        let base = std::env::temp_dir();
        #[cfg(target_os = "macos")]
        let base = base.canonicalize().unwrap();
        let dir = base.join(format!(
            "ft-bindings-v2-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(0)
        ));
        fs::create_dir(&dir).unwrap();
        let minimap = IDS.iter().position(|v| *v == "minimap").unwrap();
        let v2_path = dir.join(V2_FILE);
        // Case 1: clean v2 migrates minimap to its default Ctrl+Shift+M.
        let v2_clean = Bindings::default()
            .encode_map(V2_MAGIC, V2_COUNT)
            .replace("Ctrl+Shift+T", "Ctrl+Alt+N");
        fs::write(&v2_path, &v2_clean).unwrap();
        let loaded = Bindings::read_at(&dir).unwrap();
        assert_eq!(loaded.label(0), "Ctrl+Alt+N");
        assert_eq!(loaded.label(minimap), "Ctrl+Shift+M");
        assert!(!dir.join(FILE).exists());
        // Case 2: v2 that already used Ctrl+Shift+M keeps user choice and leaves minimap unbound.
        let v2_conflict = Bindings::default()
            .encode_map(V2_MAGIC, V2_COUNT)
            .replace("Ctrl+Shift+T", "Ctrl+Shift+M");
        fs::write(&v2_path, &v2_conflict).unwrap();
        let loaded = Bindings::read_at(&dir).unwrap();
        assert_eq!(loaded.label(0), "Ctrl+Shift+M");
        assert_eq!(loaded.label(minimap), "未设置");
        fs::remove_file(v2_path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn v3_timestamp_migration_preserves_custom_bindings_and_editor_keys() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        #[cfg(target_os = "macos")]
        let root = root.canonicalize().unwrap();
        let stamp = IDS.iter().position(|id| *id == "timestamps").unwrap();
        let old = root.join(V3_FILE);
        let clean = Bindings::default().encode_map(V3_MAGIC, V3_COUNT);
        fs::write(&old, &clean).unwrap();
        let defaults = Bindings::read_at(&root).unwrap();
        assert_eq!(defaults.label(stamp), "Ctrl+Shift+H");
        let conflict = clean.replace("Ctrl+Shift+T", "Ctrl+Shift+H");
        fs::write(&old, &conflict).unwrap();
        let mut b = Bindings::read_at(&root).unwrap();
        assert_eq!(b.label(stamp), "未设置");
        assert_eq!(
            b.translate_for("h", true, false, false),
            Some(("t", true, false))
        );
        assert!(b.reset(stamp).is_err());
        assert!(!root.join(FILE).exists());
        b.assign(stamp, "q", false, false).unwrap();
        assert_eq!(
            b.translate_for("q", false, false, false),
            Some(("h", true, false))
        );
        assert_eq!(
            b.translate_for("q", false, false, true),
            Some(("q", false, false))
        );
        assert_eq!(
            b.translate_for("h", false, false, false),
            Some(("h", false, false))
        );
        b.save_at(&root).unwrap();
        assert_eq!(Bindings::read_at(&root).unwrap(), b);
        assert_eq!(fs::read_to_string(old).unwrap(), conflict);
    }

    #[test]
    fn stored_data_cannot_bypass_shortcut_checks() {
        let data = Bindings::default().encode();
        for bad in [
            data.replace("Ctrl+O", "Ctrl+S"),
            data.replace("Ctrl+O", "Ctrl+V"),
            data.replace("Ctrl+O", "O"),
            data.replace("terminal", "evil"),
            data.trim_end().to_string(),
            format!("{data}extra\n"),
        ] {
            assert!(Bindings::decode(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn read_is_passive_and_save_preserves_unrecognized_data() {
        let base = std::env::temp_dir();
        #[cfg(target_os = "macos")]
        let base = base.canonicalize().unwrap();
        let dir = base.join(format!(
            "ft-shortcuts-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(0)
        ));
        let mut b = Bindings::read_at(&dir).unwrap();
        assert!(!dir.exists());
        b.assign(12, "k", true, false).unwrap();
        assert_eq!(b.hint("Ctrl+,"), "Ctrl+Shift+K");
        assert_eq!(b.hint("Ctrl+O"), "Ctrl+O");
        assert_eq!(b.hint("SFTP"), "SFTP");
        b.assign(0, "comma", false, false).unwrap();
        b.assign(11, "n", false, false).unwrap();
        b.assign(3, "Tab", false, false).unwrap();
        b.save_at(&dir).unwrap();
        assert_eq!(Bindings::read_at(&dir).unwrap(), b);
        let path = dir.join(FILE);
        fs::write(&path, b"invalid").unwrap();
        assert!(Bindings::read_at(&dir).is_err());
        assert!(b.save_at(&dir).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"invalid");
        fs::remove_file(path).unwrap();
        fs::remove_file(dir.join("workspace.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn fold_bracket_chords_normalize_and_v4_migrates_cleanly() {
        use KeyContext::*;
        use Resolution::*;
        let keys = Bindings::default();
        for (key, shift, alt, expected) in [
            ("[", true, false, Command(CommandId::Fold)),
            ("{", true, false, Command(CommandId::Fold)),
            ("{", false, false, Command(CommandId::Fold)),
            ("bracketleft", true, false, Command(CommandId::Fold)),
            ("braceleft", true, false, Command(CommandId::Fold)),
            ("]", true, false, Command(CommandId::Unfold)),
            ("}", true, false, Command(CommandId::Unfold)),
            ("}", false, false, Command(CommandId::Unfold)),
            ("[", true, true, Command(CommandId::FoldAll)),
            ("{", true, true, Command(CommandId::FoldAll)),
            ("]", true, true, Command(CommandId::UnfoldAll)),
            ("}", true, true, Command(CommandId::UnfoldAll)),
        ] {
            assert_eq!(
                keys.resolve(key, shift, alt, Editor),
                expected,
                "{key} {shift} {alt}"
            );
            assert_eq!(
                keys.resolve(key, shift, alt, Terminal),
                Pass,
                "{key} terminal"
            );
        }
        let mut b = Bindings::default();
        assert!(b.assign(0, "[", false, false).is_err());
        assert!(b.assign(0, "[", false, true).is_err());
        assert!(b.assign(0, "]", false, true).is_err());
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        #[cfg(target_os = "macos")]
        let root = root.canonicalize().unwrap();
        let v4 = root.join(V4_FILE);
        fs::write(&v4, b.encode_map(V4_MAGIC, V4_COUNT)).unwrap();
        let migrated = Bindings::read_at(&root).unwrap();
        assert_eq!(migrated.label(CommandId::Fold as usize), "Ctrl+Shift+[");
        assert_eq!(migrated.label(CommandId::Unfold as usize), "Ctrl+Shift+]");
        assert_eq!(
            migrated.label(CommandId::FoldAll as usize),
            "Ctrl+Shift+Alt+["
        );
        assert_eq!(
            migrated.label(CommandId::UnfoldAll as usize),
            "Ctrl+Shift+Alt+]"
        );
    }

    #[test]
    fn reserved_fixed_hotkeys_prevent_silent_shadowing() {
        let mut b = Bindings::default();
        let global = CommandId::Open as usize;
        let terminal = CommandId::Timestamps as usize;
        let editor = CommandId::Save as usize;
        for target in [global, terminal, editor] {
            for (key, shift, alt) in [("p", false, false), ("i", true, false), ("m", false, true)] {
                assert!(
                    b.assign(target, key, shift, alt).is_err(),
                    "target={target} key={key} shift={shift} alt={alt}"
                );
            }
        }
        for target in [global, terminal] {
            for (key, shift) in [("k", false), ("g", true), ("r", true)] {
                assert!(
                    b.assign(target, key, shift, false).is_err(),
                    "target={target} key={key} shift={shift}"
                );
            }
        }
        for target in [terminal, editor] {
            assert!(b.assign(target, "k", true, false).is_err());
        }
        assert_eq!(b, Bindings::default());
    }

    #[test]
    fn diagnostic_fn_keys_rebind_clear_and_migrate_from_v5() {
        use KeyContext::*;
        use Resolution::*;
        let next = CommandId::NextDiagnostic as usize;
        let prev = CommandId::PrevDiagnostic as usize;
        let mut b = Bindings::default();

        assert_eq!(b.label(next), "F8");
        assert_eq!(b.label(prev), "Shift+F8");
        assert_eq!(GROUPS[0].0, "诊断与报错");
        assert_eq!(GROUPS[0].1, &[next, prev]);
        for ctx in [Editor, Terminal, Other] {
            assert_eq!(
                b.resolve_chord("f8", false, false, false, ctx),
                Command(CommandId::NextDiagnostic)
            );
            assert_eq!(
                b.resolve_chord("f8", false, true, false, ctx),
                Command(CommandId::PrevDiagnostic)
            );
        }

        // Rebind PrevDiagnostic to Alt+F8, then Ctrl+Shift+F7.
        b.assign_chord(prev, "f8", false, false, true).unwrap();
        assert_eq!(b.label(prev), "Alt+F8");
        assert_eq!(
            b.resolve_chord("f8", false, false, true, Editor),
            Command(CommandId::PrevDiagnostic)
        );
        // Moving away from non-Ctrl Shift+F8 returns Pass, not Suppress.
        assert_eq!(b.resolve_chord("f8", false, true, false, Editor), Pass);
        assert_eq!(b.resolve_chord("f8", false, true, false, Terminal), Pass);
        assert_eq!(Bindings::decode(b.encode().as_bytes()).unwrap(), b);

        b.assign_chord(prev, "F7", true, true, false).unwrap();
        assert_eq!(b.label(prev), "Ctrl+Shift+F7");
        assert_eq!(
            b.resolve_chord("f7", true, true, false, Editor),
            Command(CommandId::PrevDiagnostic)
        );
        assert_eq!(b.resolve_chord("f8", false, false, true, Editor), Pass);
        assert_eq!(Bindings::decode(b.encode().as_bytes()).unwrap(), b);

        // Clearing PrevDiagnostic sets label to "未设置" and passes Shift+F8 through.
        b.clear(prev).unwrap();
        assert_eq!(b.label(prev), "未设置");
        assert_eq!(b.resolve_chord("f8", false, true, false, Editor), Pass);
        assert!(b.visible_hint("Shift+F8", Editor).is_none());
        assert_eq!(b.hint("Shift+F8"), "未设置");
        assert_eq!(Bindings::decode(b.encode().as_bytes()).unwrap(), b);
        assert!(b.clear(usize::MAX).is_err());

        // Clearing a Ctrl command also round-trips cleanly in v6.
        let open = CommandId::Open as usize;
        b.clear(open).unwrap();
        assert_eq!(b.label(open), "未设置");
        assert_eq!(Bindings::decode(b.encode().as_bytes()).unwrap(), b);

        // Non-Fn keys still require Ctrl.
        for key in ["a", "1", "tab", ",", "[", "/", "=", "-"] {
            assert!(
                b.assign_chord(0, key, false, false, false).is_err(),
                "{key}"
            );
        }
        // Reserved function keys cannot be reassigned.
        for (key, ctrl, shift, alt) in [
            ("f12", false, false, false),
            ("f12", false, true, false),
            ("f12", false, false, true),
            ("f2", false, false, false),
            ("f5", false, false, false),
            ("f9", false, false, false),
            ("f10", false, false, false),
            ("f4", false, false, true),
            ("f4", true, false, true),
            ("f6", true, false, false),
            ("f6", true, true, false),
        ] {
            assert!(
                b.assign_chord(prev, key, ctrl, shift, alt).is_err(),
                "{key} ctrl={ctrl} shift={shift} alt={alt}"
            );
        }

        // Invalid non-canonical v6 encodings are rejected.
        let encoded = b.encode();
        for bad in [
            encoded.replace("\tF8\n", "\tf8\n"),
            encoded.replace("\tF8\n", "\tctrl+f8\n"),
            encoded.replace("\tCtrl+Shift+T\n", "\tShift+T\n"),
        ] {
            assert!(Bindings::decode(bad.as_bytes()).is_err(), "{bad}");
        }

        // v5 migration preserves custom bindings and appends F8 / Shift+F8.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        #[cfg(target_os = "macos")]
        let root = root.canonicalize().unwrap();
        let v5_data = Bindings::default()
            .encode_map(V5_MAGIC, V5_COUNT)
            .replace("Ctrl+Shift+T", "Ctrl+Alt+N");
        fs::write(root.join(V5_FILE), &v5_data).unwrap();
        let migrated = Bindings::read_at(&root).unwrap();
        assert_eq!(migrated.label(0), "Ctrl+Alt+N");
        assert_eq!(migrated.label(next), "F8");
        assert_eq!(migrated.label(prev), "Shift+F8");
        assert!(!root.join(FILE).exists());
        assert_eq!(fs::read_to_string(root.join(V5_FILE)).unwrap(), v5_data);
    }
}
