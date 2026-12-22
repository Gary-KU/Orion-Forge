//! Native integration smoke. Main creates a private profile for this exact
//! flag. Refuse any existing directory or an external dotfile override.
use super::*;
use std::{fs, io::Write, path::Path, time::Duration};

fn replace(path: &Path, source: &str) {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).unwrap();
    temp.write_all(source.as_bytes()).unwrap();
    temp.flush().unwrap();
    temp.persist(path).unwrap();
}

async fn wait_for(
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    condition: impl Fn(&Workspace) -> bool,
) {
    for _ in 0..200 {
        if view.update(cx, |s, _| condition(s)).unwrap() {
            return;
        }
        Timer::after(Duration::from_millis(30)).await;
    }
    panic!("timed out waiting for isolated forgeterm.toml reload");
}

pub(crate) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let dir = layout::config_directory().unwrap();
    assert!(std::env::var_os("FORGETERM_CONFIG_FILE").is_none());
    assert_eq!(
        dir.file_name(),
        Some(std::ffi::OsStr::new("bridge-probe-profile"))
    );
    let parent = dir.parent().unwrap();
    assert_eq!(parent.parent(), Some(std::env::temp_dir().as_path()));
    assert!(
        parent
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("bridge-probe-")
    );
    layout::check_directory(parent).unwrap();
    fs::create_dir(&dir).unwrap();
    let path = dir.join(FILE);
    let draw = |cx: &mut AsyncApp| {
        cx.update_window(window, |_, w, cx| {
            w.refresh();
            w.draw(cx).clear();
        })
        .unwrap();
    };
    let first =
        "version=1\n[appearance]\ntheme='Pine Ink'\ndense=true\n[terminal]\ncursor='block'\n";
    fs::write(&path, first).unwrap();
    let (original_theme, original) = view
        .update(cx, |s, cx| {
            let before = (s.theme, s.prefs);
            s.start_config_file(cx);
            assert_eq!(s.theme, Theme::Pine);
            assert!(s.prefs.dense && s.prefs.cursor == 1);
            before
        })
        .unwrap();
    draw(cx);
    replace(
        &path,
        "version=1\n[terminal]\ncursor='invalid-sensitive-value'\n",
    );
    wait_for(view, cx, |s| s.config_file.error.is_some()).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.theme, Theme::Pine);
        assert_eq!(s.prefs.cursor, 1);
        assert!(!s.status.contains("sensitive"));
        s.open_appearance(cx);
        assert!(s.appearance_open());
        s.style_choice(Choice::Cursor(2), cx);
        assert_eq!(s.prefs.cursor, 1);
        assert_eq!(s.appearance.notice, MANAGED);
        s.style_choice(Choice::Wrap, cx);
    })
    .unwrap();
    wait_for(view, cx, |s| !s.appearance.saving).await;
    let mut expected = original;
    expected.wrap = !expected.wrap;
    assert_eq!(Options::read().unwrap(), expected);
    assert!(!dir.join("theme-v1").exists());
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains("invalid-sensitive-value")
    );
    replace(&path, "version=1\n[appearance]\ntheme='Modern Light'\n");
    wait_for(view, cx, |s| s.config_file.pending.is_some()).await;
    view.update(cx, |s, cx| {
        assert_eq!(s.theme, Theme::Pine);
        s.close_settings(cx);
        assert_eq!(s.theme, Theme::ModernLight);
        assert_eq!(s.prefs, expected);
    })
    .unwrap();
    draw(cx);
    fs::write(&path, first).unwrap();
    wait_for(view, cx, |s| s.theme == Theme::Pine && s.prefs.dense).await;
    fs::remove_file(&path).unwrap();
    wait_for(view, cx, |s| s.config_file.layer == Layer::default()).await;
    view.update(cx, |s, _| {
        assert_eq!(s.theme, original_theme);
        assert_eq!(s.prefs, expected);
        assert!(s.config_file.error.is_none());
    })
    .unwrap();
    replace(&path, first);
    wait_for(view, cx, |s| s.theme == Theme::Pine).await;
    draw(cx);
    assert_eq!(fs::read_to_string(&path).unwrap(), first);
    eprintln!(
        "config: startup=true atomic_replace=true last_good=true gui_isolated=true deferred=true delete=true recreate=true"
    );
}
