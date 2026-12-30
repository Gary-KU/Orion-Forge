//! Read v1 through v6 as migration sources. Write v7 only when preferences change.
//! A damaged newer generation must never fall back to an older file.
use super::{Face, Options, Typography, layout};
use crate::ambience;
use std::{
    path::{Path, PathBuf},
    str::FromStr,
};

const OLD: &str = "workbench-v1";
const V2: &str = "workbench-v2";
const V3: &str = "workbench-v3";
const V4: &str = "workbench-v4";
const V5: &str = "workbench-v5";
const V6: &str = "workbench-v6";
const V7: &str = "workbench-v7";
const FILE: &str = "workbench-v8";
const INVALID: &str = "工作区偏好无效或版本不兼容，已保留原文件";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Version {
    V2,
    V3,
    V4,
    V5,
    V6,
    V7,
    V8,
}

impl Version {
    fn magic(self) -> &'static str {
        match self {
            Self::V2 => "ForgeTerm/Workbench/2",
            Self::V3 => "ForgeTerm/Workbench/3",
            Self::V4 => "ForgeTerm/Workbench/4",
            Self::V5 => "ForgeTerm/Workbench/5",
            Self::V6 => "ForgeTerm/Workbench/6",
            Self::V7 => "ForgeTerm/Workbench/7",
            Self::V8 => "ForgeTerm/Workbench/8",
        }
    }
}

pub(super) fn directory() -> Result<PathBuf, String> {
    let dir = layout::config_directory()?;
    layout::inspect(&dir, false, true)?;
    if !dir.try_exists().map_err(|e| e.to_string())? {
        let _guard = layout::lock(&dir, true)?;
    }
    layout::check_directory(&dir)?;
    Ok(dir)
}

fn read(dir: &Path, file: &str) -> Result<Option<Vec<u8>>, String> {
    let path = dir.join(file);
    layout::inspect(&path, true, true)?;
    layout::read_bytes(&path)
}

// Keep audio independent of the v1–v4 typography migration. Opening an old
// workspace is silent and never rewrites it. Focus sessions are transient.
const AUDIO_FILE: &str = "ambience-v1";
const AUDIO_HEADER: &[u8] = b"ForgeTerm/Ambience/1\n";
const BAD_AUDIO: &str = "声音设置无效，已保留原文件并关闭声音";
impl ambience::Preferences {
    fn load_at(dir: &Path) -> Result<(Self, Option<Vec<u8>>), String> {
        let Some(bytes) = read(dir, AUDIO_FILE)? else {
            return Ok((Self::default(), None));
        };
        if bytes.len() > 1024 {
            return Err(BAD_AUDIO.into());
        }
        let p: Self = serde_json::from_slice(bytes.strip_prefix(AUDIO_HEADER).ok_or(BAD_AUDIO)?)
            .map_err(|_| BAD_AUDIO)?;
        if !p.valid() {
            return Err(BAD_AUDIO.into());
        }
        Ok((p, Some(bytes)))
    }
    pub(crate) fn read() -> Result<Self, String> {
        Self::load_at(&layout::config_directory()?).map(|(p, _)| p)
    }
    pub(crate) fn save(self, expected: Self) -> Result<(), String> {
        self.save_at(&layout::config_directory()?, expected)
    }
    fn save_at(self, dir: &Path, expected: Self) -> Result<(), String> {
        if !self.valid() {
            return Err(BAD_AUDIO.into());
        }
        let _guard = layout::lock(dir, true)?;
        let (current, bytes) = Self::load_at(dir)?;
        if current == self {
            return Ok(());
        }
        if current != expected {
            return Err("其他窗口已更新声音设置，未覆盖".into());
        }
        let mut next = AUDIO_HEADER.to_vec();
        serde_json::to_writer(&mut next, &self).map_err(|_| BAD_AUDIO)?;
        layout::commit(dir, AUDIO_FILE, bytes.as_deref(), &next)
    }
}

fn flag(v: &str) -> Result<bool, String> {
    match v {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(INVALID.into()),
    }
}
fn number<T: FromStr>(v: &str) -> Result<T, String> {
    v.parse().map_err(|_| INVALID.into())
}
fn fields<'a, const N: usize>(
    lines: &mut std::str::Lines<'a>,
    name: &str,
) -> Result<[&'a str; N], String> {
    let mut columns = lines.next().ok_or(INVALID)?.split('\t');
    if columns.next() != Some(name) {
        return Err(INVALID.into());
    }
    let values = std::array::from_fn(|_| columns.next().unwrap_or_default());
    if columns.next().is_some() || values.contains(&"") {
        return Err(INVALID.into());
    }
    Ok(values)
}
fn face([family, size, height]: [&str; 3]) -> Result<Face, String> {
    let face = Face {
        family: number(family)?,
        custom: None,
        size: number(size)?,
        height: number(height)?,
    };
    if face != face.bounded() {
        return Err(INVALID.into());
    }
    Ok(face)
}

impl Options {
    fn encode(self) -> String {
        self.encode_version(Version::V8)
    }
    fn encode_version(self, version: Version) -> String {
        let flags: String = self
            .flags()
            .map(|v| if v { '1' } else { '0' })
            .into_iter()
            .collect();
        let t = self.ty.terminal;
        let e = self.ty.editor;
        let mut record = format!(
            concat!(
                "{}\nworkspace\t{}\t{}\n",
                "terminal\t{}\t{}\t{}\t{}\t{}\n",
                "editor\t{}\t{}\t{}\t{}\t{}\n",
                "ft-tab\t{}\n",
                "terminal-face\t{}\t{}\t{}\n",
                "editor-face\t{}\t{}\t{}\n"
            ),
            version.magic(),
            flags,
            u8::from(self.restore),
            self.shell,
            self.cursor,
            self.history,
            u8::from(self.auto_copy),
            u8::from(self.right_paste),
            self.ty.tab_width,
            u8::from(self.ty.spaces),
            u8::from(self.ty.numbers),
            u8::from(self.wrap),
            u8::from(self.crlf),
            u8::from(self.ft_tab),
            t.family,
            t.size,
            t.height,
            e.family,
            e.size,
            e.height,
        );
        if version != Version::V2 {
            record.push_str(if self.ty.auto_indent {
                "indent-auto\t1\n"
            } else {
                "indent-auto\t0\n"
            });
        }
        if matches!(
            version,
            Version::V4 | Version::V5 | Version::V6 | Version::V7 | Version::V8
        ) {
            record.push_str(if self.rich_motion {
                "rich-motion\t1\n"
            } else {
                "rich-motion\t0\n"
            });
        }
        if matches!(
            version,
            Version::V5 | Version::V6 | Version::V7 | Version::V8
        ) {
            let hex = |v: Option<u32>| v.map_or_else(|| "-".to_owned(), |c| format!("{c:06X}"));
            record.push_str(&format!(
                "terminal-custom\t{}\neditor-custom\t{}\nselection-bg\t{}\nselection-fg\t{}\n",
                t.custom.unwrap_or("-"),
                e.custom.unwrap_or("-"),
                hex(self.selection.bg),
                hex(self.selection.fg),
            ));
            if matches!(version, Version::V6 | Version::V7 | Version::V8) {
                record.push_str(&format!(
                    "terminal-numbers\t{}\n",
                    u8::from(self.terminal_numbers),
                ));
            }
        }
        if matches!(version, Version::V7 | Version::V8) {
            record.push_str(&format!("glass\t{}\n", u8::from(self.glass)));
        }
        if version == Version::V8 {
            record.push_str(&format!(
                concat!(
                    "terminal-timestamps\t{}\n",
                    "editor-extras\t{}\t{}\t{}\t{}\n",
                    "weather-feedback\t{}\n",
                    "fast-save\t{}\n",
                    "panels\t{}\t{}\t{}\n",
                ),
                u8::from(self.terminal_timestamps),
                u8::from(self.minimap),
                u8::from(self.code_folding),
                u8::from(self.indent_guides),
                u8::from(self.rainbow_brackets),
                u8::from(self.weather_feedback),
                u8::from(self.fast_save),
                u8::from(self.hide_sidebar),
                self.sidebar_width,
                self.right_panel,
            ));
            if self.auto_reveal != 1 {
                record.push_str(&format!("auto-reveal\t{}\n", self.auto_reveal));
            }
            if self.platform_hints {
                record.push_str("platform-hints\t1\n");
            }
        }
        record
    }

    fn decode_record(bytes: &[u8], version: Version) -> Result<Self, String> {
        if bytes.len() > 2048 {
            return Err(INVALID.into());
        }
        let data = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        let mut lines = data.lines();
        if lines.next() != Some(version.magic()) {
            return Err(INVALID.into());
        }
        let [flags, restore] = fields(&mut lines, "workspace")?;
        let [shell, cursor, history, auto_copy, right_paste] = fields(&mut lines, "terminal")?;
        let [tab, spaces, numbers, wrap, crlf] = fields(&mut lines, "editor")?;
        let [ft_tab] = fields(&mut lines, "ft-tab")?;
        let mut prefs = Self {
            restore: flag(restore)?,
            shell: number(shell)?,
            cursor: number(cursor)?,
            history: number(history)?,
            auto_copy: flag(auto_copy)?,
            right_paste: flag(right_paste)?,
            wrap: flag(wrap)?,
            crlf: flag(crlf)?,
            ft_tab: flag(ft_tab)?,
            ty: Typography {
                auto_indent: false,
                tab_width: number(tab)?,
                spaces: flag(spaces)?,
                numbers: flag(numbers)?,
                terminal: face(fields(&mut lines, "terminal-face")?)?,
                editor: face(fields(&mut lines, "editor-face")?)?,
            },
            ..Self::decode(flags.as_bytes())?
        };
        prefs.ty.auto_indent = if version == Version::V2 {
            // v2 did not distinguish untouched controls from an explicit
            // four-space default. Preserve every non-default combination.
            prefs.ty.tab_width == 4 && prefs.ty.spaces
        } else {
            let [automatic] = fields(&mut lines, "indent-auto")?;
            flag(automatic)?
        };
        if matches!(
            version,
            Version::V4 | Version::V5 | Version::V6 | Version::V7 | Version::V8
        ) {
            let [rich] = fields(&mut lines, "rich-motion")?;
            prefs.rich_motion = flag(rich)?;
        }
        if matches!(
            version,
            Version::V5 | Version::V6 | Version::V7 | Version::V8
        ) {
            let name = |raw: &str| -> Result<Option<&'static str>, String> {
                if raw == "-" {
                    Ok(None)
                } else {
                    Face::custom_font(raw)
                        .map(Some)
                        .map_err(|_| INVALID.to_owned())
                }
            };
            let [terminal] = fields(&mut lines, "terminal-custom")?;
            let [editor] = fields(&mut lines, "editor-custom")?;
            let [bg] = fields(&mut lines, "selection-bg")?;
            let [fg] = fields(&mut lines, "selection-fg")?;
            prefs.ty.terminal.custom = name(terminal)?;
            prefs.ty.editor.custom = name(editor)?;
            let color = |raw: &str| -> Result<Option<u32>, String> {
                if raw == "-" {
                    Ok(None)
                } else {
                    crate::appearance::hex_color(raw)
                        .map(Some)
                        .map_err(|_| INVALID.to_owned())
                }
            };
            prefs.selection = crate::appearance::SelectionColors {
                bg: color(bg)?,
                fg: color(fg)?,
            };
            if matches!(version, Version::V6 | Version::V7 | Version::V8) {
                let [terminal_numbers] = fields(&mut lines, "terminal-numbers")?;
                prefs.terminal_numbers = flag(terminal_numbers)?;
            }
        }
        if matches!(version, Version::V7 | Version::V8) {
            let [glass] = fields(&mut lines, "glass")?;
            prefs.glass = flag(glass)?;
        }
        if version == Version::V8 {
            let [terminal_timestamps] = fields(&mut lines, "terminal-timestamps")?;
            let [minimap, folding, guides, brackets] = fields(&mut lines, "editor-extras")?;
            let [weather_feedback] = fields(&mut lines, "weather-feedback")?;
            let [fast_save] = fields(&mut lines, "fast-save")?;
            let [hide_sidebar, sidebar_width, right_panel] = fields(&mut lines, "panels")?;
            prefs.terminal_timestamps = flag(terminal_timestamps)?;
            prefs.minimap = flag(minimap)?;
            prefs.code_folding = flag(folding)?;
            prefs.indent_guides = flag(guides)?;
            prefs.rainbow_brackets = flag(brackets)?;
            prefs.weather_feedback = flag(weather_feedback)?;
            prefs.fast_save = flag(fast_save)?;
            prefs.hide_sidebar = flag(hide_sidebar)?;
            prefs.sidebar_width = number(sidebar_width)?;
            prefs.right_panel = number(right_panel)?;
            if lines
                .clone()
                .next()
                .is_some_and(|line| line.starts_with("auto-reveal\t"))
            {
                let [auto_reveal] = fields(&mut lines, "auto-reveal")?;
                prefs.auto_reveal = number(auto_reveal)?;
            }
            if lines
                .clone()
                .next()
                .is_some_and(|line| line.starts_with("platform-hints\t"))
            {
                let [platform_hints] = fields(&mut lines, "platform-hints")?;
                prefs.platform_hints = flag(platform_hints)?;
            }
        }
        if (prefs.rich_motion && prefs.reduce_motion)
            || prefs.shell > 4
            || prefs.cursor > 2
            || prefs.right_panel > 2
            || prefs.auto_reveal > 2
            || !(252..=532).contains(&prefs.sidebar_width)
            || !matches!(prefs.history, 2_000 | 10_000 | 50_000)
            || !matches!(prefs.ty.tab_width, 2 | 4 | 8)
            || prefs.encode_version(version) != data
        {
            return Err(INVALID.into());
        }
        Ok(prefs)
    }

    fn apply_legacy_right_panel(dir: &Path, value: &mut Self) {
        if let Ok(Some(raw)) = read(dir, "workspace-columns-v1") {
            if raw == b"ForgeTerm/Columns/1\nthree\n" {
                value.right_panel = 2;
            } else if raw == b"ForgeTerm/Columns/1\ntwo\n" {
                value.right_panel = 1;
            }
        }
    }

    fn load_at(dir: &Path) -> Result<(Self, Option<Vec<u8>>), String> {
        if let Some(bytes) = read(dir, FILE)? {
            let value = Self::decode_record(&bytes, Version::V8)?;
            return Ok((value, Some(bytes)));
        }
        for (name, version) in [
            (V7, Version::V7),
            (V6, Version::V6),
            (V5, Version::V5),
            (V4, Version::V4),
            (V3, Version::V3),
            (V2, Version::V2),
        ] {
            if let Some(bytes) = read(dir, name)? {
                let mut value = Self::decode_record(&bytes, version)?;
                Self::apply_legacy_right_panel(dir, &mut value);
                return Ok((value, None));
            }
        }
        let mut value = read(dir, OLD)?
            .as_deref()
            .map(Self::decode)
            .transpose()?
            .unwrap_or_default();
        Self::apply_legacy_right_panel(dir, &mut value);
        Ok((value, None))
    }

    pub fn read() -> Result<Self, String> {
        Self::load_at(&layout::config_directory()?).map(|(value, _)| value)
    }
    #[cfg(test)]
    fn save_at(self, dir: &Path, baseline: Option<Typography>) -> Result<Self, String> {
        self.write_at(dir, baseline, None)
    }
    fn write_at(
        mut self,
        dir: &Path,
        baseline: Option<Typography>,
        expected: Option<Self>,
    ) -> Result<Self, String> {
        let _guard = layout::lock(dir, true)?;
        let (current, before) = Self::load_at(dir)?;
        // Ctrl+/- changes only the running window. Applying a different
        // setting must not make an untouched temporary zoom permanent.
        if let Some(initial) = baseline {
            if self.ty.terminal == initial.terminal {
                self.ty.terminal = current.ty.terminal;
            }
            if self.ty.editor == initial.editor {
                self.ty.editor = current.ty.editor;
            }
        }
        if before.is_some() && current == self {
            return Ok(self);
        }
        if expected.is_some_and(|expected| expected != current) {
            return Err("其他窗口已更改工作区偏好，已保留磁盘设置，请重新打开程序".into());
        }
        let bytes = self.encode();
        Self::decode_record(bytes.as_bytes(), Version::V8)?;
        layout::commit(dir, FILE, before.as_deref(), bytes.as_bytes())?;
        Ok(self)
    }
    pub(super) fn save(self, baseline: Option<Typography>, expected: Self) -> Result<Self, String> {
        self.write_at(&layout::config_directory()?, baseline, Some(expected))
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
    fn glass_is_opt_in_for_existing_workspaces() {
        let prefs = Options {
            terminal_numbers: true,
            ..Options::default()
        };
        let old = prefs.encode_version(Version::V6);
        let migrated = Options::decode_record(old.as_bytes(), Version::V6).unwrap();
        assert!(migrated.terminal_numbers && !migrated.glass);
        let enabled = Options {
            glass: true,
            ..migrated
        };
        assert_eq!(
            Options::decode_record(enabled.encode_version(Version::V7).as_bytes(), Version::V7)
                .unwrap(),
            enabled
        );
        let v8 = Options {
            terminal_timestamps: true,
            minimap: false,
            code_folding: false,
            indent_guides: false,
            rainbow_brackets: false,
            weather_feedback: false,
            fast_save: false,
            hide_sidebar: true,
            sidebar_width: 340,
            right_panel: 0,
            ..enabled
        };
        assert_eq!(
            Options::decode_record(v8.encode().as_bytes(), Version::V8).unwrap(),
            v8
        );
    }

    #[test]
    fn autosave_rejects_a_stale_window_without_persisting_temporary_zoom() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let old = Options::default();
        let mut changed = old;
        changed.wrap = !changed.wrap;
        changed.ty.editor.zoom(1);
        let saved = changed.write_at(&dir, Some(changed.ty), Some(old)).unwrap();
        assert_eq!(saved.ty.editor, old.ty.editor);
        assert_eq!(saved.wrap, changed.wrap);
        let stale = Options {
            dense: !old.dense,
            ..old
        };
        assert!(stale.write_at(&dir, Some(old.ty), Some(old)).is_err());
        assert_eq!(Options::load_at(&dir).unwrap().0, saved);
    }

    #[test]
    fn silent_legacy_audio_and_atomic_conflict_protection() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let empty = ambience::Preferences::default();
        assert_eq!(ambience::Preferences::load_at(&dir).unwrap(), (empty, None));
        assert!(!empty.success && !empty.failure && !empty.enabled.contains(&true));
        let mut p = empty;
        p.minutes = 37;
        p.break_minutes = 8;
        p.success = true;
        p.toggle(2).unwrap();
        p.toggle(4).unwrap();
        assert!(p.toggle(0).is_err());
        p.save_at(&dir, empty).unwrap();
        assert!(empty.save_at(&dir, empty).is_err());
        assert_eq!(ambience::Preferences::load_at(&dir).unwrap().0, p);
        p.master = 101;
        assert!(!p.valid());
        let file = dir.join(AUDIO_FILE);
        // Legacy ambience-v1 records without `cue_style` default cleanly to Marimba.
        fs::write(
            &file,
            b"ForgeTerm/Ambience/1\n{\"enabled\":[false,false,false,false,false],\"volume\":[55,55,55,55,55],\"master\":40,\"muted\":false,\"success\":true,\"failure\":false,\"minutes\":25}",
        )
        .unwrap();
        let legacy = ambience::Preferences::load_at(&dir).unwrap().0;
        assert!(legacy.success && legacy.cue_style == ambience::CueStyle::Marimba);
        let mut old = serde_json::to_value(legacy).unwrap();
        old["focus_sound"] = true.into();
        old["focus_chime"] = false.into();
        let migrated: ambience::Preferences = serde_json::from_value(old).unwrap();
        assert_eq!(legacy, migrated);
        assert!(!serde_json::to_string(&migrated).unwrap().contains("focus_"));
        assert_eq!(legacy.break_minutes, 5);
        let mut wood = legacy;
        wood.cue_style = ambience::CueStyle::WoodStone;
        wood.save_at(&dir, legacy).unwrap();
        assert_eq!(
            ambience::Preferences::load_at(&dir).unwrap().0.cue_style,
            ambience::CueStyle::WoodStone
        );
        fs::write(&file, b"ForgeTerm/Ambience/2\n{}").unwrap();
        assert!(empty.save_at(&dir, empty).is_err());
        assert_eq!(fs::read(file).unwrap(), b"ForgeTerm/Ambience/2\n{}");
    }

    #[test]
    fn all_groups_round_trip_and_obey_bounds() {
        for (history, cursor, tab_width) in [(2_000, 0, 2), (10_000, 1, 4), (50_000, 2, 8)] {
            for shell in 0..=4 {
                let prefs = Options {
                    dense: true,
                    hide_figure: true,
                    ft_tab: true,
                    wrap: true,
                    restore: true,
                    auto_copy: true,
                    right_paste: true,
                    crlf: true,
                    history,
                    cursor,
                    shell,
                    ty: Typography {
                        auto_indent: shell % 2 == 0,
                        tab_width,
                        spaces: false,
                        numbers: false,
                        terminal: Face {
                            family: 1,
                            custom: None,
                            size: 10,
                            height: 12,
                        },
                        editor: Face {
                            family: 3,
                            custom: None,
                            size: 30,
                            height: 48,
                        },
                    },
                    glass: true,
                    terminal_timestamps: true,
                    minimap: false,
                    code_folding: false,
                    indent_guides: false,
                    rainbow_brackets: false,
                    weather_feedback: false,
                    fast_save: false,
                    hide_sidebar: true,
                    sidebar_width: 360,
                    right_panel: 2,
                    auto_reveal: (shell % 3),
                    ..Options::default()
                };
                assert_eq!(
                    Options::decode_record(prefs.encode().as_bytes(), Version::V8).unwrap(),
                    prefs
                );
            }
        }
        let valid = Options::default().encode();
        for bad in [
            valid.replace(Version::V7.magic(), "ForgeTerm/Workbench/8"),
            valid.replace("rich-motion\t0", "rich-motion\t2"),
            valid.replace("rich-motion\t0\n", ""),
            valid.replace("indent-auto\t1", "indent-auto\t2"),
            valid.replace("\t10000\t", "\t12345\t"),
            valid.replace("editor\t4", "editor\t3"),
            valid.replace("ft-tab\t0", "ft-tab\t2"),
            valid.replace("terminal\t0", "terminal\t5"),
            valid.replace("terminal-face\t1", "terminal-face\t9"),
            valid.replace("selection-bg\t-\n", "selection-bg\tGGGGGG\n"),
            valid.replace("terminal-custom\t-\n", "terminal-custom\t\n"),
            valid.replace("\t14\t20", "\t14\t15"),
            valid.replace("\t13\t20", "\t13\t14"),
            valid.replace("\t13\t20", "\t0\t20"),
            valid.trim_end().to_owned(),
            format!("{valid}extra\n"),
        ] {
            assert!(
                Options::decode_record(bad.as_bytes(), Version::V7).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn v3_motion_and_other_preferences_survive_migration_and_subsequent_saves() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let legacy = dir.join(V3);
        let current = dir.join(FILE);
        let mut prior = Options {
            hide_status: true,
            reduce_motion: true,
            dense: true,
            ft_tab: true,
            history: 50_000,
            ..Default::default()
        };
        prior.ty.terminal = Face::COMPACT;
        prior.ty.auto_indent = false;
        let bytes = prior.encode_version(Version::V3);
        fs::write(&legacy, &bytes).unwrap();
        let (mut prefs, previous) = Options::load_at(&dir).unwrap();
        assert_eq!(prefs, prior);
        assert!(!prefs.rich_motion && previous.is_none() && !current.exists());
        prefs.save_at(&dir, None).unwrap();
        assert_eq!(Options::load_at(&dir).unwrap().0, prior);
        let baseline = prefs.ty;
        prefs.reduce_motion = false;
        prefs.rich_motion = true;
        prefs.ty.editor.zoom(1);
        prefs.save_at(&dir, Some(baseline)).unwrap();
        assert_eq!(Options::load_at(&dir).unwrap().0, prefs);
        let baseline = prefs.ty;
        prefs.wrap = true;
        prefs.ty.terminal = Face::TERMINAL;
        prefs.save_at(&dir, Some(baseline)).unwrap();
        assert_eq!(Options::load_at(&dir).unwrap().0, prefs);
        assert_eq!(fs::read_to_string(&legacy).unwrap(), bytes);
        assert_eq!(fs::read_to_string(&current).unwrap(), prefs.encode());
        prefs.reduce_motion = true;
        let conflict = prefs.encode();
        assert!(prefs.save_at(&dir, None).is_err());
        fs::write(&current, &conflict).unwrap();
        assert!(Options::load_at(&dir).is_err());
        assert!(prior.save_at(&dir, None).is_err());
        assert_eq!(fs::read_to_string(current).unwrap(), conflict);
    }

    #[test]
    fn damaged_v3_never_falls_back_to_v2_or_creates_v4() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let prefs = Options::default();
        fs::write(dir.join(V2), prefs.encode_version(Version::V2)).unwrap();
        fs::write(dir.join(V3), b"broken").unwrap();
        assert!(Options::load_at(&dir).is_err());
        assert!(prefs.save_at(&dir, None).is_err());
        assert_eq!(fs::read(dir.join(V3)).unwrap(), b"broken");
        assert!(!dir.join(FILE).exists());
    }

    #[test]
    fn compact_and_custom_fonts_roundtrip_without_renumbering_existing_families() {
        assert_eq!(
            &Face::FAMILIES[..4],
            &["Consolas", "Cascadia Mono", "JetBrains Mono", "Courier New"]
        );
        for family in 0..Face::FAMILIES.len() {
            let custom = Face {
                family: family as u8,
                custom: None,
                size: 17,
                height: 22,
            };
            for (terminal, editor) in [(Face::COMPACT, custom), (custom, Face::COMPACT)] {
                let mut options = Options::default();
                options.ty.terminal = terminal;
                options.ty.editor = editor;
                let stored = options.encode();
                assert_eq!(
                    Options::decode_record(stored.as_bytes(), Version::V8).unwrap(),
                    options
                );
            }
        }
    }

    #[test]
    fn custom_fonts_and_selection_colors_roundtrip_and_v4_migrates() {
        let editor_font = Face::custom_font("JetBrains Mono NL").unwrap();
        let terminal_font = Face::custom_font("Fira Code").unwrap();
        let mut options = Options::default();
        options.ty.editor.custom = Some(editor_font);
        options.ty.terminal.custom = Some(terminal_font);
        options.selection = crate::appearance::SelectionColors {
            bg: Some(0x123456),
            fg: Some(0xABCDEF),
        };
        options.terminal_numbers = true;
        let stored = options.encode();
        assert!(stored.starts_with("ForgeTerm/Workbench/8\n"));
        assert!(stored.contains("terminal-numbers\t1\n"));
        assert_eq!(
            Options::decode_record(stored.as_bytes(), Version::V8).unwrap(),
            options
        );

        let mut legacy = Options::default();
        legacy.ty.editor.family = 2;
        let old = legacy.encode_version(Version::V4);
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        fs::write(dir.join(V4), &old).unwrap();
        let (loaded, previous) = Options::load_at(&dir).unwrap();
        assert_eq!(loaded, legacy);
        assert!(previous.is_none());
        assert!(!dir.join(FILE).exists());
        loaded.save_at(&dir, None).unwrap();
        assert_eq!(Options::load_at(&dir).unwrap().0, legacy);
        assert_eq!(fs::read(dir.join(V4)).unwrap(), old.as_bytes());
        assert!(dir.join(FILE).exists());
    }

    #[test]
    fn fresh_workbench_is_plain_and_saved_illustration_choices_are_absolute() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        assert!(Options::load_at(&dir).unwrap().0.hide_figure);
        assert!(!dir.join(FILE).exists());
        for hide_figure in [false, true] {
            let prefs = Options {
                hide_figure,
                ..Options::default()
            };
            for (file, version) in [
                (V2, Version::V2),
                (V3, Version::V3),
                (V7, Version::V7),
                (FILE, Version::V8),
            ] {
                let path = dir.join(file);
                let raw = prefs.encode_version(version);
                fs::write(&path, &raw).unwrap();
                assert_eq!(Options::load_at(&dir).unwrap().0.hide_figure, hide_figure);
                assert_eq!(fs::read_to_string(&path).unwrap(), raw);
                fs::remove_file(path).unwrap();
            }
        }
    }

    #[test]
    fn legacy_is_retained_and_neither_corrupt_file_is_replaced() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "ft-opts-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(0)
        ));
        fs::create_dir(&dir).unwrap();
        let old = dir.join(OLD);
        let new = dir.join(FILE);
        let mut prefs = Options::default();
        assert_eq!(Options::load_at(&dir).unwrap().0, prefs);
        fs::write(&old, b"01x00").unwrap();
        assert!(prefs.save_at(&dir, None).is_err());
        assert!(!new.exists());
        assert_eq!(fs::read(&old).unwrap(), b"01x00");
        fs::write(&old, b"10010").unwrap();
        prefs = Options::load_at(&dir).unwrap().0;
        assert!(prefs.hide_numbers && prefs.dense && !prefs.ft_tab && !prefs.hide_figure);
        assert_eq!(prefs.history, 10_000);
        prefs.ft_tab = true;
        prefs.ty.editor.size = 18;
        prefs.save_at(&dir, None).unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"10010");
        assert_eq!(Options::load_at(&dir).unwrap().0, prefs);
        {
            let _lock = layout::lock(&dir, false).unwrap();
            assert!(Options::default().save_at(&dir, None).is_err());
        }
        assert_eq!(Options::load_at(&dir).unwrap().0, prefs);
        let mut draft = prefs;
        draft.ty.editor.zoom(3);
        let initial = draft.ty;
        draft.ty.terminal.zoom(1);
        draft.wrap = true;
        draft.save_at(&dir, Some(initial)).unwrap();
        let saved = Options::load_at(&dir).unwrap().0;
        assert!(saved.wrap);
        assert_eq!(saved.ty.terminal, draft.ty.terminal);
        assert_eq!(saved.ty.editor, prefs.ty.editor);
        fs::write(&new, b"10000").unwrap();
        assert!(Options::load_at(&dir).is_err());
        assert!(prefs.save_at(&dir, None).is_err());
        assert_eq!(fs::read(&new).unwrap(), b"10000");
        for path in [old, new, dir.join("workspace.lock")] {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn explicit_v2_indentation_survives_migration_and_a_corrupt_v4_blocks_write() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "ft-indent-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(0)
        ));
        fs::create_dir(&dir).unwrap();
        let old = dir.join(V2);
        let new = dir.join(FILE);
        let mut prefs = Options::default();
        fs::write(&old, b"damaged").unwrap();
        assert!(prefs.save_at(&dir, None).is_err());
        assert!(!new.exists());
        assert_eq!(fs::read(&old).unwrap(), b"damaged");
        fs::write(&old, prefs.encode_version(Version::V2)).unwrap();
        assert!(Options::load_at(&dir).unwrap().0.ty.auto_indent);
        prefs.ty.spaces = false;
        prefs.ty.tab_width = 2;
        let previous = prefs.encode_version(Version::V2);
        fs::write(&old, &previous).unwrap();
        let (mut loaded, bytes) = Options::load_at(&dir).unwrap();
        assert!(bytes.is_none() && !loaded.ty.auto_indent);
        assert_eq!((loaded.ty.tab_width, loaded.ty.spaces), (2, false));
        loaded.ty.auto_indent = true;
        loaded.save_at(&dir, None).unwrap();
        assert_eq!(Options::load_at(&dir).unwrap().0, loaded);
        assert_eq!(fs::read_to_string(&old).unwrap(), previous);
        fs::write(&new, b"bad").unwrap();
        assert!(Options::load_at(&dir).is_err());
        assert!(loaded.save_at(&dir, None).is_err());
        assert_eq!(fs::read(&new).unwrap(), b"bad");
        for path in [old, new, dir.join("workspace.lock")] {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn zoom_keeps_family_and_valid_leading() {
        let mut face = Face {
            family: 1,
            ..Face::default()
        };
        face.zoom(i8::MAX);
        assert_eq!((face.size, face.height), (30, 46));
        face.zoom(i8::MIN);
        assert_eq!((face.size, face.height), (10, 15));
        face.reset_zoom(true);
        assert_eq!(
            (face.size, face.height, face.name()),
            (13, 20, "Cascadia Mono")
        );
        face = Face {
            family: 3,
            custom: None,
            size: 30,
            height: 48,
        };
        face.zoom(1);
        assert_eq!(face.height, 48);
    }
}
