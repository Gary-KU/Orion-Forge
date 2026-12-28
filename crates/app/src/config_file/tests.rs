use super::{Choice, FILE, Layer, Options, State, Theme, watch};
use crate::appearance::MotionLevel;
use std::fs;

#[test]
fn shipped_example_is_valid_and_only_changes_declared_settings() {
    let layer = Layer::parse(include_bytes!("../../../../examples/forgeterm.toml")).unwrap();
    let mut prefs = Options {
        right_paste: true,
        auto_copy: true,
        history: 50_000,
        ..Default::default()
    };
    layer.merge(&mut prefs, None);
    assert_eq!(layer.theme, Some(Theme::ModernDark));
    assert_eq!(prefs.motion_level(), MotionLevel::Standard);
    assert!(prefs.dense && !prefs.hide_status);
    assert_eq!(prefs.ty.terminal.name(), "Cascadia Mono");
    assert_eq!(prefs.ty.editor.name(), "JetBrains Mono");
    assert!(prefs.ty.auto_indent && prefs.ty.numbers && !prefs.wrap);
    assert!(prefs.right_paste && prefs.auto_copy && prefs.history == 50_000);
}

#[test]
fn strictly_rejects_unknown_keys_untrusted_text_and_out_of_range_faces() {
    for bad in [
        "",
        "version=2",
        "version=1\nversion=1",
        "version=1\n[ssh]\npassword='NEVER_PRINT'",
        "version=1\n[appearance]\ntheme='NEVER_PRINT'",
        "version=1\n[appearance]\nmotion='fast'",
        "version=1\n[terminal]\ncommand='NEVER_PRINT'",
        "version=1\n[terminal]\nright_paste=true",
        "version=1\n[terminal]\nfont={family='Consolas', size=30, line_height=31}",
        "version=1\n[terminal]\nfont={family='',size=10,line_height=15}",
        "version=1\n[editor]\nfont={family='Consolas',size=10}",
        "version=1\n[editor]\nfont={family='Consolas',size=8,line_height=15}",
        "version=1\n[editor]\nindent={tab_width=3,spaces=true}",
        "version=1\n[editor]\nindent={tab_width=8,spaces=true,program='NEVER_PRINT'}",
    ] {
        let result = Layer::parse(bad.as_bytes()).unwrap_err();
        assert!(!result.contains("NEVER_PRINT"));
    }
    assert!(Layer::parse(&[0xff, 0xfe]).is_err());
    assert_eq!(
        Layer::parse(b"\xef\xbb\xbfversion = 1\r\n").unwrap(),
        Layer::default()
    );
}

#[test]
fn custom_font_and_selection_colors_parse_merge_and_restore() {
    let layer = Layer::parse(
        b"version=1\n[appearance]\nselection={background='#123456',foreground='auto'}\n[terminal]\nline_numbers=true\nfont={family='Fira Code',size=14,line_height=18}\n[editor]\nfont={family='JetBrains Mono NL',size=16,line_height=22}",
    )
    .unwrap();
    let mut prefs = Options::default();
    layer.merge(&mut prefs, None);
    assert_eq!(prefs.ty.terminal.name(), "Fira Code");
    assert_eq!(prefs.ty.terminal.custom, Some("Fira Code"));
    assert_eq!(prefs.ty.editor.name(), "JetBrains Mono NL");
    assert_eq!(prefs.selection.bg, Some(0x123456));
    assert_eq!(prefs.selection.fg, None);
    assert!(prefs.terminal_numbers);
    assert!(layer.manages(Choice::TerminalNumbers));
    assert!(
        layer.manages(Choice::FontCommit(true))
            && layer.manages(Choice::SelectionEdit(
                crate::appearance::SelectionPart::Background
            ))
            && layer.manages(Choice::SelectionEdit(
                crate::appearance::SelectionPart::Foreground
            ))
    );
    layer.merge(&mut prefs, Some(Options::default()));
    assert_eq!(prefs.ty.terminal.name(), "Cascadia Mono");
    assert_eq!(prefs.ty.editor.name(), "Consolas");
    assert_eq!(prefs.selection, Default::default());
    assert!(!prefs.terminal_numbers);
    for bad in [
        "version=1\n[appearance]\nselection={background='bad'}",
        "version=1\n[appearance]\nselection={background='#12345'}",
        "version=1\n[appearance]\nselection={background='#123456',extra='x'}",
        "version=1\n[terminal]\nfont={family='-',size=14,line_height=18}",
    ] {
        assert!(Layer::parse(bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn new_display_keys_trimmed_values_conflicts_and_restore() {
    let layer = Layer::parse(
        br#"
version = 1
[appearance]
glass = true
weather_feedback = false
selection = { background = " auto ", foreground = " AUTO " }

[terminal]
timestamps = true
line_numbers = true
font = { family = " Cascadia Mono ", size = 14, line_height = 20 }

[editor]
terminal_numbers = true
minimap = false
code_folding = false
indent_guides = false
rainbow_brackets = false
font = { family = " Custom Sans Mono ", size = 15, line_height = 22 }
"#,
    )
    .unwrap();
    let mut prefs = Options {
        selection: crate::appearance::SelectionColors {
            bg: Some(0x112233),
            fg: Some(0x445566),
        },
        ..Options::default()
    };
    let baseline = prefs;
    layer.merge(&mut prefs, None);
    assert!(prefs.glass);
    assert!(!prefs.weather_feedback);
    assert!(prefs.terminal_timestamps);
    assert!(prefs.terminal_numbers);
    assert!(!prefs.minimap);
    assert!(!prefs.code_folding);
    assert!(!prefs.indent_guides);
    assert!(!prefs.rainbow_brackets);
    assert_eq!(prefs.selection.bg, None);
    assert_eq!(prefs.selection.fg, None);
    assert_eq!(prefs.ty.terminal.name(), "Cascadia Mono");
    assert_eq!(prefs.ty.terminal.custom, None);
    assert_eq!(prefs.ty.editor.name(), "Custom Sans Mono");
    assert_eq!(
        prefs.ty.editor.family,
        crate::appearance::Face::for_pane(true).family
    );
    for choice in [
        Choice::Glass,
        Choice::WeatherFeedback,
        Choice::TerminalTimestamps,
        Choice::Minimap,
        Choice::CodeFolding,
        Choice::IndentGuides,
        Choice::RainbowBrackets,
    ] {
        assert!(layer.manages(choice));
    }
    layer.merge(&mut prefs, Some(baseline));
    assert_eq!(prefs, baseline);
    assert!(
        Layer::parse(
            b"version=1\n[terminal]\nline_numbers=true\n[editor]\nterminal_numbers=false\n"
        )
        .is_err()
    );
}

#[test]
fn hot_swap_removes_only_owned_keys_and_gui_saves_never_copy_the_overlay() {
    let mut state = State::default();
    let base = Options::default();
    let first = Layer::parse(b"version=1\n[appearance]\ntheme='Pine Ink'\nmotion='rich'\nshow_status_bar=false\n[editor]\nindent={tab_width=8,spaces=false}").unwrap();
    let (theme, mut prefs) = state.replace(first, Theme::Obsidian, base);
    assert_eq!(theme, Theme::Pine);
    assert!(prefs.hide_status && prefs.rich_motion && !prefs.reduce_motion);
    assert!(!prefs.ty.auto_indent && !prefs.ty.spaces && prefs.ty.tab_width == 8);
    assert!(
        state.manages(Choice::TabWidth(4)) && state.manages(Choice::Motion(MotionLevel::Reduced))
    );
    assert!(state.controls_theme() && !state.manages(Choice::Wrap));
    prefs.wrap = true;
    let changed = Options { wrap: true, ..base };
    assert_eq!(state.for_disk(prefs, base), changed);
    let next = Layer::parse(b"version=1\n[editor]\nline_numbers=false").unwrap();
    let (theme, next) = state.replace(next, theme, prefs);
    assert_eq!(theme, Theme::Obsidian);
    assert!(!next.hide_status && !next.rich_motion && next.wrap && !next.ty.numbers);
    let (_, removed) = state.replace(Layer::default(), theme, next);
    assert_eq!(removed, changed);
}

#[test]
fn same_length_replacements_deletion_oversize_and_nonfiles() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let path = dir.join(FILE);
    assert_eq!(watch::read(&path), Ok(None));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    fs::write(&path, b"version=1").unwrap();
    let first = watch::read(&path);
    assert_eq!(watch::decode(&first), Ok(Layer::default()));
    let new = dir.join("atomic");
    fs::write(&new, b"version=2").unwrap();
    fs::rename(&new, &path).unwrap();
    let second = watch::read(&path);
    assert_ne!(first, second);
    assert!(watch::decode(&second).is_err());
    fs::write(&path, vec![b' '; 16 * 1024 + 1]).unwrap();
    assert!(watch::read(&path).is_err());
    fs::remove_file(&path).unwrap();
    assert_eq!(watch::read(&path), Ok(None));
    fs::create_dir(&path).unwrap();
    assert!(watch::read(&path).is_err());
}

#[cfg(unix)]
#[test]
fn does_not_follow_file_or_directory_symlinks() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let path = dir.join(FILE);
    let source = dir.join("other");
    fs::write(&source, b"version=1").unwrap();
    symlink(source, &path).unwrap();
    assert!(watch::read(&path).is_err());
    let link = dir.join("redirect");
    symlink(&dir, &link).unwrap();
    assert!(watch::read(&link.join(FILE)).is_err());
}
