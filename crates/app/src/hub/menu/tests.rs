use super::{Cmd, Item, Op, filter_commands, scroll_row};
use crate::bindings::Bindings;

#[test]
fn palette_prefers_exact_shortcuts_and_resolves_remapped_keys() {
    let mut keys = Bindings::default();
    let rows = |keys: &Bindings| {
        [Cmd::NewTerminal, Cmd::SaveCopy, Cmd::Save]
            .map(|id| Item::new(id.title(), "file", Op::Command(id)).key(keys.command_hint(id)))
    };
    let hits = filter_commands(rows(&keys), " Ctrl＋S ");
    assert_eq!(hits.len(), 1);
    assert!(matches!(hits[0].op, Op::Command(Cmd::Save)));
    keys.assign(Cmd::Save as usize, "q", false, false).unwrap();
    let hits = filter_commands(rows(&keys), "save Ctrl+Q");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].hint, "Ctrl+Q");
    assert!(matches!(hits[0].op, Op::Command(Cmd::Save)));
}

#[test]
fn palette_deduplicates_by_id_and_preserves_context_and_confirmation_guards() {
    let rows = [
        Item::new("显示侧栏", "sidebar", Op::Command(Cmd::Sidebar))
            .line()
            .when(false)
            .when(true),
        Item::new("隐藏侧栏", "sidebar", Op::Command(Cmd::Sidebar)),
        Item::new("侧栏", "trash", Op::ForgetProjects(String::new())),
        Item::new("侧栏", "trash", Op::Cancel).destructive(),
    ];
    let hits = filter_commands(rows, "侧栏");
    assert_eq!(hits.len(), 1);
    assert!(!hits[0].enabled && !hits[0].separator);

    let broadcast_row = || {
        [Item::new("同步输入（分屏终端）", "terminal", Op::Broadcast)
            .key("Ctrl+Alt+S")
            .when(true)]
    };
    assert_eq!(filter_commands(broadcast_row(), "同步输入").len(), 1);
    assert_eq!(filter_commands(broadcast_row(), "ctrl+alt+s").len(), 1);
}

#[test]
fn keyboard_navigation_counts_separators_but_not_fixed_headers() {
    let entry = || Item::new("action", "code", Op::Cancel);
    let rows = [entry(), entry().line().when(false), entry(), entry().line()];
    assert_eq!(scroll_row(&rows, 0), 0);
    assert_eq!(scroll_row(&rows, 2), 3);
    assert_eq!(scroll_row(&rows, 3), 5);
}

#[test]
fn folder_context_menu_disables_hub_text_input() {
    use super::{Hub, Menu, Page};
    use gpui::Point;
    use std::path::PathBuf;

    let mut hub = Hub {
        page: Page::Menu {
            kind: Menu::RemoteFolder {
                host: "box".into(),
                path: "/repo/sub".into(),
                name: "sub".into(),
            },
            at: Point::default(),
        },
        ..Hub::default()
    };
    assert!(!hub.accepts_text_input());

    hub.page = Page::Menu {
        kind: Menu::LocalFolder {
            relative: PathBuf::from("src/view"),
            name: "view".into(),
        },
        at: Point::default(),
    };
    assert!(!hub.accepts_text_input());
}

#[test]
fn context_menu_flips_and_clamps_inside_viewport() {
    use super::{MENU_EDGE, place_context_axis};
    // Normal placement opens down/right from pointer.
    assert_eq!(place_context_axis(100., 200., 800., MENU_EDGE), 100.);
    // Near bottom/right edge flips cleanly above/left of pointer.
    assert_eq!(place_context_axis(750., 200., 800., MENU_EDGE), 550.);
    // Extreme edge clamps inside viewport margin.
    assert_eq!(place_context_axis(798., 200., 800., MENU_EDGE), 592.);
    assert_eq!(place_context_axis(-20., 200., 800., MENU_EDGE), MENU_EDGE);
    // Short viewport where menu fits overall clamps without clipping.
    assert_eq!(place_context_axis(180., 250., 300., MENU_EDGE), 42.);
    // Menu taller than viewport starts at top/left margin.
    assert_eq!(place_context_axis(180., 450., 300., MENU_EDGE), MENU_EDGE);
}

#[test]
fn menu_scroll_max_height_subtracts_outer_chrome_header_and_error() {
    use super::{BAR_HEADER, MENU_CHROME, MENU_EDGE, menu_scroll_max_height};
    let scroll = menu_scroll_max_height(400., 36., BAR_HEADER, 29.);
    assert_eq!(
        scroll,
        400. - 36. - MENU_EDGE - MENU_CHROME - BAR_HEADER - 29.
    );
    // Never underflows in tiny viewports.
    assert_eq!(menu_scroll_max_height(60., 36., BAR_HEADER, 29.), 0.);
}
