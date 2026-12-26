//! Exercise the GPUI event path on a newly created, fixed-content project.
//! Never synthesize consent for an existing directory or a path from argv.
use super::*;
use std::{fs, path::Path, time::Instant};

pub(super) fn press(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    key: &'static str,
    shift: bool,
    cx: &mut AsyncApp,
) {
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            s.key(
                &KeyDownEvent {
                    keystroke: Keystroke {
                        key: key.into(),
                        key_char: None,
                        modifiers: Modifiers {
                            shift,
                            ..Default::default()
                        },
                    },
                    is_held: false,
                },
                w,
                cx,
            );
        });
    })
    .unwrap();
}

fn activate(view: &Entity<Workspace>, relative: &str, cx: &mut AsyncApp) {
    view.update(cx, |s, cx| {
        let index = s
            .project
            .tree_index(Path::new(relative))
            .unwrap_or_else(|| panic!("tree {relative}: {}", s.status));
        s.activate_tree(index, cx);
    })
    .unwrap();
}

pub(super) async fn clang(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    assert_eq!(std::env::var("FORGETERM_LSP_SMOKE").as_deref(), Ok("1"));
    let root = std::env::temp_dir().join(format!("ft-clang-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let main = root.join("main.cpp");
    let header = root.join("answer.hpp");
    let usage = "int main() { /* 🌱 */ return ";
    fs::write(
        &main,
        format!("#include \"answer.hpp\"\n{usage}answer(); }}\n"),
    )
    .unwrap();
    fs::write(&header, "inline int answer() { return 42; }\n").unwrap();
    view.update(cx, |s, cx| s.open_project(root.clone(), cx))
        .unwrap();
    settle(window, view, cx).await;
    activate(view, "main.cpp", cx);
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        let Content::Code(ed) = &mut s.tabs[s.active].content else {
            panic!("failed to open C++ file")
        };
        ed.doc.set_cursor(1, usage.chars().count() + 1);
    })
    .unwrap();
    press(window, view, "f12", false, cx);
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert!(
            matches!(
                &s.picker,
                Some(picker::Picker {
                    items: picker::Choices::Trust(_),
                    selected: 0
                })
            ),
            "{}",
            s.status
        );
        s.pick(1, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        assert_eq!(
            s.tabs[s.active].local_key(),
            Some(layout::local_key(&header)),
            "{}",
            s.status
        );
        assert!(matches!(&s.tabs[s.active].content, Content::Code(ed) if ed.doc.cursor()==(0,11)));
        s.act(Action::Back, cx);
        assert_eq!(s.tabs[s.active].local_key(), Some(layout::local_key(&main)));
    })
    .unwrap();
    press(window, view, "f12", true, cx);
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        let Some(picker::Picker {
            items: picker::Choices::Definitions(list),
            ..
        }) = &s.picker
        else {
            panic!("references: {}", s.status)
        };
        assert!(list.entries.iter().any(|hit| layout::local_key(&hit.path)
            == layout::local_key(&main)
            && hit.row == 1
            && hit.column == usage.chars().count()));
        eprintln!(
            "clangd: definition=answer.hpp:1:12 back=true references={} utf16=true",
            list.entries.len()
        );
        s.jobs.language_worker = Default::default();
    })
    .unwrap();
    for file in [main, header] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir(root).unwrap();
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    assert_eq!(std::env::var("FORGETERM_LSP_SMOKE").as_deref(), Ok("1"));
    let root = std::env::temp_dir().join(format!("forge navigation 测试 {}", std::process::id()));
    fs::create_dir(&root).expect("fresh fixture only");
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    let main = src.join("main.ts");
    let target = src.join("palette.ts");
    let config = root.join("tsconfig.json");
    let prefix = "/* 🌱 */ export const ";
    let usage = "/* 🌱 */ const hue = ";
    fs::write(
        &config,
        r#"{"compilerOptions":{"noEmit":true},"include":["src/*.ts"]}"#,
    )
    .unwrap();
    fs::write(&target, format!("{prefix}shade = 42;\n")).unwrap();
    fs::write(
        &main,
        format!("import {{ shade }} from \"./palette\";\n{usage}shade;\n"),
    )
    .unwrap();
    let started = Instant::now();
    view.update(cx, |s, cx| s.open_project(root.clone(), cx))
        .unwrap();
    settle(window, view, cx).await;
    activate(view, "src", cx);
    settle(window, view, cx).await;
    activate(view, "src", cx);
    assert!(
        view.update(cx, |s, _| s
            .project
            .tree_index(Path::new("src/main.ts"))
            .is_none())
            .unwrap()
    );
    activate(view, "src", cx);
    settle(window, view, cx).await;
    activate(view, "src/main.ts", cx);
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        assert_eq!(
            s.tabs[s.active].local_key(),
            Some(layout::local_key(&main)),
            "{}",
            s.status
        );
        let Content::Code(e) = &mut s.tabs[s.active].content else {
            panic!()
        };
        e.doc.set_cursor(1, usage.chars().count() + 2);
    })
    .unwrap();
    eprintln!(
        "tree: open/expand/collapse/reopen/source=true elapsed_ms={}",
        started.elapsed().as_millis()
    );
    for grant in [false, true] {
        press(window, view, "f12", false, cx);
        settle(window, view, cx).await;
        view.update(cx, |s, _| {
            assert!(
                matches!(
                    &s.picker,
                    Some(picker::Picker {
                        items: picker::Choices::Trust(_),
                        selected: 0
                    })
                ),
                "permission: {}",
                s.status
            );
        })
        .unwrap();
        if grant {
            press(window, view, "down", false, cx);
        }
        press(window, view, "enter", false, cx);
    }
    let cold = Instant::now();
    settle(window, view, cx).await;
    view.update(cx, |s,_| {
        eprintln!("typescript: default_cancel=true cold_definition_ms={} {}",cold.elapsed().as_millis(),s.status);
        assert_eq!(s.tabs[s.active].local_key(),Some(layout::local_key(&target)));
        assert!(matches!(&s.tabs[s.active].content,Content::Code(e) if e.doc.cursor()==(0,prefix.chars().count())));
    }).unwrap();
    let warm = Instant::now();
    press(window, view, "f12", true, cx);
    settle(window, view, cx).await;
    view.update(cx, |s, cx| {
        let Some(picker::Picker {
            items: picker::Choices::Definitions(list),
            ..
        }) = &s.picker
        else {
            panic!("references: {}", s.status)
        };
        assert!(list.title().contains("引用"));
        let idx = list
            .entries
            .iter()
            .position(|hit| {
                layout::local_key(&hit.path) == layout::local_key(&main)
                    && hit.row == 1
                    && hit.column == usage.chars().count()
            })
            .expect("usage in main.ts");
        eprintln!(
            "typescript: warm_references_ms={} hits={} utf16=true",
            warm.elapsed().as_millis(),
            list.entries.len()
        );
        s.pick(idx, cx);
    })
    .unwrap();
    settle(window, view, cx).await;
    view.update(cx, |s,cx| {
        assert_eq!(s.tabs[s.active].local_key(),Some(layout::local_key(&main)), "{}",s.status);
        assert!(matches!(&s.tabs[s.active].content,Content::Code(e) if e.doc.cursor()==(1,usage.chars().count())));
        s.act(Action::Back,cx);
        assert_eq!(s.tabs[s.active].local_key(),Some(layout::local_key(&target)));
        s.open_project(root.clone(),cx);
    }).unwrap();
    settle(window, view, cx).await;
    press(window, view, "f12", false, cx);
    settle(window, view, cx).await;
    view.update(cx, |s, _| {
        assert!(matches!(
            &s.picker,
            Some(picker::Picker {
                items: picker::Choices::Trust(_),
                selected: 0
            })
        ));
        s.dismiss();
    })
    .unwrap();
    eprintln!("typescript: reference_jump=true back=true refresh_revoked=true");
    for file in [main, target, config] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir(src).unwrap();
    fs::remove_dir(root).unwrap();
}
