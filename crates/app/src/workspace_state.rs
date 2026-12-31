//! State owned by a single window. Keep disjoint borrows available in event handlers.
use super::*;

pub(super) struct PaintState {
    #[cfg(windows)]
    pub(super) output_paint: win_paint::OutputPaint,
    pub(super) bars: view::Scrollbars,
    pub(super) motion: motion::Motion,
    pub(super) tab_names: view::Captions,
    pub(super) shapes: view::Shapes,
    pub(super) grid_batches: view::Grids,
    pub(super) visible_editors: Option<[Option<usize>; 4]>,
}

#[derive(Default)]
pub(super) struct Panels {
    pub(super) region: focus::Region,
    pub(super) tab_cursor: usize,
    pub(super) keyboard: panel_keys::PanelKeys,
    pub(super) guard_repeat: bool,
    pub(super) section: Section,
    pub(super) last_non_git_section: Option<Section>,
    pub(super) sidebar_hidden: bool,
    pub(super) rail: view::Rail,
    pub(super) right_tools: bool,
    pub(super) shortcut_rail: bool,
    pub(super) shortcut_list: std::cell::RefCell<Option<Entity<commands::ShortcutList>>>,
    pub(super) zen_restore: Option<(bool, bool, bool)>,
    pub(super) git_drawer: Option<Rc<git::Repo>>,
}

#[derive(Default)]
pub(super) struct Jobs {
    pub(super) file_worker: files::Worker,
    pub(super) language_worker: language::Worker,
    pub(super) syntax_jobs: usize,
    pub(super) preparing_upload: bool,
    pub(super) copying: bool,
    pub(super) transfers: Transfers,
    pub(super) operation: Option<std::sync::Arc<()>>,
    pub(super) operation_started: Option<std::time::Instant>,
    pub(super) tool_change: bool,
    pub(super) device_deleting: bool,
    pub(super) saving_theme: bool,
    pub(super) saving_options: bool,
    pub(super) queued_options: bool,
    pub(super) saving_audio: bool,
    pub(super) queued_audio: bool,
}

#[derive(Default)]
pub(super) struct LayoutState {
    pub(super) restoring: bool,
    pub(super) reveal_layout: bool,
    pub(super) saving_layout: bool,
    pub(super) maximized: bool,
    pub(super) divider_drag: Option<tiles::Drag>,
    pub(super) split_faces: [Option<appearance::Face>; 2],
    pub(super) split_zoom_manual: [bool; 2],
}

#[derive(Default)]
pub(super) struct Interaction {
    pub(super) term_search: view::TermSearch,
    pub(super) broadcast_input: bool,
    pub(super) link_hover: Option<links::Link>,
    pub(super) terminal_drag: bool,
    pub(super) edit_drag: Option<input::EditDrag>,
    pub(super) gutter_hover: Option<(usize, Option<usize>)>,
    pub(super) pill_hover: Option<(usize, usize)>,
    pub(super) jump_hint: Option<JumpHint>,
    pub(super) crumb_menu: bool,
    pub(super) copied_path: Option<String>,
    pub(super) marked: String,
    pub(super) ime: Bounds<Pixels>,
    pub(super) selection: Option<((usize, usize), (usize, usize))>,
    /// Terminal selection in absolute scrollback rows (survives scrolling).
    pub(super) terminal_anchor: Option<((usize, usize), (usize, usize))>,
    /// Projection last written to `selection` for `terminal_anchor`.
    pub(super) terminal_anchor_view: Option<((usize, usize), (usize, usize))>,
    pub(super) drag_pos: Option<Point<Pixels>>,
    pub(super) drag_ticking: bool,
    pub(super) drag_carry: (f32, f32),
    pub(super) drag_tick_at: Option<std::time::Instant>,
    pub(super) hover: language::hover::HoverState,
    pub(super) diagnostics: std::collections::HashMap<usize, language::diagnostics::BufferDiagnostics>,
    pub(super) jump_history: language::jump_history::JumpHistory,
}

#[derive(Default)]
pub(super) struct MinimapState {
    pub(super) drag: bool,
    pub(super) hover: bool,
    pub(super) hidden: bool,
    pub(super) grab: Option<f32>,
    pub(super) rect: Rc<std::cell::Cell<Option<[f32; 4]>>>,
    pub(super) layout: Rc<std::cell::Cell<Option<view::minimap::Layout>>>,
    pub(super) cache: Rc<view::minimap::MinimapCache>,
}

impl Interaction {
    pub(crate) fn is_dragging(&self) -> bool {
        self.terminal_drag || self.edit_drag.is_some()
    }

    pub(crate) fn stop_drag_autoscroll(&mut self) {
        self.drag_pos = None;
        self.drag_ticking = false;
        self.drag_carry = (0., 0.);
        self.drag_tick_at = None;
    }

    pub(crate) fn cancel_drags(&mut self) {
        self.terminal_drag = false;
        self.edit_drag = None;
        self.stop_drag_autoscroll();
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selection = None;
        self.terminal_anchor = None;
        self.terminal_anchor_view = None;
    }

    pub(crate) fn clear_hovers(&mut self) {
        self.link_hover = None;
        self.gutter_hover = None;
        self.pill_hover = None;
    }

    pub(crate) fn on_tab_switch(&mut self) {
        self.clear_hovers();
        self.hover.clear();
        self.cancel_drags();
        self.crumb_menu = false;
        self.jump_hint = None;
    }

    pub(crate) fn on_hub_open(&mut self, clear_selection: bool) {
        self.marked.clear();
        self.cancel_drags();
        if clear_selection {
            self.clear_selection();
        }
    }
}

impl PaintState {
    pub(super) fn new(_window: &mut Window) -> Self {
        Self {
            #[cfg(windows)]
            output_paint: win_paint::OutputPaint::new(_window),
            bars: Default::default(),
            motion: Default::default(),
            tab_names: Default::default(),
            shapes: Default::default(),
            grid_batches: Default::default(),
            visible_editors: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn is_dragging_tracks_terminal_and_editor_drags() {
        let mut state = Interaction::default();
        assert!(!state.is_dragging());

        state.terminal_drag = true;
        assert!(state.is_dragging());

        state.terminal_drag = false;
        state.edit_drag = Some(input::EditDrag::fixture());
        assert!(state.is_dragging());

        state.terminal_drag = true;
        assert!(state.is_dragging());

        state.terminal_drag = false;
        state.edit_drag = None;
        assert!(!state.is_dragging());
    }

    #[test]
    fn cancel_drags_clears_flags_and_autoscroll_state() {
        let mut state = Interaction {
            terminal_drag: true,
            edit_drag: Some(input::EditDrag::fixture()),
            selection: Some(((1, 2), (3, 4))),
            drag_pos: Some(point(px(12.), px(34.))),
            drag_ticking: true,
            drag_carry: (0.4, 0.7),
            drag_tick_at: Some(std::time::Instant::now()),
            ..Default::default()
        };

        state.cancel_drags();

        assert!(!state.is_dragging());
        assert!(!state.terminal_drag);
        assert!(state.edit_drag.is_none());
        assert!(state.drag_pos.is_none());
        assert!(!state.drag_ticking);
        assert_eq!(state.drag_carry, (0., 0.));
        assert!(state.drag_tick_at.is_none());
        assert_eq!(state.selection, Some(((1, 2), (3, 4))));
    }

    #[test]
    fn clear_selection_resets_view_and_scrollback_anchor() {
        let mut state = Interaction {
            selection: Some(((1, 2), (3, 4))),
            terminal_anchor: Some(((51, 2), (53, 4))),
            terminal_anchor_view: Some(((1, 2), (3, 4))),
            ..Default::default()
        };

        state.clear_selection();

        assert!(state.selection.is_none());
        assert!(state.terminal_anchor.is_none());
        assert!(state.terminal_anchor_view.is_none());
    }

    #[test]
    fn on_tab_switch_resets_hovers_drags_and_transient_overlays() {
        let mut state = Interaction {
            terminal_drag: true,
            edit_drag: Some(input::EditDrag::fixture()),
            gutter_hover: Some((0, Some(2))),
            pill_hover: Some((0, 3)),
            crumb_menu: true,
            jump_hint: Some(JumpHint {
                message: "hint".into(),
                symbol: Some("foo".into()),
                show_dev_tools: false,
                code: forge_remote::index_error::ErrorCode::Other,
                ctags_module: None,
                is_kernel: false,
                aosp_root: None,
            }),
            drag_pos: Some(point(px(8.), px(9.))),
            drag_ticking: true,
            drag_carry: (0.25, 0.5),
            drag_tick_at: Some(std::time::Instant::now()),
            ..Default::default()
        };
        let req = state.hover.begin_request();
        let card = language::hover::HoverCard::from_parts(
            Some("void foo(void)".into()),
            "docs".into(),
            None,
            1,
            2,
            7,
        )
        .expect("non-empty hover card");
        assert!(state.hover.install(req, card));

        state.on_tab_switch();

        assert!(state.link_hover.is_none());
        assert!(state.gutter_hover.is_none());
        assert!(state.pill_hover.is_none());
        assert!(state.hover.card.is_none());
        assert_ne!(state.hover.pending_id, req);
        assert!(!state.is_dragging());
        assert!(state.drag_pos.is_none());
        assert!(!state.drag_ticking);
        assert_eq!(state.drag_carry, (0., 0.));
        assert!(state.drag_tick_at.is_none());
        assert!(!state.crumb_menu);
        assert!(state.jump_hint.is_none());
    }

    #[test]
    fn on_hub_open_clears_ime_and_drags_and_optionally_selection() {
        let mut state = Interaction {
            marked: "zhong".into(),
            terminal_drag: true,
            edit_drag: Some(input::EditDrag::fixture()),
            selection: Some(((1, 0), (2, 5))),
            terminal_anchor: Some(((21, 0), (22, 5))),
            terminal_anchor_view: Some(((1, 0), (2, 5))),
            drag_pos: Some(point(px(4.), px(5.))),
            drag_ticking: true,
            drag_carry: (0.1, 0.2),
            drag_tick_at: Some(std::time::Instant::now()),
            ..Default::default()
        };

        state.on_hub_open(false);

        assert!(state.marked.is_empty());
        assert!(!state.is_dragging());
        assert!(state.drag_pos.is_none());
        assert!(!state.drag_ticking);
        assert_eq!(state.drag_carry, (0., 0.));
        assert!(state.drag_tick_at.is_none());
        assert_eq!(state.selection, Some(((1, 0), (2, 5))));
        assert_eq!(state.terminal_anchor, Some(((21, 0), (22, 5))));
        assert_eq!(state.terminal_anchor_view, Some(((1, 0), (2, 5))));

        state.marked = "wen".into();
        state.terminal_drag = true;
        state.drag_ticking = true;

        state.on_hub_open(true);

        assert!(state.marked.is_empty());
        assert!(!state.is_dragging());
        assert!(!state.drag_ticking);
        assert!(state.selection.is_none());
        assert!(state.terminal_anchor.is_none());
        assert!(state.terminal_anchor_view.is_none());
    }
}
