//! Project the visible slice only. Both lexers return the original characters,
//! so document coordinates are stable across highlighting and tab expansion.
use super::*;
#[cfg(test)]
use crate::appearance::{SelectionColors, Typography};

mod brackets;
mod gutter;
mod projection;
mod rows;
#[cfg(test)]
mod tests;

fn mix(a: u32, b: u32, weight: u32) -> u32 {
    let channel = |shift: u32| {
        let a = (a >> shift) & 255;
        let b = (b >> shift) & 255;
        ((a * (256 - weight) + b * weight + 128) >> 8) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// Background fill used for the active editor pane's current cursor row.
pub(super) fn active_row_bg(skin: Palette, has_jump: bool) -> u32 {
    if has_jump {
        mix(skin.canvas, skin.accent, 40)
    } else {
        mix(skin.canvas, skin.primary, 15)
    }
}

/// Find the faintest accent tint distinguishable from this canvas. Use the
/// normal text ink whenever it still contrasts with the selected background.
#[cfg(test)]
fn selection_colors(p: Palette) -> (u32, u32) {
    p.selection_colors(SelectionColors::default())
}

impl Editor {
    #[cfg(test)]
    pub(super) fn frame(
        &self,
        grid: (u16, u16),
        breakpoints: &[u32],
        skin: Palette,
        ty: Typography,
        wrap: bool,
    ) -> Frame {
        self.frame_with_selection(
            grid,
            breakpoints,
            skin,
            ty,
            wrap,
            SelectionColors::default(),
        )
    }

    #[cfg(test)]
    pub(super) fn frame_with_selection(
        &self,
        grid: (u16, u16),
        breakpoints: &[u32],
        skin: Palette,
        ty: Typography,
        wrap: bool,
        selection_style: SelectionColors,
    ) -> Frame {
        let prefs = appearance::Options {
            ty,
            wrap,
            selection: selection_style,
            ..Default::default()
        };
        self.frame_with_options(grid, breakpoints, skin, &prefs)
    }

    pub(super) fn frame_with_options(
        &self,
        grid: (u16, u16),
        breakpoints: &[u32],
        skin: Palette,
        prefs: &appearance::Options,
    ) -> Frame {
        self.frame_for_pane(grid, breakpoints, skin, prefs, true)
    }

    pub(super) fn frame_for_pane(
        &self,
        grid: (u16, u16),
        breakpoints: &[u32],
        skin: Palette,
        prefs: &appearance::Options,
        active: bool,
    ) -> Frame {
        projection::frame_for_pane(self, grid, breakpoints, skin, prefs, active)
    }
}
