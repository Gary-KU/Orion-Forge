//! Versioned, allowlisted display settings. No paths, commands, clipboard
//! policy, authentication, trust grants or machine-local session state.
use crate::{
    appearance::{Choice, Face, MotionLevel, Options},
    theme::Theme,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u16,
    #[serde(default)]
    appearance: Appearance,
    #[serde(default)]
    terminal: Terminal,
    #[serde(default)]
    editor: Editor,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Appearance {
    theme: Option<String>,
    motion: Option<MotionLevel>,
    dense: Option<bool>,
    glass: Option<bool>,
    weather_feedback: Option<bool>,
    show_status_bar: Option<bool>,
    selection: Option<SelectionConfig>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionConfig {
    background: Option<String>,
    foreground: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Font {
    family: String,
    size: u8,
    line_height: u8,
}
impl Font {
    fn face(self, editor: bool) -> Result<Face, String> {
        let family_name = self.family.trim();
        let (family, custom) = match Face::FAMILIES.iter().position(|&name| name == family_name) {
            Some(index) => (index as u8, None),
            None => (
                Face::for_pane(editor).family,
                Some(Face::custom_font(family_name)?),
            ),
        };
        let face = Face {
            family,
            custom,
            size: self.size,
            height: self.line_height,
        };
        if face != face.bounded() {
            return Err("字号须为 10–30，行高须在字号加 2 至 48 之间".into());
        }
        Ok(face)
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Cursor {
    Bar,
    Block,
    Underline,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Terminal {
    cursor: Option<Cursor>,
    font: Option<Font>,
    line_numbers: Option<bool>,
    timestamps: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Editor {
    font: Option<Font>,
    line_numbers: Option<bool>,
    word_wrap: Option<bool>,
    indent: Option<Indent>,
    terminal_numbers: Option<bool>,
    minimap: Option<bool>,
    code_folding: Option<bool>,
    indent_guides: Option<bool>,
    rainbow_brackets: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Indent {
    tab_width: usize,
    spaces: bool,
}

/// An omitted key is owned by the GUI. A font or indentation preset is
/// one setting, so no invalid size/leading pair can be created by merging.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layer {
    pub(super) theme: Option<Theme>,
    motion: Option<MotionLevel>,
    dense: Option<bool>,
    glass: Option<bool>,
    weather_feedback: Option<bool>,
    show_status_bar: Option<bool>,
    cursor: Option<u8>,
    terminal_font: Option<Face>,
    editor_font: Option<Face>,
    selection_bg: Option<Option<u32>>,
    selection_fg: Option<Option<u32>>,
    line_numbers: Option<bool>,
    word_wrap: Option<bool>,
    indent: Option<Indent>,
    terminal_numbers: Option<bool>,
    terminal_timestamps: Option<bool>,
    minimap: Option<bool>,
    code_folding: Option<bool>,
    indent_guides: Option<bool>,
    rainbow_brackets: Option<bool>,
}

fn selection_color(raw: &str) -> Result<Option<u32>, String> {
    let raw = raw.trim();
    if raw.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    crate::appearance::hex_color(raw).map(Some)
}

impl Layer {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let source = std::str::from_utf8(bytes).map_err(|_| "请使用 UTF-8 编码")?;
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let doc: Document = toml::from_str(source).map_err(|error| {
            // Parser messages can contain secrets from a wrongly pasted file.
            // Show the location, never excerpts or untrusted diagnostic text.
            let at = error.span().map_or(0, |s| s.start.min(source.len()));
            let line = 1 + source.as_bytes()[..at]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            format!("请检查第 {line} 行的格式、字段或类型")
        })?;
        if doc.version != 1 {
            return Err("仅支持 version = 1".into());
        }
        let a = doc.appearance;
        let theme = a
            .theme
            .map(|name| {
                Theme::ALL
                    .into_iter()
                    .find(|t| t.name() == name)
                    .ok_or("appearance.theme 须为内置主题英文名")
            })
            .transpose()?;
        if doc
            .editor
            .indent
            .is_some_and(|i| !matches!(i.tab_width, 2 | 4 | 8))
        {
            return Err("editor.indent.tab_width 须为 2、4 或 8".into());
        }
        if let (Some(term), Some(ed)) = (doc.terminal.line_numbers, doc.editor.terminal_numbers)
            && term != ed
        {
            return Err("terminal.line_numbers 与 editor.terminal_numbers 取值冲突".into());
        }
        Ok(Self {
            theme,
            motion: a.motion,
            dense: a.dense,
            glass: a.glass,
            weather_feedback: a.weather_feedback,
            show_status_bar: a.show_status_bar,
            cursor: doc.terminal.cursor.map(|c| match c {
                Cursor::Bar => 0,
                Cursor::Block => 1,
                Cursor::Underline => 2,
            }),
            terminal_font: doc.terminal.font.map(|f| f.face(false)).transpose()?,
            editor_font: doc.editor.font.map(|f| f.face(true)).transpose()?,
            selection_bg: a
                .selection
                .as_ref()
                .and_then(|s| s.background.as_deref())
                .map(selection_color)
                .transpose()?,
            selection_fg: a
                .selection
                .as_ref()
                .and_then(|s| s.foreground.as_deref())
                .map(selection_color)
                .transpose()?,
            line_numbers: doc.editor.line_numbers,
            word_wrap: doc.editor.word_wrap,
            indent: doc.editor.indent,
            terminal_numbers: doc.terminal.line_numbers.or(doc.editor.terminal_numbers),
            terminal_timestamps: doc.terminal.timestamps,
            minimap: doc.editor.minimap,
            code_folding: doc.editor.code_folding,
            indent_guides: doc.editor.indent_guides,
            rainbow_brackets: doc.editor.rainbow_brackets,
        })
    }

    pub(super) fn manages(self, choice: Choice) -> bool {
        match choice {
            Choice::Theme(_) => self.theme.is_some(),
            Choice::Motion(_) | Choice::Option(2) => self.motion.is_some(),
            Choice::Option(1) => self.show_status_bar.is_some(),
            Choice::Option(3) => self.dense.is_some(),
            Choice::Glass => self.glass.is_some(),
            Choice::WeatherFeedback => self.weather_feedback.is_some(),
            Choice::Cursor(_) => self.cursor.is_some(),
            Choice::Face(false, _)
            | Choice::FontEdit(false)
            | Choice::FontCommit(false)
            | Choice::FontReset(false) => self.terminal_font.is_some(),
            Choice::Face(true, _)
            | Choice::FontEdit(true)
            | Choice::FontCommit(true)
            | Choice::FontReset(true) => self.editor_font.is_some(),
            Choice::SelectionEdit(crate::appearance::SelectionPart::Background)
            | Choice::SelectionCommit(crate::appearance::SelectionPart::Background)
            | Choice::SelectionSet(crate::appearance::SelectionPart::Background, _) => {
                self.selection_bg.is_some()
            }
            Choice::SelectionEdit(crate::appearance::SelectionPart::Foreground)
            | Choice::SelectionCommit(crate::appearance::SelectionPart::Foreground)
            | Choice::SelectionSet(crate::appearance::SelectionPart::Foreground, _) => {
                self.selection_fg.is_some()
            }
            Choice::Wrap => self.word_wrap.is_some(),
            Choice::Numbers => self.line_numbers.is_some(),
            Choice::TerminalNumbers => self.terminal_numbers.is_some(),
            Choice::TerminalTimestamps => self.terminal_timestamps.is_some(),
            Choice::Minimap => self.minimap.is_some(),
            Choice::CodeFolding => self.code_folding.is_some(),
            Choice::IndentGuides => self.indent_guides.is_some(),
            Choice::RainbowBrackets => self.rainbow_brackets.is_some(),
            Choice::AutoIndent | Choice::Spaces | Choice::TabWidth(_) => self.indent.is_some(),
            _ => false,
        }
    }

    /// With no base, apply TOML. With a base, restore just the keys it owned.
    /// The same field list controls removal and projection for GUI autosave.
    pub(super) fn merge(self, p: &mut Options, base: Option<Options>) {
        if let Some(v) = self.motion {
            p.set_motion(base.map_or(v, Options::motion_level));
        }
        if let Some(v) = self.dense {
            p.dense = base.map_or(v, |b| b.dense);
        }
        if let Some(v) = self.glass {
            p.glass = base.map_or(v, |b| b.glass);
        }
        if let Some(v) = self.weather_feedback {
            p.weather_feedback = base.map_or(v, |b| b.weather_feedback);
        }
        if let Some(v) = self.show_status_bar {
            p.hide_status = base.map_or(!v, |b| b.hide_status);
        }
        if let Some(v) = self.cursor {
            p.cursor = base.map_or(v, |b| b.cursor);
        }
        if let Some(v) = self.terminal_font {
            p.ty.terminal = base.map_or(v, |b| b.ty.terminal);
        }
        if let Some(v) = self.editor_font {
            p.ty.editor = base.map_or(v, |b| b.ty.editor);
        }
        if let Some(v) = self.selection_bg {
            p.selection.bg = base.map_or(v, |b| b.selection.bg);
        }
        if let Some(v) = self.selection_fg {
            p.selection.fg = base.map_or(v, |b| b.selection.fg);
        }
        if let Some(v) = self.line_numbers {
            p.ty.numbers = base.map_or(v, |b| b.ty.numbers);
        }
        if let Some(v) = self.terminal_numbers {
            p.terminal_numbers = base.map_or(v, |b| b.terminal_numbers);
        }
        if let Some(v) = self.terminal_timestamps {
            p.terminal_timestamps = base.map_or(v, |b| b.terminal_timestamps);
        }
        if let Some(v) = self.word_wrap {
            p.wrap = base.map_or(v, |b| b.wrap);
        }
        if let Some(v) = self.minimap {
            p.minimap = base.map_or(v, |b| b.minimap);
        }
        if let Some(v) = self.code_folding {
            p.code_folding = base.map_or(v, |b| b.code_folding);
        }
        if let Some(v) = self.indent_guides {
            p.indent_guides = base.map_or(v, |b| b.indent_guides);
        }
        if let Some(v) = self.rainbow_brackets {
            p.rainbow_brackets = base.map_or(v, |b| b.rainbow_brackets);
        }
        if let Some(v) = self.indent {
            p.ty.auto_indent = base.is_some_and(|b| b.ty.auto_indent);
            p.ty.tab_width = base.map_or(v.tab_width, |b| b.ty.tab_width);
            p.ty.spaces = base.map_or(v.spaces, |b| b.ty.spaces);
        }
    }
}
