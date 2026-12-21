//! Drive the actual keyboard router, edit a disposable snapshot, never touch the clipboard.
use super::*;
use crate::hub::{Op, SearchAction};

fn press(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    key: &str,
    control: bool,
    shift: bool,
) {
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |s, cx| {
            s.key(
                &KeyDownEvent {
                    keystroke: Keystroke {
                        key: key.into(),
                        key_char: None,
                        modifiers: Modifiers {
                            control,
                            shift,
                            ..Default::default()
                        },
                    },
                    is_held: false,
                },
                w,
                cx,
            )
        })
    })
    .unwrap()
}
fn doc(s: &Workspace) -> &Document {
    let Content::Code(ed) = &s.tabs[s.active].content else {
        panic!()
    };
    &ed.doc
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    view.update(cx, |s, _| {
        let tab = Tab::from_remote(
            RemoteFile {
                host: "fixture".into(),
                path: "./demo.c".into(),
            },
            "int main() {\n\tint 测试 = 1;\n}\n".into(),
        )
        .unwrap();
        s.tabs.push(tab);
        s.select(s.tabs.len() - 1);
    })
    .unwrap();
    draw(window, cx);
    // Exercise the real settings and keystroke paths with two remote leaves.
    // No connection, clipboard write or user preferences are needed.
    view.update(cx, |s, cx| {
        use crate::appearance::Choice;
        let ty = s.current_typography();
        assert!(ty.auto_indent);
        assert_eq!((ty.tab_width, ty.spaces), (8, false));
        s.open_appearance(cx);
        s.style_choice(Choice::TabWidth(2), cx);
        let ty = s.current_typography();
        assert!(!ty.auto_indent);
        assert_eq!((ty.tab_width, ty.spaces), (2, false));
        s.style_choice(Choice::Spaces, cx);
        assert!(s.current_typography().spaces);
        s.style_choice(Choice::AutoIndent, cx);
        assert_eq!(s.current_typography().tab_width, 8);
        s.style_choice(Choice::Cancel, cx);
        assert!(s.current_typography().auto_indent);
    })
    .unwrap();
    press(window, view, cx, "home", false, false);
    press(window, view, cx, "tab", false, false);
    view.update(cx, |s, _| assert!(doc(s).line(0).starts_with('\t')))
        .unwrap();
    press(window, view, cx, "z", true, false);
    press(window, view, cx, "/", true, false);
    view.update(cx, |s, _| assert!(doc(s).line(0).starts_with("// ")))
        .unwrap();
    press(window, view, cx, "/", true, false);
    view.update(cx, |s, _| {
        assert_eq!(doc(s).line(0), "int main() {");
        let file = RemoteFile {
            host: "fixture".into(),
            path: "./board.yaml".into(),
        };
        s.tabs
            .push(Tab::from_remote(file, "x: 1\n".into()).unwrap());
        s.select(s.tabs.len() - 1);
        let ty = s.current_typography();
        assert_eq!((ty.tab_width, ty.spaces), (2, true));
    })
    .unwrap();
    press(window, view, cx, "end", false, false);
    press(window, view, cx, "tab", false, false);
    view.update(cx, |s, _| {
        assert_eq!(doc(s).line(0), "x: 1  ");
        s.tabs.pop();
        s.select(s.tabs.len() - 1);
        assert_eq!(s.current_typography().tab_width, 8);
    })
    .unwrap();
    eprintln!("indent: c=tab8 yaml=spaces2 manual=true rollback=true comment=true");
    press(window, view, cx, "g", true, false);
    view.update(cx, |s, _| {
        assert!(s.hub_open());
        s.insert("2:6")
    })
    .unwrap();
    press(window, view, cx, "enter", false, false);
    view.update(cx, |s, _| assert_eq!(doc(s).cursor(), (1, 5)))
        .unwrap();
    for _ in 0..2 {
        press(window, view, cx, "right", false, true)
    }
    view.update(cx, |s, _| {
        assert_eq!(doc(s).selected_text().as_deref(), Some("测试"))
    })
    .unwrap();
    draw(window, cx);
    press(window, view, cx, "h", true, false);
    draw(window, cx);
    if std::env::args_os().nth(2).is_some() {
        eprintln!("inspect: replace");
        Timer::after(Duration::from_secs(3)).await;
    }
    press(window, view, cx, "tab", false, false);
    view.update(cx, |s, cx| {
        s.insert("clock");
        s.hub_action(Op::Search(SearchAction::All), cx);
        assert!(doc(s).line(1).contains("clock"), "{}", s.status);
    })
    .unwrap();
    press(window, view, cx, "escape", false, false);
    press(window, view, cx, "z", true, false);
    view.update(cx, |s, _| assert!(doc(s).line(1).contains("测试")))
        .unwrap();
    press(window, view, cx, "a", true, false);
    press(window, view, cx, "tab", false, false);
    press(window, view, cx, "tab", false, true);
    view.update(cx, |s, _| {
        assert_eq!(doc(s).line(0), "int main() {");
        assert!(doc(s).selected_text().is_some());
    })
    .unwrap();
    draw(window, cx);
    view.update(cx, |s, cx| {
        s.open_menu(hub::Menu::Surface, point(px(410.), px(188.)), cx);
    })
    .unwrap();
    draw(window, cx);
    if std::env::args_os().nth(2).is_some() {
        eprintln!("inspect: menu");
        Timer::after(Duration::from_millis(1450)).await;
    }
    view.update(cx, |s, cx| {
        s.hub_action(Op::GotoLine, cx);
        assert!(s.hub_open());
        s.insert("1:3");
        s.accept_hub(cx);
        assert_eq!(doc(s).cursor(), (0, 2));
    })
    .unwrap();
    press(window, view, cx, "a", true, false);
    view.update(cx, |s, _| {
        s.insert("int rk3566; rk3566 = 0;");
        let Content::Code(e) = &mut s.tabs[s.active].content else {
            panic!()
        };
        e.doc.set_cursor(0, 5);
    })
    .unwrap();
    for _ in 0..2 {
        press(window, view, cx, "d", true, false);
    }
    view.update(cx, |s, _| {
        s.insert("chip");
        assert_eq!(doc(s).line(0), "int chip; chip = 0;");
    })
    .unwrap();
    press(window, view, cx, "z", true, false);
    view.update(cx, |s, _| {
        assert_eq!(doc(s).line(0), "int rk3566; rk3566 = 0;")
    })
    .unwrap();
    press(window, view, cx, "escape", false, false);
    draw(window, cx);
    eprintln!("ctrl_d: two_occurrences=true undo_one_step=true");
    eprintln!(
        "editor: goto=true shift_unicode=true replace_all=true undo=true select_all=true indent_outdent=true"
    );
}
