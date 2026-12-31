//! Serializable workbench options, motion levels, typography, and selection colors.
use super::*;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MotionLevel {
    Reduced,
    Standard,
    Rich,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SelectionColors {
    pub bg: Option<u32>,
    pub fg: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectionPart {
    Background,
    Foreground,
}

pub(crate) fn hex_color(input: &str) -> Result<u32, String> {
    let input = input.trim();
    let digits = input.strip_prefix('#').unwrap_or(input);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("请输入六位十六进制颜色，如 #C98E52".into());
    }
    u32::from_str_radix(digits, 16).map_err(|_| "颜色无效".to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub hide_numbers: bool,
    pub hide_status: bool,
    pub reduce_motion: bool,
    pub rich_motion: bool,
    pub glass: bool,
    pub dense: bool,
    pub hide_figure: bool,
    pub ft_tab: bool,
    pub ty: Typography,
    pub wrap: bool,
    pub restore: bool,
    pub auto_copy: bool,
    pub right_paste: bool,
    pub cursor: u8,
    pub history: usize,
    pub shell: u8,
    pub crlf: bool,
    pub selection: SelectionColors,
    pub terminal_numbers: bool,
    pub terminal_timestamps: bool,
    pub minimap: bool,
    pub code_folding: bool,
    pub indent_guides: bool,
    pub rainbow_brackets: bool,
    /// Explorer auto-reveal policy: 0 = off, 1 = within current root, 2 = switch root across directories.
    pub auto_reveal: u8,
    /// Optional AOSP / MTK / RK path-layer hints (off by default to keep UI quiet for veterans).
    pub platform_hints: bool,
    pub weather_feedback: bool,
    pub fast_save: bool,
    pub hide_sidebar: bool,
    pub sidebar_width: u16,
    pub right_panel: u8,
}
#[cfg(windows)]
fn system_reduce_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut enabled: i32 = 1;
    // SAFETY: `enabled` is a valid, aligned `BOOL` (`i32`) buffer matching
    // `SPI_GETCLIENTAREAANIMATION`'s `BOOL*` out-parameter contract.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    ok != 0 && enabled == 0
}

#[cfg(not(windows))]
fn system_reduce_motion() -> bool {
    false
}

impl Default for Options {
    fn default() -> Self {
        Self {
            hide_numbers: true,
            hide_status: false,
            reduce_motion: !cfg!(test) && system_reduce_motion(),
            rich_motion: false,
            glass: false,
            dense: false,
            hide_figure: true,
            ft_tab: false,
            ty: Typography::default(),
            wrap: false,
            restore: false,
            auto_copy: false,
            right_paste: false,
            cursor: 0,
            history: 10_000,
            shell: 0,
            crlf: false,
            selection: SelectionColors::default(),
            terminal_numbers: false,
            terminal_timestamps: false,
            minimap: true,
            code_folding: true,
            indent_guides: true,
            rainbow_brackets: true,
            auto_reveal: 1,
            platform_hints: false,
            weather_feedback: true,
            fast_save: true,
            hide_sidebar: false,
            sidebar_width: crate::view::BAR as u16,
            right_panel: 1,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub family: u8,
    pub custom: Option<&'static str>,
    pub size: u8,
    pub height: u8,
}
impl Default for Face {
    fn default() -> Self {
        Self {
            family: 0,
            custom: None,
            size: 13,
            height: 20,
        }
    }
}
// A custom family is kept separately from the stable numeric preset list.
// Copyable, interned names let Options stay Copy for the async snapshot writer.
static FONT_NAMES: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();

impl Face {
    // Persisted by position in workbench preferences. Append only.
    pub const FAMILIES: [&'static str; 8] = [
        "Consolas",
        "Cascadia Mono",
        "JetBrains Mono",
        "Courier New",
        "Lucida Console",
        "Source Code Pro",
        "Menlo",
        "DejaVu Sans Mono",
    ];
    pub(crate) fn custom_font(input: &str) -> Result<&'static str, String> {
        let name = input.trim();
        if name.is_empty() || name == "-" || name.len() > 128 || name.chars().any(char::is_control)
        {
            return Err("字体名称无效，最多 128 字节且不能含控制字符".into());
        }
        let names = FONT_NAMES.get_or_init(|| Mutex::new(Vec::new()));
        let mut names = names.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&known) = names.iter().find(|&&known| known == name) {
            return Ok(known);
        }
        let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
        names.push(name);
        Ok(name)
    }

    pub(crate) const TERMINAL: Self = Self {
        family: 1,
        custom: None,
        size: 14,
        height: 20,
    };
    pub(crate) fn for_pane(editor: bool) -> Self {
        if editor {
            Self::default()
        } else {
            Self::TERMINAL
        }
    }
    pub(crate) const COMPACT: Self = Self {
        family: 0,
        custom: None,
        size: 13,
        height: 15,
    };
    pub fn name(self) -> &'static str {
        if let Some(custom) = self.custom {
            return custom;
        }
        Self::FAMILIES
            .get(self.family as usize)
            .copied()
            .unwrap_or(Self::FAMILIES[0])
    }
    pub(crate) fn bounded(self) -> Self {
        let size = self.size.clamp(10, 30);
        let custom = self.custom.filter(|name| {
            !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
        });
        Self {
            family: if (self.family as usize) < Self::FAMILIES.len() {
                self.family
            } else {
                0
            },
            custom,
            size,
            height: self.height.clamp(size + 2, 48),
        }
    }
    #[cfg(test)]
    pub(crate) fn reset_zoom(&mut self, editor: bool) {
        *self = Self {
            family: self.family,
            custom: self.custom,
            ..Self::for_pane(editor)
        };
    }
    pub(crate) fn zoom(&mut self, delta: i8) {
        if delta != 0 {
            let size = self.size.saturating_add_signed(delta).clamp(10, 30);
            if size == self.size {
                return;
            }
            let scaled =
                ((f32::from(self.height) / f32::from(self.size.max(1))) * f32::from(size)).round();
            let floor = (f32::from(size) * 1.25).round();
            self.height = scaled.max(floor).clamp(f32::from(size + 2), 48.) as u8;
            self.size = size;
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Typography {
    pub auto_indent: bool,
    pub tab_width: usize,
    pub spaces: bool,
    pub numbers: bool,
    pub terminal: Face,
    pub editor: Face,
}
impl Default for Typography {
    fn default() -> Self {
        Self {
            auto_indent: true,
            tab_width: 4,
            spaces: true,
            numbers: true,
            terminal: Face::TERMINAL,
            editor: Face::default(),
        }
    }
}
impl Editor {
    pub(crate) fn typography(&self, mut ty: Typography) -> Typography {
        if ty.auto_indent
            && let Some((width, spaces)) = forge_editor::indent_for_path(self.origin.syntax_path())
        {
            ty.tab_width = width;
            ty.spaces = spaces;
        }
        ty
    }
}
impl Workspace {
    pub(crate) fn current_typography(&self) -> Typography {
        match self.tabs.get(self.active).map(|t| &t.content) {
            Some(Content::Code(ed)) => ed.typography(self.prefs.ty),
            _ => self.prefs.ty,
        }
    }
}
impl Options {
    pub(crate) fn motion_level(self) -> MotionLevel {
        if self.reduce_motion {
            MotionLevel::Reduced
        } else if self.rich_motion {
            MotionLevel::Rich
        } else {
            MotionLevel::Standard
        }
    }

    pub(crate) fn set_motion(&mut self, level: MotionLevel) {
        self.reduce_motion = level == MotionLevel::Reduced;
        self.rich_motion = level == MotionLevel::Rich;
    }

    // The v1 workspace bit positions are still used by later generations.
    // Rich motion is a separate record, never a shifted flag.
    pub(crate) fn flags(self) -> [bool; 5] {
        [
            self.hide_numbers,
            self.hide_status,
            self.reduce_motion,
            self.dense,
            self.hide_figure,
        ]
    }
    pub(super) fn toggle(&mut self, i: usize) {
        if i == 2 {
            self.rich_motion = false;
        }
        if let Some(b) = [
            &mut self.hide_numbers,
            &mut self.hide_status,
            &mut self.reduce_motion,
            &mut self.dense,
            &mut self.hide_figure,
        ]
        .get_mut(i)
        {
            **b = !**b;
        }
    }
    pub(super) fn decode(raw: &[u8]) -> Result<Self, String> {
        if raw.len() != 5 || raw.iter().any(|v| !matches!(v, b'0' | b'1')) {
            return Err("工作区偏好无效，已保留原文件".into());
        }
        // All workbench versions store absolute bits, independent of new-install defaults.
        Ok(Self {
            hide_numbers: raw[0] == b'1',
            hide_status: raw[1] == b'1',
            reduce_motion: raw[2] == b'1',
            dense: raw[3] == b'1',
            hide_figure: raw[4] == b'1',
            ..Self::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Face, MotionLevel, Options, system_reduce_motion};

    #[test]
    fn terminal_default_leading_and_proportional_zoom() {
        assert_eq!((Face::TERMINAL.size, Face::TERMINAL.height), (14, 20));
        let mut face = Face::TERMINAL;
        face.zoom(10);
        assert_eq!(face.size, 24);
        assert!(face.height >= (24.0_f32 * 1.25).round() as u8);
        assert_eq!(face.height, 34);
        face.zoom(6);
        assert_eq!(face.size, 30);
        assert!(face.height >= (30.0_f32 * 1.25).round() as u8);
        assert_eq!(face.height, 43);
        let mut compact = Face::COMPACT;
        compact.zoom(11);
        assert_eq!(compact.size, 24);
        assert_eq!(compact.height, 30);
        let _ = system_reduce_motion();
    }

    #[test]
    fn motion_levels_are_exclusive_and_do_not_renumber_the_workspace_flags() {
        let mut prefs = Options::default();
        assert_eq!(prefs.motion_level(), MotionLevel::Standard);
        assert!(!prefs.reduce_motion && !prefs.rich_motion);
        for level in [
            MotionLevel::Reduced,
            MotionLevel::Rich,
            MotionLevel::Standard,
            MotionLevel::Rich,
        ] {
            prefs.set_motion(level);
            prefs.set_motion(level);
            assert_eq!(prefs.motion_level(), level);
            assert_eq!(prefs.reduce_motion, level == MotionLevel::Reduced);
            assert_eq!(prefs.rich_motion, level == MotionLevel::Rich);
        }
        prefs.toggle(3);
        assert!(prefs.dense && prefs.rich_motion);
        prefs.toggle(2);
        assert_eq!(prefs.motion_level(), MotionLevel::Reduced);
        assert!(!prefs.rich_motion);
        assert_eq!(prefs.flags(), [true, false, true, true, true]);
    }

    #[test]
    fn workbench_flags_roundtrip() {
        assert!(Options::default().hide_numbers);
        assert!(!Options::decode(b"00001").unwrap().hide_numbers);
        for n in 0..32 {
            let b = [0, 1, 2, 3, 4].map(|i| if n & (1 << i) != 0 { b'1' } else { b'0' });
            let loaded = Options::decode(&b).unwrap();
            assert_eq!(loaded.flags(), b.map(|c| c == b'1'));
            assert!(!loaded.rich_motion);
        }
        assert!(Options::decode(b"01x00").is_err());
        assert!(Options::decode(b"111111").is_err());
    }
}
