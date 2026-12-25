//! Ctrl shortcuts map to the original router in a single lookup. No terminal
//! input, command lines or arbitrary actions are stored in the preferences.
use crate::layout;
use std::path::Path;

const FILE: &str = "shortcuts-v3";
const MAGIC: &str = "ForgeTerm/Shortcuts/3\n";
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
    shift: bool,
    alt: bool,
}

// Keep the UI order, stable storage IDs and existing dispatch keys together.
macro_rules! commands {
    ($(($name:literal, $id:literal, $key:literal, $shift:literal, $label:literal)),+ $(,)?) => {
        pub const COMMANDS: &[(&str, &str)] = &[$(($name, $label)),+];
        const IDS: [&str; COMMANDS.len()] = [$($id),+];
        const DEFAULTS: [Chord; COMMANDS.len()] =
            [$(Chord { key: $key, shift: $shift, alt: false }),+];
    };
}

commands![
    ("新建终端", "terminal", "t", true, "Ctrl+Shift+T"),
    ("打开文件", "open", "o", false, "Ctrl+O"),
    ("打开远程项目", "remote", "e", true, "Ctrl+Shift+E"),
    ("终端与代码", "peer", "j", true, "Ctrl+Shift+J"),
    ("快速切换标签", "switch", "p", true, "Ctrl+Shift+P"),
    ("显示或隐藏侧栏", "sidebar", "b", true, "Ctrl+Shift+B"),
    ("切换主题", "theme", "l", true, "Ctrl+Shift+L"),
    ("全文搜索", "search", "f", true, "Ctrl+Shift+F"),
    ("关闭标签", "close", "w", true, "Ctrl+Shift+W"),
    ("保存", "save", "s", false, "Ctrl+S"),
    ("另存副本", "save-copy", "s", true, "Ctrl+Shift+S"),
    ("下一个标签", "next", "tab", false, "Ctrl+Tab"),
    ("设置", "settings", ",", false, "Ctrl+,"),
    ("跳转到行", "goto", "g", false, "Ctrl+G"),
    ("查找并替换", "replace", "h", false, "Ctrl+H"),
    ("切换行注释", "comment", "/", false, "Ctrl+/"),
    ("放大字号", "zoom-in", "=", false, "Ctrl++"),
    ("缩小字号", "zoom-out", "-", false, "Ctrl+-"),
    ("还原字号", "zoom-reset", "0", false, "Ctrl+0"),
    ("代码缩略图", "minimap", "m", true, "Ctrl+Shift+M"),
];

impl Chord {
    fn new(key: &str, shift: bool, alt: bool) -> Option<Self> {
        // Normalize GPUI aliases, but never keep a slice of user input.
        const ASCII: &str = "abcdefghijklmnopqrstuvwxyz0123456789,";
        // Ctrl++ can arrive as Ctrl+Shift+= or an already translated '+'.
        if matches!(key, "=" | "+" | "plus" | "equal" | "equals" | "add") {
            return Some(Self {
                key: "=",
                shift: false,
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
        } else if let [b] = key.as_bytes() {
            let index = ASCII.find(b.to_ascii_lowercase() as char)?;
            &ASCII[index..index + 1]
        } else {
            return None;
        };
        Some(Self { key, shift, alt })
    }

    fn label(self) -> String {
        let mut s = String::from("Ctrl+");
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
        } else {
            s.push(self.key.as_bytes()[0].to_ascii_uppercase() as char);
        }
        s
    }

    fn reserved(self) -> Option<&'static str> {
        match (self.key, self.shift, self.alt) {
            ("tab" | "t" | "l" | "d", _, true) => Some("系统快捷键"),
            ("s", false, true) => Some("同步输入"),
            ("f", false, true) => Some("查找终端输出"),
            ("tab", true, _) => Some("反向切换"),
            ("c" | "v" | "z" | "y", _, _) => Some("复制、粘贴、撤销或重做"),
            ("a" | "x" | "f", false, false) => Some("编辑器操作"),
            ("d" | "u" | "r", false, false) => Some("终端或输入框操作"),
            ("n", true, false) => Some("显示或隐藏行号"),
            (key, false, false) if matches!(key.as_bytes(), [b'1'..=b'9']) => {
                Some("切换到指定标签")
            }
            _ => None,
        }
    }
}

// Only a legacy mapping that already uses a new default can leave an
// action unbound. Preserve that user's existing choice without data loss.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bindings([Option<Chord>; COMMANDS.len()]);

impl Default for Bindings {
    fn default() -> Self {
        Self(DEFAULTS.map(Some))
    }
}

impl Bindings {
    pub fn label(&self, index: usize) -> String {
        if index < COMMANDS.len() {
            self.0[index].map_or_else(|| "未设置".to_owned(), Chord::label)
        } else {
            String::new()
        }
    }

    /// Resolve a default command hint against the applied map. Static protocol
    /// labels and shortcuts outside the configurable set pass through unchanged.
    pub fn hint(&self, default: &'static str) -> std::borrow::Cow<'static, str> {
        if let Some(i) = COMMANDS.iter().position(|(_, key)| *key == default)
            && self.0[i] != Some(DEFAULTS[i])
        {
            return self.label(i).into();
        }
        default.into()
    }

    fn check(&self, index: usize, chord: Chord) -> Result<(), String> {
        if let Some(action) = chord.reserved() {
            return Err(format!("{} 已保留给{action}", chord.label()));
        }
        for (i, (name, _)) in COMMANDS.iter().enumerate() {
            if i != index && self.0[i] == Some(chord) {
                return Err(format!(
                    "{} 已用于「{name}」，请先更改该操作",
                    chord.label()
                ));
            }
        }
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
        DEFAULTS.get(index).ok_or(UNKNOWN)?;
        let chord = Chord::new(key, shift, alt)
            .ok_or("请按 Ctrl 加字母、数字、Tab、逗号、斜杠、加号或减号")?;
        self.check(index, chord)?;
        self.0[index] = Some(chord);
        Ok(())
    }

    pub fn reset(&mut self, index: usize) -> Result<(), String> {
        let chord = DEFAULTS.get(index).ok_or(UNKNOWN)?;
        self.check(index, *chord)?;
        self.0[index] = Some(*chord);
        Ok(())
    }

    /// A moved command's old chord must not fall through to the editor or PTY.
    /// Check active bindings first so exchanging two shortcuts is well defined.
    pub fn translate_for<'a>(
        &self,
        key: &'a str,
        shift: bool,
        alt: bool,
        editor: bool,
    ) -> Option<(&'a str, bool, bool)> {
        let original = Some((key, shift, alt));
        let Some(chord) = Chord::new(key, shift, alt) else {
            return original;
        };
        let mut moved = false;
        for (i, default) in DEFAULTS.iter().enumerate() {
            // Do not translate or swallow editor-only shortcuts in a PTY.
            // In particular, Ctrl+G and Ctrl+H must still reach the shell.
            if !editor
                && matches!(
                    IDS[i],
                    "goto" | "replace" | "comment" | "save" | "save-copy"
                )
            {
                continue;
            }
            if self.0[i] == Some(chord) {
                return Some((default.key, default.shift, default.alt));
            }
            moved |= *default == chord;
        }
        if moved { None } else { original }
    }

    fn encode(&self) -> String {
        self.encode_map(MAGIC, COMMANDS.len())
    }

    fn encode_map(&self, magic: &str, count: usize) -> String {
        let mut data = String::from(magic);
        for (i, id) in IDS.iter().enumerate().take(count) {
            data.push_str(id);
            data.push('\t');
            if let Some(chord) = self.0[i] {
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
        for (i, id) in IDS.iter().enumerate().take(count) {
            let (name, value) = lines
                .next()
                .and_then(|s| s.split_once('\t'))
                .ok_or(INVALID)?;
            if name != *id {
                return Err(INVALID.into());
            }
            if value == "-" && i >= LEGACY_COUNT {
                result.0[i] = None;
                continue;
            }
            let key = value.strip_prefix("Ctrl+").ok_or(INVALID)?;
            let shift = key.starts_with("Shift+");
            let key = key.strip_prefix("Shift+").unwrap_or(key);
            let alt = key.starts_with("Alt+");
            let key = key.strip_prefix("Alt+").unwrap_or(key);
            let chord = Chord::new(key, shift, alt).ok_or(INVALID)?;
            if legacy_v1 && matches!(chord.key, "=" | "-" | "/") {
                return Err(INVALID.into());
            }
            result.0[i] = Some(chord);
        }
        if count < COMMANDS.len() {
            let (old, added) = result.0.split_at_mut(count);
            for chord in added {
                if old.contains(chord) {
                    *chord = None;
                }
            }
        }
        // Validate only the complete map. Intermediate defaults can conflict
        // with a valid swap saved by the user.
        for (i, chord) in result.0.iter().enumerate() {
            if let Some(chord) = chord {
                result.check(i, *chord).map_err(|_| INVALID)?;
            }
        }
        if result.encode_map(magic, count) != text {
            return Err(INVALID.into());
        }
        Ok(result)
    }

    fn read_at(dir: &Path) -> Result<Self, String> {
        let path = dir.join(FILE);
        layout::inspect(&path, true, true)?;
        if let Some(bytes) = layout::read_bytes(&path)? {
            return Self::decode(&bytes);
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
}
