//! Workbench metrics stay fixed when focus moves between panes.
use crate::appearance::{Face, Typography};

/// GPUI resolves this to the platform's UI family, including locale fallbacks.
#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub(crate) use linux::init_linux;

pub(crate) fn ui() -> &'static str {
    #[cfg(target_os = "linux")]
    if let Some(f) = linux::SYSTEM.get() {
        return f.ui;
    }
    ".SystemUIFont"
}

/// Paths, accelerators and ordinals use the same stable monospace family.
pub(crate) fn mono() -> &'static str {
    Face::default().render_family()
}

pub(crate) const FIELD_SIZE: f32 = 15.;
pub(crate) const FIELD_LINE: f32 = 21.;
pub(crate) const ORDINAL_SIZE: f32 = 11.;

// Reserve the same advance in the tab strip and the sessions column. The latter
// rounds the column once, then right-aligns the actual shaped run inside it.
pub(crate) fn ordinal_width(digits: usize) -> f32 {
    digits as f32 * 6.1
}

pub(crate) fn pane(ty: &Typography, editor: bool) -> Face {
    if editor { ty.editor } else { ty.terminal }
}

impl Face {
    /// Keep the requested family in the file, use the same resolved face for
    /// drawing, the caret, IME and hit testing.
    pub(crate) fn render_family(self) -> &'static str {
        if self.custom.is_none() {
            #[cfg(target_os = "linux")]
            if let Some(f) = linux::SYSTEM.get()
                && let Some(&family) = f.grid.get(self.family as usize)
            {
                return family;
            }
        }
        self.name()
    }
    /// Logical pixels per terminal column. Keep font shaping, IME, pointer
    /// coordinates and the PTY on one grid. GPUI applies DPI scaling once.
    pub(crate) fn cell(self) -> f32 {
        // Monospace advance in em. In particular, Consolas at 13 px needs
        // 7 px, while Cascadia Mono at the same size needs 8 px.
        let advance = match self.render_family() {
            "Consolas" => 1126. / 2048.,
            "Cascadia Mono" => 1200. / 2048.,
            "JetBrains Mono" => 600. / 1000.,
            "Lucida Console" => 1234. / 2048.,
            "DejaVu Sans Mono" | "Menlo" => 1233. / 2048.,
            "Courier New" => 1229. / 2048.,
            _ => 0.6,
        };
        (f32::from(self.size) * advance).round()
    }
}

/// Gently step a pane's font down while displayed in a narrow side-by-side
/// split so ~80 columns fit comfortably without altering saved preferences.
pub(crate) fn fit_split(base: Face, width: f32, editor: bool) -> Face {
    let target_cols = if editor { 82.0 } else { 80.0 };
    // Never shrink code below the editor default unless the user chose a smaller size.
    let floor = if editor { Face::default().size } else { 11 };
    let min_size = base.size.saturating_sub(3).max(floor).min(base.size);
    let mut face = base;
    let usable = (width - 28.0).max(0.0);
    while face.size > min_size && usable / face.cell() < target_cols {
        face.zoom(-1);
    }
    face
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_and_face_selection_are_local_to_each_pane_role() {
        let controls = mono();
        let mut ty = Typography {
            editor: Face {
                family: 1,
                custom: None,
                size: 19,
                height: 26,
            },
            terminal: Face {
                family: 2,
                custom: None,
                size: 14,
                height: 19,
            },
            ..Typography::default()
        };
        let shell = pane(&ty, false);
        ty.editor.zoom(2);
        assert_eq!(pane(&ty, false), shell);
        let code = pane(&ty, true);
        assert_eq!((code.family, code.size, code.height), (1, 21, 29));
        ty.terminal.zoom(-1);
        assert_eq!(pane(&ty, true), code);
        assert_eq!(pane(&ty, false).size, 13);
        assert_eq!(mono(), controls);
    }

    #[test]
    fn terminal_starts_in_cascadia_and_reset_does_not_touch_editor() {
        let mut ty = Typography::default();
        let f = ty.terminal;
        assert_eq!(
            (f.name(), f.size, f.height, f.cell()),
            ("Cascadia Mono", 14, 20, 8.)
        );
        assert_eq!(Face::for_pane(false), f);
        ty.terminal = Face::COMPACT;
        ty.terminal.zoom(3);
        ty.terminal.reset_zoom(false);
        assert_eq!(ty.terminal, Face { family: 0, ..f });
        assert_eq!(ty.editor, Face::default());
    }

    #[test]
    fn jetbrains_and_custom_families_use_a_stable_integer_grid() {
        let jetbrains = Face {
            family: 2,
            custom: None,
            size: 16,
            height: 21,
        };
        assert_eq!(
            (jetbrains.name(), jetbrains.cell()),
            ("JetBrains Mono", 10.)
        );
        let custom = Face {
            family: 0,
            custom: Some(Face::custom_font("JetBrains Mono NL").unwrap()),
            size: 16,
            height: 21,
        };
        assert_eq!(custom.render_family(), "JetBrains Mono NL");
        assert_eq!(custom.bounded(), custom);
        let invalid = Face {
            custom: Some("\n"),
            ..custom
        };
        assert_eq!(invalid.bounded().custom, None);
    }

    #[test]
    fn compact_session_column_keeps_its_pixel_budget() {
        assert_eq!(ordinal_width(2).round(), 12.);
        assert_eq!(ordinal_width(3).round(), 18.);
        assert_eq!(ordinal_width(4).round(), 24.);
    }

    #[test]
    fn compact_uses_the_consolas_grid_and_zoom_preserves_leading() {
        let mut f = Face::COMPACT;
        assert_eq!((f.name(), f.size, f.height), ("Consolas", 13, 15));
        assert_eq!(f.cell(), 7.);
        assert_eq!(Face { family: 1, ..f }.cell(), 8.);
        assert_eq!(Face::default().cell(), 7.);
        f.zoom(1);
        assert_eq!((f.cell(), f.height), (8., 18));
        f.zoom(-1);
        assert_eq!((f.size, f.cell()), (13, 7.));
        assert!(f.height >= 16);
        for family in 0..Face::FAMILIES.len() {
            let mut face = Face {
                family: family as u8,
                ..f
            };
            let mut last = 0.;
            for size in 10..=30 {
                face.size = size;
                assert!(face.cell() >= last && face.cell() >= 5.);
                last = face.cell();
            }
        }
    }

    #[test]
    fn fit_split_steps_down_only_when_narrow_and_respects_floor() {
        let term = Face::TERMINAL; // Cascadia Mono 14px, cell 8px
        assert_eq!(fit_split(term, 900., false), term);
        let narrow = fit_split(term, 600., false);
        assert!(narrow.size < term.size && narrow.size >= 11);
        assert!((600. - 28.) / narrow.cell() >= 80.);
        let tiny = fit_split(term, 240., false);
        assert_eq!(tiny.size, 11);
    }

    #[test]
    fn editor_defaults_and_resets_to_13_even_in_narrow_splits() {
        let mut code = Typography::default().editor;
        assert_eq!(code.size, 13);
        for width in [960., 540., 240.] {
            assert_eq!(fit_split(code, width, true), code);
        }
        code.zoom(2);
        assert_eq!(fit_split(code, 240., true).size, 13);
        code.reset_zoom(true);
        assert_eq!(code.size, 13);
        assert_eq!(fit_split(Face::COMPACT, 240., true), Face::COMPACT);
    }
}
