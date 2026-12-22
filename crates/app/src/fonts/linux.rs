//! GPUI's Linux .SystemUIFont resolves to IBM Plex Sans. A minimal WSL
//! distribution often lacks both that family and a Chinese fallback.
use super::Face;
use std::{borrow::Cow, path::Path, sync::OnceLock};

pub(super) struct Families {
    pub ui: &'static str,
    pub grid: [&'static str; Face::FAMILIES.len()],
}
pub(super) static SYSTEM: OnceLock<Families> = OnceLock::new();

fn choose(available: &[String]) -> Families {
    let has = |face: &str| available.iter().any(|s| s == face);
    let ui = [
        "Microsoft YaHei UI",
        "Microsoft YaHei",
        "Noto Sans CJK SC",
        "Source Han Sans SC",
        "WenQuanYi Micro Hei",
        "Inter",
        "Ubuntu Sans",
        "IBM Plex Sans",
    ]
    .into_iter()
    .find(|s| has(s))
    .unwrap_or(".SystemUIFont");
    let mono = [
        "Cascadia Mono",
        "JetBrains Mono",
        "Source Code Pro",
        "Noto Sans Mono",
        "DejaVu Sans Mono",
    ]
    .into_iter()
    .find(|s| has(s))
    .unwrap_or("DejaVu Sans Mono");
    Families {
        ui,
        grid: Face::FAMILIES.map(|name| if has(name) { name } else { mono }),
    }
}

pub(crate) fn init_linux(cx: &gpui::App) {
    SYSTEM.get_or_init(|| {
        let text = cx.text_system();
        let mut available = text.all_font_names();
        // WSLg exposes installed host fonts outside Linux's fontconfig path.
        // Use the local files in memory only. Never copy them into a package.
        if Path::new("/mnt/wslg").is_dir() {
            let dir = Path::new("/mnt/c/Windows/Fonts");
            let mut data = Vec::new();
            for (name, file) in [
                ("Cascadia Mono", "CascadiaMono.ttf"),
                ("Consolas", "consola.ttf"),
                ("Microsoft YaHei", "msyh.ttc"),
            ] {
                if available.iter().any(|s| s == name) {
                    continue;
                }
                let path = dir.join(file);
                if path
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() < 32 * 1024 * 1024)
                    && let Ok(bytes) = std::fs::read(path)
                {
                    data.push(Cow::Owned(bytes));
                }
            }
            if !data.is_empty() && text.add_fonts(data).is_ok() {
                available = text.all_font_names();
            }
        }
        choose(&available)
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn installed_mono_precedes_fallback_and_ui_resolves_chinese() {
        let fonts = super::choose(&[
            "Noto Sans CJK SC".into(),
            "DejaVu Sans Mono".into(),
            "JetBrains Mono".into(),
        ]);
        assert_eq!(fonts.ui, "Noto Sans CJK SC");
        assert_eq!(fonts.grid[1], "JetBrains Mono");
        assert_eq!(fonts.grid[7], "DejaVu Sans Mono");
    }
}
