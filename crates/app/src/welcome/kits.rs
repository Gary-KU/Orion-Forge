//! A preference can offer installation, never grant SSH or run a tool.
use super::*;
use forge_remote_agent::install;
use std::path::Path;

const NAME: &str = "tool-preferences-v1";
const BAD: &str = "开发工具偏好无效，已保留原文件";
// The v1 wire format is indexed by the preference mask, including the original 0..=3.
const OPTIONS: [&[u8]; 8] = [
    b"ForgeTerm/Tools/1\nnone\n",
    b"ForgeTerm/Tools/1\nclangd\n",
    b"ForgeTerm/Tools/1\njdtls\n",
    b"ForgeTerm/Tools/1\nclangd,jdtls\n",
    b"ForgeTerm/Tools/1\nctags\n",
    b"ForgeTerm/Tools/1\nclangd,ctags\n",
    b"ForgeTerm/Tools/1\njdtls,ctags\n",
    b"ForgeTerm/Tools/1\nclangd,jdtls,ctags\n",
];
pub(crate) const CLANG: usize = 1;
pub(crate) const JAVA: usize = 2;
pub(crate) const CTAGS: usize = 4;
const TOOLS: [(&str, &str, usize); 3] = [
    ("clangd", "C/C++    clangd   [C]", CLANG),
    ("jdtls", "Java    JDT LS + JDK   [J]", JAVA),
    ("ctags", "Universal Ctags   [T]", CTAGS),
];

fn read(dir: &Path) -> Result<Option<usize>, String> {
    layout::check_config_path(dir)?;
    let file = dir.join(NAME);
    layout::inspect(&file, true, true)?;
    layout::read_limited(&file, 64)?
        .map(|data| {
            OPTIONS
                .iter()
                .position(|b| *b == data)
                .ok_or_else(|| BAD.into())
        })
        .transpose()
}

pub(crate) fn preferred() -> Result<usize, String> {
    Ok(read(&layout::config_directory()?)?.unwrap_or(0))
}

fn save_at(dir: &Path, old: usize, new: usize) -> Result<(), String> {
    let _lock = layout::lock(dir, true)?;
    let current = read(dir)?;
    if current.unwrap_or(0) != old {
        return Err("工具选择已在另一窗口更改，请重新打开欢迎页".into());
    }
    layout::commit_limited(dir, NAME, current.map(|v| OPTIONS[v]), OPTIONS[new], 64)
}

pub(super) struct Choices {
    initial: usize,
    selected: usize,
    versions: [Result<String, String>; TOOLS.len()],
}

impl Choices {
    pub(super) fn load() -> Self {
        let initial = preferred().unwrap_or_default();
        let versions = TOOLS.map(|(name, _, _)| {
            let dir = layout::config_directory()?;
            let mut found = Vec::new();
            for arch in ["x86_64", "aarch64"] {
                if let Some(bundle) = install::available(&dir, name, arch)? {
                    found.push(format!("{} · {arch}", bundle.version));
                }
            }
            if found.is_empty() {
                Err("安装时未选择此组件，请使用含工具的安装包".into())
            } else {
                Ok(found.join(" / "))
            }
        });
        Self {
            initial,
            selected: initial,
            versions,
        }
    }
    pub(super) fn toggle(&mut self, i: usize) -> Result<(), String> {
        let status = self.versions.get(i).ok_or(BAD)?;
        let bit = TOOLS[i].2;
        if self.selected & bit == 0
            && let Err(e) = status
        {
            return Err(e.clone());
        }
        self.selected ^= bit;
        Ok(())
    }
    pub(super) fn save(&mut self) -> Result<(), String> {
        if self.initial != self.selected {
            save_at(&layout::config_directory()?, self.initial, self.selected)?;
            self.initial = self.selected;
        }
        Ok(())
    }
    pub(super) fn panel(&self, p: Palette, compact: bool, cx: &mut Context<Workspace>) -> Div {
        let mut panel = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(5.))
            .text_size(px(12.))
            .child(
                div()
                    .text_color(rgb(p.secondary))
                    .child("Linux 随身工具 · 仅保存偏好，不授权部署或索引"),
            );
        for (i, (_, title, bit)) in TOOLS.into_iter().enumerate() {
            let selected = self.selected & bit != 0;
            let info = self.versions[i]
                .as_deref()
                .unwrap_or("未安装 · 查看说明")
                .to_owned();
            panel = panel.child(
                div()
                    .id(("welcome-kit", i))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .h(px(if compact { 32. } else { 36. }))
                    .px_2()
                    .gap_2()
                    .rounded(px(crate::view::R_SM))
                    .bg(if selected {
                        rgba(p.soft)
                    } else {
                        rgba((p.surface << 8) | 255)
                    })
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(16.))
                            .border_1()
                            .border_color(rgba(p.edge))
                            .rounded(px(forge_ui::R_XS))
                            .when(selected, |d| {
                                d.child(icon("check", crate::icons::IconSize::Marker, p.accent))
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_right()
                            .text_color(rgb(p.secondary))
                            .child(info),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.guide_action(Intent::Kit(i), cx))),
            );
        }
        panel.child(
            div()
                .text_color(rgb(p.secondary))
                .child("Ctags 适用于一般代码、Kotlin 和 DTS，也可在缺少编译数据库时查找符号。"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{CLANG, CTAGS, Choices, JAVA, NAME, read, save_at};

    #[test]
    fn ctags_round_trips_without_changing_legacy_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!((CLANG, JAVA, CTAGS), (1, 2, 4));
        let legacy = ["none", "clangd", "jdtls", "clangd,jdtls"];
        for (mask, names) in legacy.into_iter().enumerate() {
            let original = format!("ForgeTerm/Tools/1\n{names}\n");
            std::fs::write(dir.join(NAME), &original).unwrap();
            assert_eq!(read(dir).unwrap(), Some(mask));
            save_at(dir, mask, mask | CTAGS).unwrap();
            assert_eq!(read(dir).unwrap(), Some(mask | CTAGS));
            let prefix = if mask == 0 {
                String::new()
            } else {
                format!("{names},")
            };
            assert_eq!(
                std::fs::read_to_string(dir.join(NAME)).unwrap(),
                format!("ForgeTerm/Tools/1\n{prefix}ctags\n")
            );
            save_at(dir, mask | CTAGS, mask).unwrap();
            assert_eq!(std::fs::read(dir.join(NAME)).unwrap(), original.as_bytes());
        }
    }

    #[test]
    fn choice_is_not_consent_and_corrupt_or_concurrent_settings_survive() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(read(dir).unwrap(), None);
        save_at(dir, 0, CLANG | JAVA).unwrap();
        assert_eq!(read(dir).unwrap(), Some(3));
        assert!(save_at(dir, 0, CLANG).is_err());
        std::fs::write(dir.join(NAME), b"bad").unwrap();
        assert!(save_at(dir, 3, 0).is_err());
        assert_eq!(std::fs::read(dir.join(NAME)).unwrap(), b"bad");
    }
    #[test]
    fn missing_kit_never_silently_enabled() {
        let mut choices = Choices {
            initial: 0,
            selected: 0,
            versions: [
                Ok("20".into()),
                Err("missing".into()),
                Err("missing".into()),
            ],
        };
        assert!(choices.toggle(1).is_err());
        assert!(choices.toggle(2).is_err());
        assert!(choices.toggle(3).is_err());
        assert_eq!(choices.selected, 0);
        choices.toggle(0).unwrap();
        assert_eq!(choices.selected, CLANG);
        choices.versions[2] = Ok("6.1".into());
        choices.toggle(2).unwrap();
        assert_eq!(choices.selected, CLANG | CTAGS);
        choices.versions[2] = Err("missing".into());
        choices.toggle(2).unwrap();
        assert_eq!(choices.selected, CLANG);
        assert_eq!(choices.initial, 0);
    }
}
