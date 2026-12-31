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
