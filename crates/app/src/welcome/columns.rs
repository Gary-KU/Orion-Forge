//! The right rail is a startup preference, independent of open tabs and SSH grants.
use super::*;
use std::path::Path;

const NAME: &str = "workspace-columns-v1";
const TWO: &[u8] = b"ForgeTerm/Columns/1\ntwo\n";
const THREE: &[u8] = b"ForgeTerm/Columns/1\nthree\n";
const DAMAGED: &str = "工作区栏位配置损坏或版本未知，已保留原文件";

fn read_at(dir: &Path) -> Result<Option<bool>, String> {
    layout::check_config_path(dir)?;
    let path = dir.join(NAME);
    layout::inspect(&path, true, true)?;
    match layout::read_limited(&path, 64)?.as_deref() {
        None => Ok(None),
        Some(TWO) => Ok(Some(false)),
        Some(THREE) => Ok(Some(true)),
        _ => Err(DAMAGED.into()),
    }
}

#[allow(dead_code)]
pub(crate) fn right_default() -> bool {
    layout::config_directory()
        .and_then(|dir| read_at(&dir))
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub(super) fn check() -> Result<(), String> {
    read_at(&layout::config_directory()?).map(|_| ())
}

fn save_at(dir: &Path, right: bool) -> Result<(), String> {
    let _lock = layout::lock(dir, true)?;
    let before = read_at(dir)?;
    if before == Some(right) {
        return Ok(());
    }
    let encode = |v| if v { THREE } else { TWO };
    layout::commit_limited(dir, NAME, before.map(encode), encode(right), 64)
}

pub(crate) fn save_right(right: bool) -> Result<(), String> {
    save_at(&layout::config_directory()?, right)
}

impl Guide {
    pub(super) fn columns(&self, p: Palette, compact: bool, cx: &mut Context<Workspace>) -> Div {
        let mut row = div().flex().flex_none().gap(px(8.));
        for (right, name, detail) in [
            (false, "标准", "右侧快捷键"),
            (true, "会话", "右侧会话与命令"),
        ] {
            let chosen = self.draft.right == right;
            let accent = if chosen { p.accent } else { p.secondary };
            // Small schematic of the actual arrangement, using only theme inks.
            let rail = || div().w(px(5.)).h_full().bg(rgb(accent));
            let diagram = div()
                .flex_none()
                .flex()
                .w(px(if compact { 26. } else { 32. }))
                .h(px(if compact { 19. } else { 23. }))
                .gap(px(2.))
                .child(rail())
                .child(div().flex_1().h_full().border_1().border_color(rgb(accent)))
                .when(right, |d| d.child(rail()));
            row = row.child(
                div()
                    .id(("welcome-columns", usize::from(right)))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(if compact { 7. } else { 11. }))
                    .h(px(if compact { 56. } else { 64. }))
                    .px(px(if compact { 9. } else { 13. }))
                    .rounded(px(crate::view::R_SM))
                    .border_1()
                    .border_color(rgba(p.edge))
                    .bg(rgb(p.surface))
                    .when(chosen, |d| d.bg(rgba(p.soft)))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(if chosen { p.active } else { p.hover })))
                    .active(move |s| s.bg(rgb(p.active)))
                    .child(diagram)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(14.))
                                    .child(name)
                                    .when(chosen, |d| {
                                        d.child(icon(
                                            "check",
                                            crate::icons::IconSize::Small,
                                            p.accent,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(p.secondary))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(detail),
                            ),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.guide_action(Intent::Columns(right), cx);
                    })),
            );
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::{NAME, THREE, TWO, read_at, save_at};
    use std::fs;

    #[test]
    fn default_two_columns_round_trip_and_bad_versions_survive() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        #[cfg(target_os = "macos")]
        let canonical = dir.canonicalize().unwrap();
        #[cfg(target_os = "macos")]
        let dir = canonical.as_path();
        let path = dir.join(NAME);
        assert_eq!(read_at(dir).unwrap(), None);
        save_at(dir, true).unwrap();
        assert_eq!(read_at(dir).unwrap(), Some(true));
        assert_eq!(fs::read(&path).unwrap(), THREE);
        save_at(dir, false).unwrap();
        assert_eq!(read_at(dir).unwrap(), Some(false));
        assert_eq!(fs::read(&path).unwrap(), TWO);
        for bad in [
            b"ForgeTerm/Columns/2\nthree\n".as_slice(),
            b"ForgeTerm/Columns/1\none\n",
            b"incomplete",
        ] {
            fs::write(&path, bad).unwrap();
            assert!(read_at(dir).is_err());
            assert!(save_at(dir, true).is_err());
            assert_eq!(fs::read(&path).unwrap(), bad);
        }
    }
}
