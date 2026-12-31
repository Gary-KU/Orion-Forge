//! VS Code-style proportional minimap rendered via a 2×4 pixel micro-glyph
//! sheet into a cached BGRA `RenderImage`. Draws in one GPU sprite call and
//! keeps real character silhouettes (ascenders, x-height, punctuation, and
//! underscore gaps) instead of solid flat token bars.
use super::*;
use crate::{
    appearance::Typography,
    input::edit_width,
    theme::{Palette, Theme},
};
use image::{Frame as ImgFrame, RgbaImage};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::Arc,
};

pub(super) const WIDTH: f32 = 112.0;
pub(super) const PAD_LEFT: f32 = 4.0;
pub(super) const SCROLLBAR_W: f32 = 6.0;
pub(super) const MAX_COLS: usize = 100;
pub(super) const CODE_W: f32 = MAX_COLS as f32;
pub(super) const LINE_STEP: f32 = 3.0;
pub(super) const MAX_WINDOW_LINES: usize = 400;

const CHAR_PX_W: usize = 2;
const CHAR_PX_H: usize = 4;
const STEP_PX_Y: usize = 6;
const IMG_W: usize = MAX_COLS * CHAR_PX_W;

use forge_editor::token::{COMMENT as COMMENT_TOKEN, TEXT as TEXT_TOKEN};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub total: usize,
    pub visible: usize,
    pub cursor_line: usize,
    pub window_lines: usize,
    pub start: usize,
    pub rows_drawn: usize,
    pub pane_height: f32,
    pub slider_y: f32,
    pub slider_h: f32,
    pub thumb_y: f32,
    pub thumb_h: f32,
    use_frac: bool,
    slider_travel: f32,
}

impl Layout {
    pub(crate) fn compute(
        total: usize,
        top: usize,
        visible: usize,
        cursor_line: usize,
        pane_height: f32,
        frac_override: Option<f32>,
    ) -> Self {
        let pane_height = pane_height.max(1.0);
        let window_lines = ((pane_height / LINE_STEP).floor() as usize).clamp(1, MAX_WINDOW_LINES);
        let visible = visible.max(1);
        let max_top = total.saturating_sub(visible);
        let use_frac = frac_override.is_some();
        let frac = frac_override
            .unwrap_or_else(|| {
                if max_top == 0 {
                    0.0
                } else {
                    top as f32 / max_top as f32
                }
            })
            .clamp(0.0, 1.0);
        let thumb_h = if use_frac && total <= visible {
            (pane_height * 0.35).clamp(28.0_f32.min(pane_height), pane_height)
        } else {
            ((visible as f32 / total.max(1) as f32) * pane_height)
                .clamp(28.0_f32.min(pane_height), pane_height)
        };
        let thumb_y = frac * (pane_height - thumb_h).max(0.0);

        let (start, rows_drawn, slider_y, slider_h, slider_travel) = if total <= window_lines {
            let shown = visible.min(total.max(1));
            let slider_h = (shown as f32 * LINE_STEP).clamp(16.0_f32.min(pane_height), pane_height);
            let img_h = total as f32 * LINE_STEP;
            let travel = (img_h - slider_h).max(0.0);
            if use_frac {
                let slider_y = (frac * travel).clamp(0.0, travel);
                (0, total, slider_y, slider_h, travel)
            } else {
                let slider_y = (top as f32 * LINE_STEP).clamp(0.0, travel);
                (0, total, slider_y, slider_h, travel)
            }
        } else {
            let max_start = total - window_lines;
            let start = (frac * max_start as f32).round() as usize;
            let slider_h = (visible as f32 * LINE_STEP).clamp(
                24.0_f32.min(pane_height),
                (pane_height * 0.45).max(24.0).min(pane_height),
            );
            let travel = (pane_height - slider_h).max(0.0);
            let slider_y = frac * travel;
            (start, window_lines, slider_y, slider_h, travel)
        };

        Self {
            total,
            visible,
            cursor_line,
            window_lines,
            start,
            rows_drawn,
            pane_height,
            slider_y,
            slider_h,
            thumb_y,
            thumb_h,
            use_frac,
            slider_travel,
        }
    }

    pub(super) fn img_height(&self) -> f32 {
        self.rows_drawn as f32 * LINE_STEP
    }

    pub(crate) fn scroll_frac(&self, y_local: f32, grab_offset: f32) -> f64 {
        if self.use_frac {
            if self.slider_travel <= 0.0 {
                0.0
            } else {
                ((y_local - grab_offset) / self.slider_travel).clamp(0.0, 1.0) as f64
            }
        } else if self.total <= self.window_lines {
            let line = ((y_local - grab_offset) / LINE_STEP).max(0.0);
            let max_top = self.total.saturating_sub(self.visible);
            if max_top == 0 {
                0.0
            } else {
                (line as f64 / max_top as f64).clamp(0.0, 1.0)
            }
        } else {
            let travel = (self.pane_height - self.slider_h).max(1.0);
            ((y_local - grab_offset) / travel).clamp(0.0, 1.0) as f64
        }
    }

    pub(crate) fn grab_offset(&self, y_local: f32) -> f32 {
        let delta = y_local - self.slider_y;
        if (0.0..=self.slider_h).contains(&delta) {
            delta
        } else {
            self.slider_h * 0.5
        }
    }
}

pub(super) struct DrawnMinimap {
    pub layout: Layout,
    pub image: Option<Arc<RenderImage>>,
}

struct CacheKey {
    doc_id: Weak<()>,
    revision: u64,
    fold_rev: u64,
    has_tree: bool,
    start: usize,
    rows: usize,
    theme: Theme,
    tab_width: usize,
}

#[derive(Default)]
pub(crate) struct MinimapCache {
    inner: RefCell<Option<(CacheKey, Arc<RenderImage>)>>,
    pending_drop: RefCell<Vec<Arc<RenderImage>>>,
}

impl MinimapCache {
    pub(super) fn take_dropped(&self) -> Vec<Arc<RenderImage>> {
        self.pending_drop.borrow_mut().drain(..).collect()
    }

    pub(crate) fn clear(&self) {
        if let Some((_, old)) = self.inner.borrow_mut().take() {
            self.pending_drop.borrow_mut().push(old);
        }
    }

    fn matches(&self, key: &CacheKey) -> Option<Arc<RenderImage>> {
        let guard = self.inner.borrow();
        let (cached, img) = guard.as_ref()?;
        if cached.doc_id.ptr_eq(&key.doc_id)
            && cached.revision == key.revision
            && cached.fold_rev == key.fold_rev
            && cached.has_tree == key.has_tree
            && cached.start == key.start
            && cached.rows == key.rows
            && cached.theme == key.theme
            && cached.tab_width == key.tab_width
        {
            Some(img.clone())
        } else {
            None
        }
    }

    fn store(&self, key: CacheKey, image: Arc<RenderImage>) {
        if let Some((_, old)) = self.inner.borrow_mut().replace((key, image)) {
            self.pending_drop.borrow_mut().push(old);
        }
    }
}

impl Editor {
    pub(super) fn wrap_minimap_frac(&self, grid: (u16, u16), ty: Typography) -> Option<f32> {
        let wrap = wrapped::Wrap::new(grid, self.typography(ty));
        let end = wrap.last_page_folded(&self.doc, &self.folding.state, usize::from(grid.1));
        (end > 0.).then(|| {
            (wrapped::Wrap::position_folded(
                &self.doc,
                &self.folding.state,
                self.top,
                self.wrap_start,
            ) / end) as f32
        })
    }

    pub(super) fn minimap_image(
        &self,
        cache: &MinimapCache,
        grid: (u16, u16),
        pane_height: f32,
        theme: Theme,
        ty: Typography,
        frac_override: Option<f32>,
    ) -> DrawnMinimap {
        let (top_vis, total) = self.top_visual();
        let visible = grid.1.max(1) as usize;
        let cursor_line = if self.folding.state.is_empty() {
            self.doc.cursor().0
        } else {
            let safe = self.folding.state.snap_backward(self.doc.cursor().0);
            self.folding.state.doc_to_visual(safe).unwrap_or(0)
        };
        let layout = Layout::compute(
            total,
            top_vis,
            visible,
            cursor_line,
            pane_height,
            frac_override,
        );
        if layout.rows_drawn == 0 {
            return DrawnMinimap {
                layout,
                image: None,
            };
        }
        let revision = self.doc.stamp().0;
        let fold_rev = self.folding.state.fold_rev();
        let tree = self.colors.at(revision);
        let has_tree = tree.is_some();
        let tab_width = ty.tab_width.max(1);
        let key = CacheKey {
            doc_id: Rc::downgrade(&self.read_id),
            revision,
            fold_rev,
            has_tree,
            start: layout.start,
            rows: layout.rows_drawn,
            theme,
            tab_width,
        };
        if let Some(hit) = cache.matches(&key) {
            return DrawnMinimap {
                layout,
                image: Some(hit),
            };
        }
        let skin = theme.palette();
        let path = self.origin.language_path();
        let buf = rasterize(
            &self.doc,
            &self.folding.state,
            tree,
            &path,
            skin,
            layout.start,
            layout.rows_drawn,
            tab_width,
        );
        let image = Arc::new(RenderImage::new(vec![ImgFrame::new(buf)]));
        cache.store(key, image.clone());
        DrawnMinimap {
            layout,
            image: Some(image),
        }
    }
}

fn token_weight(raw: u32, light: bool) -> u8 {
    match (raw, light) {
        (COMMENT_TOKEN, false) => 162,
        (COMMENT_TOKEN, true) => 176,
        (TEXT_TOKEN, false) => 196,
        (TEXT_TOKEN, true) => 206,
        (_, false) => 222,
        (_, true) => 232,
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize(
    doc: &Document,
    folds: &forge_editor::folding::FoldState,
    tree: Option<&forge_editor::Syntax>,
    path: &std::path::Path,
    skin: Palette,
    start: usize,
    rows: usize,
    tab_width: usize,
) -> RgbaImage {
    let img_h = (rows * STEP_PX_Y).max(STEP_PX_Y);
    let mut pixels = vec![0u8; IMG_W * img_h * 4];
    let light = skin.is_light();
    let line_count = doc.line_count();
    let mut cur = if folds.is_empty() {
        (start < line_count).then_some(start)
    } else {
        folds.visual_to_doc(start, line_count)
    };

    for row_idx in 0..rows {
        let Some(line) = cur else { break };
        cur = if folds.is_empty() {
            (line + 1 < line_count).then_some(line + 1)
        } else {
            folds.next_visible(line, line_count)
        };
        let chars = doc.line_chars(line).count();
        if chars == 0 {
            continue;
        }
        let runs: Vec<(String, u32)> = if let Some(tree) = tree {
            tree.line_slice(line, 0..chars)
        } else {
            forge_editor::highlight_for_path(path, &doc.line(line))
        };
        let y_base = row_idx * STEP_PX_Y;
        let mut col = 0usize;
        'runs: for (text, raw_color) in runs {
            let color = skin.ink(raw_color, true);
            let r = ((color >> 16) & 255) as u8;
            let g = ((color >> 8) & 255) as u8;
            let b = (color & 255) as u8;
            let weight = token_weight(raw_color, light);
            for ch in text.chars() {
                let width = edit_width(ch, col, tab_width);
                if width == 0 {
                    continue;
                }
                if col >= MAX_COLS {
                    break 'runs;
                }
                if !ch.is_whitespace() {
                    let is_punct = ch.is_ascii_punctuation();
                    let w = if is_punct && raw_color == TEXT_TOKEN {
                        ((u16::from(weight) * 185) / 255) as u8
                    } else {
                        weight
                    };
                    if width == 1 {
                        let mask = glyph_mask(ch);
                        blit_mask(
                            &mut pixels,
                            IMG_W,
                            col * CHAR_PX_W,
                            y_base,
                            &mask,
                            b,
                            g,
                            r,
                            w,
                        );
                    } else {
                        let (left, right) = wide_mask(ch);
                        blit_mask(
                            &mut pixels,
                            IMG_W,
                            col * CHAR_PX_W,
                            y_base,
                            &left,
                            b,
                            g,
                            r,
                            w,
                        );
                        if col + 1 < MAX_COLS {
                            blit_mask(
                                &mut pixels,
                                IMG_W,
                                (col + 1) * CHAR_PX_W,
                                y_base,
                                &right,
                                b,
                                g,
                                r,
                                w,
                            );
                        }
                    }
                }
                col += width;
            }
        }
    }

    RgbaImage::from_raw(IMG_W as u32, img_h as u32, pixels)
        .expect("minimap buffer dimensions match")
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn blit_mask(
    pixels: &mut [u8],
    stride_px: usize,
    x: usize,
    y: usize,
    mask: &[u8; 8],
    b: u8,
    g: u8,
    r: u8,
    weight: u8,
) {
    for row in 0..CHAR_PX_H {
        let line_off = (y + row) * stride_px + x;
        for dx in 0..CHAR_PX_W {
            let m = mask[row * CHAR_PX_W + dx];
            if m == 0 {
                continue;
            }
            let a = ((u16::from(m) * u16::from(weight) + 127) / 255) as u8;
            if a == 0 {
                continue;
            }
            let idx = (line_off + dx) * 4;
            // GPUI RenderImage expects straight-alpha BGRA bytes.
            pixels[idx] = b;
            pixels[idx + 1] = g;
            pixels[idx + 2] = r;
            pixels[idx + 3] = a;
        }
    }
}

/// 4×2 coverage masks modeled after VS Code's minimap character sheet.
/// Uppercase and digits fill all 4 rows; lowercase x-height leaves row 0
/// open; ascenders touch row 0 lightly; punctuation stays crisp and airy.
fn glyph_mask(ch: char) -> [u8; 8] {
    match ch {
        // Uppercase (full 4 rows, varied ink structure)
        'I' => [145, 145, 95, 95, 95, 95, 145, 145],
        'H' | 'N' | 'U' => [205, 200, 195, 185, 200, 195, 180, 180],
        'M' | 'W' => [225, 220, 235, 235, 215, 215, 200, 205],
        'O' | 'Q' => [185, 185, 200, 195, 195, 200, 185, 190],
        'C' | 'G' => [190, 150, 205, 65, 205, 125, 185, 165],
        'D' => [215, 160, 200, 190, 200, 190, 215, 160],
        'B' | 'R' => [215, 175, 220, 180, 215, 165, 210, 170],
        'E' | 'F' => [
            220,
            185,
            215,
            130,
            205,
            75,
            if ch == 'E' { 215 } else { 180 },
            if ch == 'E' { 180 } else { 30 },
        ],
        'L' => [205, 25, 205, 25, 205, 35, 210, 185],
        'T' => [215, 215, 95, 95, 95, 95, 95, 95],
        'P' => [215, 180, 215, 165, 215, 110, 200, 20],
        'S' | 'Z' => [195, 185, 170, 130, 125, 175, 190, 195],
        'A' => [110, 110, 190, 190, 220, 220, 205, 205],
        'V' | 'Y' => [195, 195, 165, 165, 130, 130, 115, 115],
        'K' | 'X' => [195, 175, 205, 140, 200, 155, 190, 180],
        'J' => [35, 190, 20, 195, 120, 195, 165, 160],
        // Digits (full height, slightly lighter than heavy caps)
        '0' | '8' => [175, 175, 195, 195, 195, 195, 175, 175],
        '1' => [95, 155, 45, 155, 45, 155, 145, 165],
        '2' | '3' | '5' => [175, 175, 110, 180, 165, 145, 185, 175],
        '4' => [145, 175, 195, 195, 190, 195, 40, 175],
        '6' | '9' => [170, 160, 195, 125, 195, 195, 170, 175],
        '7' => [190, 195, 35, 175, 85, 145, 110, 90],
        // Lowercase ascenders
        'b' | 'd' => [
            if ch == 'b' { 145 } else { 20 },
            if ch == 'd' { 145 } else { 20 },
            185,
            185,
            185,
            185,
            180,
            180,
        ],
        'h' | 'k' => [145, 20, 195, 150, 190, 155, 185, 160],
        'f' | 't' => [95, 125, 170, 145, 125, 75, 125, 105],
        'l' => [100, 90, 100, 90, 100, 90, 115, 105],
        'i' => [95, 95, 25, 25, 125, 110, 130, 115],
        // Lowercase descenders
        'g' | 'q' | 'p' | 'y' => [0, 0, 180, 175, 185, 185, 170, 170],
        'j' => [75, 105, 0, 120, 20, 130, 120, 125],
        // Lowercase x-height (row 0 empty -> authentic visual rhythm!)
        'a' | 'e' | 'o' | 's' | 'z' => [0, 0, 170, 165, 185, 175, 175, 165],
        'c' | 'r' | 'u' | 'v' | 'x' => [0, 0, 170, 115, 165, 120, 165, 135],
        'm' | 'w' => [0, 0, 210, 210, 215, 215, 195, 195],
        'n' => [0, 0, 190, 175, 185, 175, 175, 170],
        // Punctuation & symbols (delicate, leaves breathing room!)
        '_' => [0, 0, 0, 0, 0, 0, 88, 88],
        '-' | '~' => [0, 0, 0, 0, 120, 120, 0, 0],
        '=' => [0, 0, 115, 115, 0, 0, 105, 105],
        '.' => [0, 0, 0, 0, 0, 0, 115, 20],
        ',' => [0, 0, 0, 0, 0, 0, 35, 125],
        ':' | ';' => [0, 0, 115, 0, 0, 0, 115, 0],
        '\'' | '`' => [95, 35, 70, 20, 0, 0, 0, 0],
        '"' => [115, 115, 85, 85, 0, 0, 0, 0],
        '(' | '[' | '{' => [65, 115, 125, 45, 125, 45, 65, 115],
        ')' | ']' | '}' => [115, 65, 45, 125, 45, 125, 115, 65],
        '|' => [90, 90, 90, 90, 90, 90, 90, 90],
        '/' => [20, 130, 55, 110, 110, 55, 130, 20],
        '\\' => [130, 20, 110, 55, 55, 110, 20, 130],
        '+' => [0, 0, 75, 75, 140, 140, 75, 75],
        '*' => [95, 95, 145, 145, 70, 70, 0, 0],
        '#' => [180, 180, 215, 215, 215, 215, 180, 180],
        '@' => [170, 170, 205, 185, 205, 195, 165, 130],
        '&' | '%' | '$' => [165, 155, 180, 165, 170, 180, 165, 175],
        '!' => [115, 40, 115, 35, 40, 10, 110, 35],
        '?' => [140, 145, 35, 140, 85, 45, 85, 20],
        '<' | '>' => [55, 105, 135, 135, 135, 135, 55, 105],
        '^' => [110, 110, 145, 145, 0, 0, 0, 0],
        _ if ch.is_ascii_uppercase() => [185, 185, 195, 195, 195, 195, 185, 185],
        _ if ch.is_alphanumeric() => [0, 0, 175, 170, 180, 175, 175, 170],
        _ => [80, 80, 135, 135, 135, 135, 80, 80],
    }
}

fn wide_mask(ch: char) -> ([u8; 8], [u8; 8]) {
    let seed = (ch as u32) & 3;
    match seed {
        0 => (
            [140, 185, 205, 165, 190, 215, 160, 145],
            [175, 135, 165, 205, 215, 180, 145, 170],
        ),
        1 => (
            [165, 155, 185, 210, 160, 190, 190, 135],
            [155, 175, 210, 160, 195, 175, 145, 190],
        ),
        2 => (
            [180, 175, 155, 205, 210, 150, 170, 185],
            [170, 185, 195, 145, 165, 210, 180, 160],
        ),
        _ => (
            [135, 195, 190, 180, 175, 195, 155, 165],
            [195, 145, 180, 195, 190, 165, 165, 150],
        ),
    }
}

/// Paint the minimap panel, crisp cached glyph image, cursor line tick,
/// VS Code translucent viewport slider, and subtle right-edge scrollbar.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    drawn: &DrawnMinimap,
    bounds_right: f32,
    top: f32,
    minimap_width: f32,
    skin: Palette,
    hovered: bool,
    dragging: bool,
    cursor_bar: bool,
    window: &mut Window,
) {
    let layout = drawn.layout;
    let m_left = bounds_right - minimap_width;
    let m_h = layout.pane_height;
    let light = skin.is_light();

    // Whisper-soft backdrop wash keeps minimap legible over custom wallpapers.
    let bg_alpha = if light { 0x36 } else { 0x4c };
    window.paint_quad(fill(
        box_at(m_left, top, minimap_width, m_h),
        rgba((skin.canvas << 8) | bg_alpha),
    ));
    window.paint_quad(fill(
        box_at(m_left, top, 1.0, m_h),
        rgba((skin.edge & 0xffff_ff00) | 0x26),
    ));

    // Faint current-line tick (mirrors VS Code overview/minimap highlight).
    if cursor_bar
        && layout.cursor_line >= layout.start
        && layout.cursor_line < layout.start + layout.rows_drawn
    {
        let cy = top + (layout.cursor_line - layout.start) as f32 * LINE_STEP;
        window.paint_quad(fill(
            box_at(m_left + PAD_LEFT, cy, CODE_W, LINE_STEP),
            rgba((skin.primary << 8) | if light { 0x12 } else { 0x16 }),
        ));
    }

    // Crisp 2× supersampled character preview image.
    if let Some(image) = &drawn.image {
        let img_h = layout.img_height().min(m_h);
        let _ = window.paint_image(
            box_at(m_left + PAD_LEFT, top, CODE_W, img_h),
            Corners::default(),
            image.clone(),
            0,
            false,
        );
    }

    // Soft translucent viewport slider with a subtle 1 px perimeter border
    // (accent-tinted while dragging) so it reads crisply on dark and light themes.
    let slider_alpha = if dragging {
        if light { 0x3a } else { 0x42 }
    } else if hovered {
        if light { 0x2a } else { 0x32 }
    } else if light {
        0x18
    } else {
        0x20
    };
    let slider_base = if light { skin.primary } else { skin.secondary };
    let slider_border = if dragging {
        rgba((skin.accent << 8) | if light { 0xa8 } else { 0xb8 })
    } else if hovered {
        rgba((skin.accent << 8) | if light { 0x58 } else { 0x68 })
    } else {
        rgba(skin.edge)
    };
    let slider_w = CODE_W + PAD_LEFT;
    let sy = top + layout.slider_y;
    window.paint_quad(
        fill(
            box_at(m_left, sy, slider_w, layout.slider_h),
            rgba((slider_base << 8) | slider_alpha),
        )
        .border_widths(px(1.0))
        .border_color(slider_border),
    );

    // Ultra-clean slim scrollbar on the far right edge (hidden when all visible lines fit).
    if layout.total > layout.visible || layout.use_frac {
        let track_x = bounds_right - SCROLLBAR_W;
        let thumb_inset = 1.0;
        let thumb_w = SCROLLBAR_W - thumb_inset * 2.0;
        let thumb_color = if dragging {
            (skin.accent << 8) | 0xe6
        } else if hovered {
            (slider_base << 8) | 0xa8
        } else {
            (slider_base << 8) | 0x60
        };
        window.paint_quad(fill(
            box_at(track_x, top, SCROLLBAR_W, m_h),
            rgba((slider_base << 8) | 0x12),
        ));
        window.paint_quad(
            fill(
                box_at(
                    track_x + thumb_inset,
                    top + layout.thumb_y,
                    thumb_w,
                    layout.thumb_h,
                ),
                rgba(thumb_color),
            )
            .corner_radii(px(thumb_w * 0.5)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn editor(source: &str) -> Box<Editor> {
        let file = RemoteFile {
            host: "fixture".into(),
            path: "./demo.c".into(),
        };
        let tab = Tab::from_remote(file, source.into()).unwrap();
        let Content::Code(ed) = tab.content else {
            panic!()
        };
        ed
    }

    #[test]
    fn glyph_sheet_distinguishes_caps_lowercase_underscore_and_dots() {
        let cap = glyph_mask('A');
        let lower = glyph_mask('a');
        let under = glyph_mask('_');
        let dot = glyph_mask('.');
        assert!(cap[0] > 0 && cap[1] > 0);
        assert_eq!(lower[0], 0);
        assert_eq!(lower[1], 0);
        assert!(lower[2] > 0);
        assert!(under[..6].iter().all(|&v| v == 0) && under[6] > 0);
        assert!(dot[..6].iter().all(|&v| v == 0) && dot[6] > 0);
    }

    #[test]
    fn proportional_layout_moves_continuously_from_top_to_bottom() {
        let top = Layout::compute(1000, 0, 40, 0, 600.0, None);
        let mid = Layout::compute(1000, 480, 40, 480, 600.0, None);
        let end = Layout::compute(1000, 960, 40, 960, 600.0, None);
        assert_eq!(top.start, 0);
        assert_eq!(top.slider_y, 0.0);
        assert!(mid.start > top.start && mid.start < end.start);
        assert!(mid.slider_y > top.slider_y && mid.slider_y < end.slider_y);
        assert_eq!(end.start, 1000 - end.window_lines);
        assert!((end.slider_y + end.slider_h - 600.0).abs() < 0.1);
        assert!((end.scroll_frac(600.0, end.slider_h * 0.5) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn short_file_shows_all_lines_from_zero() {
        let layout = Layout::compute(30, 0, 20, 5, 600.0, None);
        assert_eq!(layout.start, 0);
        assert_eq!(layout.rows_drawn, 30);
        assert_eq!(layout.slider_y, 0.0);
        assert!((layout.slider_h - 60.0).abs() < 0.1);
    }

    #[test]
    fn short_wrapped_file_uses_frac_override_and_min_thumb_height() {
        let wrapped = Layout::compute(30, 0, 20, 0, 600.0, Some(0.5));
        assert!((wrapped.slider_y - 15.0).abs() < 0.1);
        assert!((wrapped.scroll_frac(wrapped.slider_y, 0.0) - 0.5).abs() < 1e-4);

        let long_lines = Layout::compute(5, 0, 20, 0, 600.0, Some(0.5));
        assert_eq!(long_lines.slider_y, 0.0);
        assert!(long_lines.thumb_y > 0.0);
        assert_eq!(long_lines.scroll_frac(100.0, 0.0), 0.0);

        let huge = Layout::compute(50_000, 0, 20, 0, 600.0, None);
        assert!((huge.thumb_h - 28.0).abs() < 0.01);
    }

    #[test]
    fn rasterizer_uses_theme_ink_and_leaves_spaces_transparent() {
        let ed = editor("CONFIG_TEST_FLAG=y\n\n# comment\n");
        let dark = Theme::ModernDark.palette();
        let light = Theme::ModernLight.palette();
        let empty_folds = forge_editor::folding::FoldState::new();
        let buf_dark = rasterize(
            &ed.doc,
            &empty_folds,
            None,
            &ed.origin.language_path(),
            dark,
            0,
            3,
            4,
        );
        let buf_light = rasterize(
            &ed.doc,
            &empty_folds,
            None,
            &ed.origin.language_path(),
            light,
            0,
            3,
            4,
        );
        assert_eq!(buf_dark.width(), IMG_W as u32);
        assert_eq!(buf_dark.height(), (3 * STEP_PX_Y) as u32);
        // Blank line stays completely transparent.
        for x in 0..IMG_W {
            assert_eq!(buf_dark.get_pixel(x as u32, STEP_PX_Y as u32)[3], 0);
        }
        // Theme ink differs between dark and light palettes.
        let non_empty_dark = buf_dark.pixels().find(|p| p[3] > 0).unwrap();
        let non_empty_light = buf_light.pixels().find(|p| p[3] > 0).unwrap();
        assert_ne!(non_empty_dark.0[..3], non_empty_light.0[..3]);
        // Comment row uses lower peak alpha than code row.
        let code_max = (0..IMG_W)
            .flat_map(|x| (0..CHAR_PX_H).map(move |y| (x, y)))
            .map(|(x, y)| buf_dark.get_pixel(x as u32, y as u32)[3])
            .max()
            .unwrap();
        let comment_max = (0..IMG_W)
            .flat_map(|x| (0..CHAR_PX_H).map(move |y| (x, 2 * STEP_PX_Y + y)))
            .map(|(x, y)| buf_dark.get_pixel(x as u32, y as u32)[3])
            .max()
            .unwrap();
        assert!(comment_max < code_max);
    }

    #[test]
    fn cache_reuses_identical_image_and_drops_replaced_one() {
        let mut ed = editor("fn main() { let x = 1; }\n");
        let cache = MinimapCache::default();
        let first = ed.minimap_image(
            &cache,
            (80, 20),
            300.0,
            Theme::ModernDark,
            Typography::default(),
            None,
        );
        assert!(cache.take_dropped().is_empty());
        let second = ed.minimap_image(
            &cache,
            (80, 20),
            300.0,
            Theme::ModernDark,
            Typography::default(),
            None,
        );
        assert!(cache.take_dropped().is_empty());
        assert_eq!(
            first.image.as_ref().unwrap().id,
            second.image.as_ref().unwrap().id
        );
        ed.doc.insert("// edit\n");
        let third = ed.minimap_image(
            &cache,
            (80, 20),
            300.0,
            Theme::ModernDark,
            Typography::default(),
            None,
        );
        let dropped = cache.take_dropped();
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].id, first.image.as_ref().unwrap().id);
        assert_ne!(
            third.image.as_ref().unwrap().id,
            first.image.as_ref().unwrap().id
        );
    }
}
