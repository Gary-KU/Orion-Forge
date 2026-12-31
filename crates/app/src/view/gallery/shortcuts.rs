//! Shortcut search matching for the unified settings sheet.
use crate::bindings::Bindings;

fn matches_shortcut_command(query: &str, name: &str, binding: &str, aliases: &str) -> bool {
    let query = query.trim().replace('＋', "+").to_ascii_lowercase();
    if query.is_empty() {
        return false;
    }
    if (query == "+" || query.ends_with("++")) && !binding.ends_with('+') {
        return false;
    }
    let keys = binding.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    let split = |c: char| c.is_whitespace() || c == '+';
    let mut matched_token = false;
    for part in query.split(split).filter(|s| !s.is_empty()) {
        if part == "快捷键" {
            continue;
        }
        let token = match part {
            "control" | "⌃" => "ctrl",
            "⇧" => "shift",
            "option" | "⌥" => "alt",
            "=" | "plus" => {
                if !binding.ends_with('+') {
                    return false;
                }
                matched_token = true;
                continue;
            }
            "slash" => "/",
            "minus" => "-",
            word => word,
        };
        let hit = name.contains(token)
            || aliases.contains(token)
            || keys.split(split).any(|key| {
                key == token
                    || (token.len() > 1
                        && token.chars().all(|c| c.is_ascii_alphabetic())
                        && key.starts_with(token))
            });
        if !hit {
            return false;
        }
        matched_token = true;
    }
    matched_token
}

fn command_aliases(title: &str) -> &'static str {
    if title.contains("字号") {
        "缩放 zoom"
    } else if title.contains("报错") {
        "错误 diagnostic error 跳转 冲突 f8 shift+f8"
    } else {
        ""
    }
}

const FIXED_SHORTCUTS: &[(&str, &str)] = &[
    ("命令面板", "Ctrl+K"),
    ("快速打开", "Ctrl+P"),
    ("跳转定义", "F12"),
    ("查找引用", "Shift+F12"),
    ("预览定义", "Alt+F12"),
    ("重命名符号", "F2"),
    ("符号大纲", "Ctrl+Shift+O"),
    ("搜索符号", "Ctrl+T"),
    ("显示或隐藏行号", "Ctrl+Shift+N"),
    ("同步输入（分屏终端）", "Ctrl+Alt+S"),
    ("会话日志", "Ctrl+Alt+L"),
    ("专注模式", "Alt+Z"),
    ("终端输出搜索", "Ctrl+Alt+F"),
    ("源代码管理", "Ctrl+Shift+G"),
    ("快捷命令", "Ctrl+Shift+K"),
    ("远端开发工具", "Ctrl+Shift+I"),
    ("从磁盘重载", "Ctrl+Shift+R"),
    ("切换全局静音", "Ctrl+Alt+M"),
];

pub(super) fn shortcut_matches(keys: &Bindings, query: &str) -> Vec<(&'static str, String)> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (i, &(name, default_label)) in crate::bindings::COMMANDS.iter().enumerate() {
        let current = keys.label(i);
        let aliases = command_aliases(name);
        if matches_shortcut_command(query, name, &current, aliases)
            || (current != default_label
                && matches_shortcut_command(query, name, default_label, aliases))
        {
            hits.push((name, current));
        }
    }
    for &(name, label) in crate::bindings::Navigation::FIXED
        .iter()
        .chain(FIXED_SHORTCUTS.iter())
    {
        if matches_shortcut_command(query, name, label, "") {
            hits.push((name, label.to_owned()));
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::{FIXED_SHORTCUTS, shortcut_matches};

    #[test]
    fn global_search_matches_shortcut_commands_and_chords() {
        let keys = crate::bindings::Bindings::default();
        let save = shortcut_matches(&keys, "保存");
        assert!(
            save.iter()
                .any(|(name, key)| *name == "保存" && key == "Ctrl+S")
        );
        let chord = shortcut_matches(&keys, "ctrl+s");
        assert!(
            chord
                .iter()
                .any(|(name, key)| *name == "保存" && key == "Ctrl+S")
        );
        assert!(!chord.iter().any(|(name, _)| *name == "新建终端"));
        let zoom = shortcut_matches(&keys, "缩放");
        assert!(zoom.iter().any(|(name, _)| *name == "放大字号"));
        assert!(zoom.iter().any(|(name, _)| *name == "缩小字号"));
        assert!(zoom.iter().any(|(name, _)| *name == "还原字号"));
        assert!(shortcut_matches(&keys, "快捷键").is_empty());
        assert!(!shortcut_matches(&keys, "快捷键 保存").is_empty());
        assert!(shortcut_matches(&keys, "无此设置").is_empty());
        let diagnostics = shortcut_matches(&keys, "报错");
        assert!(diagnostics.iter().any(|(name, _)| *name == "下个报错"));
        assert!(diagnostics.iter().any(|(name, _)| *name == "上个报错"));
        assert!(
            shortcut_matches(&keys, "shift+f8")
                .iter()
                .any(|(name, _)| *name == "上个报错")
        );
    }

    #[test]
    fn global_search_matches_fixed_shortcuts_by_name_and_chord() {
        let keys = crate::bindings::Bindings::default();
        for &(name, chord) in FIXED_SHORTCUTS {
            let by_name = shortcut_matches(&keys, name);
            assert!(
                by_name
                    .iter()
                    .any(|(hit, key)| *hit == name && key == chord),
                "missing fixed shortcut by name: {name}"
            );
            let by_chord = shortcut_matches(&keys, chord);
            assert!(
                by_chord
                    .iter()
                    .any(|(hit, key)| *hit == name && key == chord),
                "missing fixed shortcut by chord: {chord}"
            );
        }
        assert!(
            shortcut_matches(&keys, "Ctrl+K")
                .iter()
                .any(|(name, key)| *name == "命令面板" && key == "Ctrl+K")
        );
        assert!(
            shortcut_matches(&keys, "F12")
                .iter()
                .any(|(name, key)| *name == "跳转定义" && key == "F12")
        );
        assert!(
            shortcut_matches(&keys, "Alt+Z")
                .iter()
                .any(|(name, key)| *name == "专注模式" && key == "Alt+Z")
        );
        assert!(shortcut_matches(&keys, "F1").is_empty());
    }
}
