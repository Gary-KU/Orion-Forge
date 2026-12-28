//! Presentation colours. Keep terminal colour indices separate from literal RGB
//! values, even when an application deliberately asks for an old theme colour.
use crate::layout;
use std::path::Path;
use std::sync::LazyLock;

mod tokens;

const FILE: &str = "theme-v1";

// Keep the array (including its length), discriminants and disk keys in one
// declaration. Backdrop limits use the array index, never the persisted name.
macro_rules! theme_catalog {
    ($($(#[$attr:meta])* $variant:ident => ($name:literal, $label:literal)),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum Theme {
            $($(#[$attr])* $variant),+
        }
        impl Theme {
            pub const ALL: [Self; [$($name),+].len()] = [$(Self::$variant),+];

            fn names(self) -> (&'static str, &'static str) {
                match self {
                    $(Self::$variant => ($name, $label)),+
                }
            }
        }
    };
}

theme_catalog! {
    Obsidian => ("Matte Obsidian", "石墨"),
    Pine => ("Pine Ink", "松墨"),
    Paper => ("Archival Paper", "档案纸"),
    Atlantic => ("Atlantic Slate", "大西洋蓝"),
    Walnut => ("Smoked Walnut", "烟熏胡桃"),
    Aubergine => ("Aubergine Ink", "葡萄墨"),
    Graphite => ("Lunar Graphite", "月岩灰"),
    Porcelain => ("Porcelain", "青瓷白"),
    Linen => ("Oat Linen", "燕麦亚麻"),
    Rose => ("Pale Rose", "浅粉石"),
    #[default]
    ModernDark => ("Modern Dark", "现代暗"),
    ModernLight => ("Modern Light", "云雾白"),
    NordNight => ("Nordlys Night", "北境·极夜"),
    NordFrost => ("Nordlys Frost", "北境·霜晨"),
    Carbon => ("Carbon", "炭黑"),
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub canvas: u32,
    pub surface: u32,
    pub elevated: u32,
    pub hover: u32,
    pub active: u32,
    pub primary: u32,
    pub secondary: u32,
    pub muted: u32,
    pub accent: u32,
    pub ok: u32,
    pub warn: u32,
    pub error: u32,
    pub info: u32,
    // RRGGBBAA for gpui::rgba. All other fields are opaque RRGGBB.
    pub hairline: u32,
    pub edge: u32,
    pub soft: u32,
    theme: Theme,
}

impl Theme {
    pub fn name(self) -> &'static str {
        self.names().0
    }

    pub fn title(self) -> &'static str {
        self.names().1
    }

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    pub fn palette(self) -> Palette {
        match self {
            Self::Obsidian => Palette {
                theme: self,
                canvas: 0x131314,
                surface: 0x19191b,
                elevated: 0x212124,
                hover: 0x28282c,
                active: 0x303035,
                hairline: 0xebe8e114,
                edge: 0xebe8e11f,
                primary: 0xe6e3dc,
                secondary: 0x9e9a92,
                muted: 0x7d7b75,
                accent: 0xc98e52,
                soft: 0xc98e5224,
                ok: 0x78a287,
                warn: 0xc99652,
                error: 0xd3847d,
                info: 0x7f9cb6,
            },
            Self::Pine => Palette {
                theme: self,
                canvas: 0x111515,
                surface: 0x171c1c,
                elevated: 0x1f2626,
                hover: 0x252e2d,
                active: 0x2d3837,
                hairline: 0xe2e7e414,
                edge: 0xe2e7e41f,
                primary: 0xe2e7e4,
                secondary: 0x96a29d,
                muted: 0x798380,
                accent: 0x81a79b,
                soft: 0x81a79b24,
                ok: 0x7fa887,
                warn: 0xc29f6d,
                error: 0xd18f86,
                info: 0x85a3b7,
            },
            Self::Paper => Palette {
                theme: self,
                canvas: 0xf5f3ee,
                surface: 0xece9e1,
                elevated: 0xfaf8f4,
                hover: 0xe4e0d7,
                active: 0xdcd7cd,
                hairline: 0x1c1a1717,
                edge: 0x1c1a171f,
                primary: 0x1e1d1a,
                secondary: 0x5c5850,
                muted: 0x7d776d,
                accent: 0x984433,
                soft: 0x98443324,
                ok: 0x3c664e,
                warn: 0x7e5524,
                error: 0x96443d,
                info: 0x3f617d,
            },
            // Recess the navigation surface below the editor. Raise menus,
            // hover and selection in three steps; tint selection toward the accent.
            Self::Atlantic => Palette {
                theme: self,
                canvas: 0x0f1921,
                surface: 0x0c1218,
                elevated: 0x1b2b34,
                hover: 0x253b46,
                active: 0x2e4957,
                hairline: 0x9fbfd821,
                edge: 0xa2cadd37,
                primary: 0xe1ebed,
                secondary: 0xa5bdc5,
                muted: 0x7f97a3,
                accent: 0x85c5c5,
                soft: 0x85c5c524,
                ok: 0x90be9f,
                warn: 0xd9b478,
                error: 0xe3a599,
                info: 0x95b6e0,
            },
            Self::Walnut => Palette {
                theme: self,
                canvas: 0x201b18,
                surface: 0x181411,
                elevated: 0x302924,
                hover: 0x40342c,
                active: 0x503e32,
                hairline: 0xebd6bc21,
                edge: 0xf0dbc236,
                primary: 0xeee5db,
                secondary: 0xc3b1a2,
                muted: 0xa08b7b,
                accent: 0xddaa7d,
                soft: 0xddaa7d24,
                ok: 0xa7ba81,
                warn: 0xd9b673,
                error: 0xe59d8c,
                info: 0x94b1cb,
            },
            Self::Aubergine => Palette {
                theme: self,
                canvas: 0x211b25,
                surface: 0x19151d,
                elevated: 0x302735,
                hover: 0x3e3344,
                active: 0x4a3d53,
                hairline: 0xdcc6e621,
                edge: 0xe3d0ec37,
                primary: 0xeee4ef,
                secondary: 0xc1b0c7,
                muted: 0x9a89a4,
                accent: 0xc5a6d6,
                soft: 0xc5a6d624,
                ok: 0x8db99c,
                warn: 0xdab682,
                error: 0xe29da5,
                info: 0x96b0dc,
            },
            Self::Graphite => Palette {
                theme: self,
                canvas: 0x1f2125,
                surface: 0x17191d,
                elevated: 0x2a2e35,
                hover: 0x333a44,
                active: 0x354760,
                hairline: 0xb6c6dd22,
                edge: 0xc7d6eb38,
                primary: 0xe5e9f0,
                secondary: 0xb3becd,
                muted: 0x8695a6,
                accent: 0x9dbff0,
                soft: 0x9dbff024,
                ok: 0x8fbfa2,
                warn: 0xd6b478,
                error: 0xe4a59f,
                info: 0x93b8df,
            },
            Self::Porcelain => Palette {
                theme: self,
                canvas: 0xeff5f3,
                surface: 0xe3ece9,
                elevated: 0xf7fbf9,
                hover: 0xd9e4e1,
                active: 0xcddbd7,
                hairline: 0x1b272617,
                edge: 0x1b27261f,
                primary: 0x1b2726,
                secondary: 0x4d605e,
                muted: 0x697c79,
                accent: 0x2f6760,
                soft: 0x2f676024,
                ok: 0x32684e,
                warn: 0x7b5725,
                error: 0x95453f,
                info: 0x3a6281,
            },
            Self::Linen => Palette {
                theme: self,
                canvas: 0xf6efdf,
                surface: 0xeee5d1,
                elevated: 0xfbf6ea,
                hover: 0xe6dbc3,
                active: 0xdacfb7,
                hairline: 0x28241917,
                edge: 0x2824191f,
                primary: 0x282419,
                secondary: 0x5f5745,
                muted: 0x7c715a,
                accent: 0x6a5629,
                soft: 0x6a562924,
                ok: 0x446032,
                warn: 0x7d4e1a,
                error: 0x913f32,
                info: 0x435b73,
            },
            Self::Rose => Palette {
                theme: self,
                canvas: 0xf7f0ef,
                surface: 0xefe5e4,
                elevated: 0xfcf7f5,
                hover: 0xe7dada,
                active: 0xdfcecf,
                hairline: 0x291f2217,
                edge: 0x291f221f,
                primary: 0x291f22,
                secondary: 0x655459,
                muted: 0x826f73,
                accent: 0x844759,
                soft: 0x84475924,
                ok: 0x37624c,
                warn: 0x7b5027,
                error: 0x943d3b,
                info: 0x425c76,
            },
            Self::Carbon => Palette {
                theme: self,
                canvas: 0x101318,
                surface: 0x14181e,
                elevated: 0x1b2028,
                hover: 0x202630,
                active: 0x272e38,
                hairline: 0xe1e7ef18,
                edge: 0xe1e7ef2a,
                primary: 0xe4e8ef,
                secondary: 0xa6afbc,
                muted: 0x798493,
                accent: 0x57b99f,
                soft: 0x57b99f24,
                ok: 0x70c4a0,
                warn: 0xdcb87e,
                error: 0xde8989,
                info: 0x83b6db,
            },
            Self::ModernDark => Palette {
                theme: self,
                canvas: 0x181818,
                surface: 0x1f1f1f,
                elevated: 0x252526,
                hover: 0x2a2d2e,
                active: 0x34373c,
                hairline: 0xffffff14,
                edge: 0xffffff22,
                primary: 0xd8dde6,
                secondary: 0x9ca2a8,
                muted: 0x7b828c,
                accent: 0x6ab0f3,
                soft: 0x6ab0f324,
                ok: 0x8eb898,
                warn: 0xe4ba72,
                error: 0xea8981,
                info: 0x7bb4eb,
            },
            Self::ModernLight => Palette {
                theme: self,
                canvas: 0xf8f9fa,
                surface: 0xf1f3f4,
                elevated: 0xfcfcfd,
                hover: 0xe8eaed,
                active: 0xdadce0,
                hairline: 0x1f1f1f17,
                edge: 0x1f1f1f22,
                primary: 0x1f1f1f,
                // The densest neutral surface is the selected tab. Keep both
                // its auxiliary label and its blue action at or above 4.5:1.
                secondary: 0x5c6065,
                muted: 0x757b81,
                accent: 0x155dc1,
                soft: 0x155dc124,
                ok: 0x326b49,
                warn: 0x815811,
                error: 0xa2403b,
                info: 0x1f62a6,
            },
            // Polar night: slate-blue snow shadow, frost text, aurora teal.
            Self::NordNight => Palette {
                theme: self,
                canvas: 0x1c212a,
                surface: 0x181c24,
                elevated: 0x232935,
                hover: 0x2a3140,
                active: 0x323a4b,
                hairline: 0xdce6f514,
                edge: 0xdce6f522,
                primary: 0xe6ebf2,
                secondary: 0x9ba7b6,
                muted: 0x7f8a9b,
                accent: 0x7fc8c0,
                soft: 0x7fc8c024,
                ok: 0x9cc79a,
                warn: 0xe5b877,
                error: 0xe8958a,
                info: 0x8fb8e3,
            },
            // Frost morning: birch white, fjord ink, deep spruce teal.
            Self::NordFrost => Palette {
                theme: self,
                canvas: 0xf3f5f8,
                surface: 0xeaeef2,
                elevated: 0xfcfdfe,
                hover: 0xe2e7ed,
                active: 0xd8dfe7,
                hairline: 0x1b223017,
                edge: 0x1b223022,
                primary: 0x1b2230,
                secondary: 0x535e6c,
                muted: 0x657080,
                accent: 0x246a72,
                soft: 0x246a7224,
                ok: 0x36683f,
                warn: 0x7d5216,
                error: 0xa33f36,
                info: 0x2a5d89,
            },
        }
    }

    fn read_at(dir: &Path) -> Result<Option<Self>, String> {
        let path = dir.join(FILE);
        layout::inspect(&path, true, true)?;
        let Some(data) = layout::read_bytes(&path)? else {
            return Ok(None);
        };
        Self::ALL
            .into_iter()
            .find(|t| data == t.name().as_bytes())
            .map(Some)
            .ok_or_else(|| "主题配置无效，已保留原文件".into())
    }

    /// Reading a preference never creates a configuration directory or a lock.
    pub fn read() -> Self {
        layout::config_directory()
            .and_then(|dir| Self::read_at(&dir))
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn save_at(self, dir: &Path) -> Result<(), String> {
        let _guard = layout::lock(dir, true)?;
        let before = Self::read_at(dir)?;
        if before == Some(self) {
            return Ok(());
        }
        layout::commit(
            dir,
            FILE,
            before.map(|t| t.name().as_bytes()),
            self.name().as_bytes(),
        )
    }

    pub fn save(self) -> Result<(), String> {
        self.save_at(&layout::config_directory()?)
    }
}

/// Contrast between opaque sRGB colours. The renderer can check a run with
/// six table lookups, even when its colour comes from a terminal application.
pub(crate) fn ratio(a: u32, b: u32) -> f64 {
    static LINEAR: LazyLock<[f64; 256]> = LazyLock::new(|| {
        std::array::from_fn(|n| {
            let s = n as f64 / 255.;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let linear = &*LINEAR;
    let luminance = |rgb: u32| {
        let channel = |n: u32| linear[((rgb >> n) & 255) as usize];
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn mix(a: u32, b: u32, weight: u32) -> u32 {
    let channel = |shift: u32| {
        let a = (a >> shift) & 255;
        let b = (b >> shift) & 255;
        ((a * (256 - weight) + b * weight + 128) >> 8) << shift
    };
    channel(16) | channel(8) | channel(0)
}

impl Palette {
    /// Resolve editor selection ink and background from an optional custom pair.
    pub fn selection_colors(self, custom: crate::appearance::SelectionColors) -> (u32, u32) {
        let tint = |weight| mix(self.canvas, self.accent, weight);
        let (mut low, mut high) = (0, 256);
        while high - low > 1 {
            let middle = (low + high) / 2;
            if ratio(tint(middle), self.canvas) < 3. {
                low = middle;
            } else {
                high = middle;
            }
        }
        let bg = custom.bg.unwrap_or_else(|| tint(high));
        let fg = custom.fg.unwrap_or_else(|| {
            if ratio(self.primary, bg) >= 4.5 {
                self.primary
            } else {
                let dark = 0x191817;
                let light = 0xf8f7f4;
                if ratio(dark, bg) >= ratio(light, bg) {
                    dark
                } else {
                    light
                }
            }
        });
        (fg, bg)
    }

    pub fn terminal(self) -> forge_terminal::Palette {
        forge_terminal::Palette {
            foreground: self.primary,
            background: self.canvas,
            ansi: self.ansi(),
        }
    }

    // ANSI 0–7 followed by 8–15. On paper, "bright" means denser ink.
    pub fn ansi(self) -> [u32; 16] {
        match self.theme {
            Theme::Obsidian => [
                0x64615f, self.error, self.ok, self.warn, self.info, 0xab8499, 0x689c9c, 0xe0ddd6,
                0x85817b, 0xe49c94, 0x92b59a, 0xd9b277, 0x92adc7, 0xc29fb1, 0x8ab6b2, 0xf1ece4,
            ],
            Theme::Pine => [
                0x5a6562, self.error, self.ok, self.warn, self.info, 0xa8899d, 0x6c9e9b, 0xdde3df,
                0x7c8983, 0xe2a496, 0x9ebda0, 0xd6b881, 0x94b5c7, 0xc3a5b9, 0x96beb6, 0xeef1ea,
            ],
            Theme::Paper => [
                0x8f8a81, self.error, self.ok, self.warn, self.info, 0x855775, 0x386e70, 0x25241e,
                0x726e65, 0x91392f, 0x325e45, 0x764b1c, 0x305776, 0x744364, 0x255c60, 0x171611,
            ],
            Theme::Atlantic => [
                0x596774, self.error, self.ok, self.warn, self.info, 0xb99bc5, 0x76b8c4, 0xe1eaef,
                0x8296a3, 0xf2b5a8, 0xa2ceaf, 0xe7c997, 0xa7c9ee, 0xd1b8d9, 0x9dd0d4, 0xf1f7f8,
            ],
            Theme::Walnut => [
                0x70665e, self.error, self.ok, self.warn, self.info, 0xc69db4, 0x7eb4ae, 0xf0e7dc,
                0x9b8c7e, 0xebb09b, 0xc0d19e, 0xe9ce94, 0xb2cade, 0xddb7c7, 0x9dcdc3, 0xf7f1e7,
            ],
            Theme::Aubergine => [
                0x6f6570, self.error, self.ok, self.warn, self.info, 0xcc9dc2, 0x81b6bc, 0xefe6f1,
                0x9a8ba1, 0xeca6a8, 0xa6d0af, 0xe8cf9c, 0xafc9eb, 0xdebad7, 0xa1d0d4, 0xf6f1f6,
            ],
            Theme::Graphite => [
                0x666c75, self.error, self.ok, self.warn, self.info, 0xb99ccd, 0x75b6ba, 0xeceff4,
                0x8a96a6, 0xf3b4ae, 0xa4d0af, 0xe9cc94, 0xa3c7ee, 0xd1b6e2, 0x99cfd1, 0xf5f7fa,
            ],
            Theme::Porcelain => [
                0x818e8b, self.error, self.ok, self.warn, self.info, 0x80556f, 0x306b74, 0x182524,
                0x5e706c, 0x84352f, 0x24563e, 0x654617, 0x294e6a, 0x663e5a, 0x20565e, 0x101b1a,
            ],
            Theme::Linen => [
                0x94876c, self.error, self.ok, self.warn, self.info, 0x82516a, 0x366963, 0x261f14,
                0x776b50, 0x83322a, 0x355125, 0x70420e, 0x304b64, 0x693951, 0x24514e, 0x1b150c,
            ],
            Theme::Rose => [
                0x98848a, self.error, self.ok, self.warn, self.info, 0x7b5077, 0x38696b, 0x271d20,
                0x7c666c, 0x84312d, 0x2b553e, 0x6d431a, 0x344e69, 0x613b5e, 0x235156, 0x1b1316,
            ],
            Theme::Carbon => [
                0x636d79, self.error, self.ok, self.warn, self.info, 0xc297ce, 0x68bec5, 0xecf0f5,
                0x8b97a5, 0xf5acab, 0x97dabb, 0xf0ce9c, 0xa7d3f3, 0xdcb5e6, 0x97d9de, 0xf8fafd,
            ],
            Theme::ModernDark => [
                0x666a70, self.error, self.ok, self.warn, self.info, 0xc392c1, 0x63bdb5, 0xe8ebf0,
                0x89939f, 0xf1a79f, 0xacccae, 0xf1cf91, 0x9ccaff, 0xdcaed9, 0x8bd6ca, 0xf7f8fa,
            ],
            Theme::ModernLight => [
                0x888e95, self.error, self.ok, self.warn, self.info, 0x99457c, 0x167279, 0x22252a,
                0x626871, 0xa33330, 0x245e3f, 0x714609, 0x145397, 0x7e3060, 0x145760, 0x111417,
            ],
            Theme::NordNight => [
                0x606d7f, self.error, self.ok, self.warn, self.info, 0xc5a3d6, 0x79c3c9, 0xf1f4f8,
                0x8a97a9, 0xf2b0a6, 0xb8dab2, 0xf3d29d, 0xb0d2f3, 0xdcbce9, 0x9edcd8, 0xfafbfd,
            ],
            Theme::NordFrost => [
                0x838e9c, self.error, self.ok, self.warn, self.info, 0x804b76, 0x266871, 0x151b25,
                0x626d7b, 0x872e26, 0x28512f, 0x65400d, 0x1d4a70, 0x673a5e, 0x1a545c, 0x0a0e14,
            ],
        }
    }

    /// Recede inactive text only if the result stays legible on the canvas.
    /// In particular, never dim an already muted ANSI colour even further.
    pub fn contrast(self, rgb: u32, active: bool) -> u32 {
        if active || rgb == self.canvas {
            return rgb;
        }
        let blend = |shift: u32| {
            let value = (rgb >> shift) & 255;
            let base = (self.canvas >> shift) & 255;
            ((7 * value + base + 4) / 8) << shift
        };
        let candidate = blend(16) | blend(8) | blend(0);
        if ratio(candidate, self.canvas) < 4.5 {
            rgb
        } else {
            candidate
        }
    }

    /// Editor syntax and gutter colours. Never pass terminal RGB through here.
    pub fn ink(self, color: u32, active: bool) -> u32 {
        // Tree-sitter and the fallback lexer share these six token classes.
        // Keep their inks independent from terminal and notification colors:
        // a string is not necessarily green, and a function need not be blue.
        let [comment, keyword, ty, function, string, number] = match self.theme {
            Theme::Obsidian => [0x938f81, 0xc59fb6, 0x81b6b0, 0x92b6d0, 0x9fba8b, 0xdcaf71],
            Theme::Pine => [0x879e95, 0xbea2c0, 0x7ebabe, 0x95b7d6, 0xdeac91, 0xd2c385],
            Theme::Atlantic => [0x849fb0, 0xc2a8dd, 0x76c3bd, 0xddc887, 0xdd9f96, 0x9abde4],
            Theme::Walnut => [0xa89282, 0xdb9d9d, 0x80bbb8, 0xe3c282, 0xb4c18d, 0xa2b7de],
            Theme::Aubergine => [0xa38eaa, 0xcc9fc4, 0x80c5b3, 0x9fb9e2, 0xe0c48e, 0xdc9a8f],
            Theme::Graphite => [0x879e91, 0x89b8e8, 0x79c5b2, 0xe4cf98, 0xdf9f85, 0xb5cb93],
            Theme::Carbon => [0x84978f, 0xc9a1d4, 0x87bddd, 0xdfe6ed, 0xdcb87e, 0x88c8bd],
            Theme::ModernDark => [0x7c8b75, 0xc586c0, 0x4ec9b0, 0xdcdcaa, 0xce9178, 0xb5cea8],
            Theme::ModernLight => [0x2e6f40, 0x871094, 0x24778f, 0x795e26, 0xa31515, 0x087e53],
            // Lichen strings, heather keywords, glacier functions, cabin-lamp numbers.
            Theme::NordNight => [0x8796a7, 0xb9a3e3, 0x7ccac1, 0x9cc2ea, 0xc5d59f, 0xe6b98a],
            Theme::NordFrost => [0x5f6b7a, 0x763c8a, 0x1f6c74, 0x2a5788, 0x4b6524, 0x8f5214],
            Theme::Paper | Theme::Porcelain | Theme::Linen | Theme::Rose => {
                let ansi = self.ansi();
                [
                    self.secondary,
                    ansi[5],
                    ansi[6],
                    self.info,
                    self.ok,
                    self.warn,
                ]
            }
        };
        let [storage, r#macro, field] = match self.theme {
            Theme::ModernDark => [0x569cd6, 0x4fc1ff, 0x9cdcfe],
            Theme::ModernLight => [0x1a56b8, 0x0070c1, 0x001080],
            Theme::NordNight => [0x81a1c1, 0x88c0d0, 0xa3cbe8],
            Theme::NordFrost => [0x3b6696, 0x1d6a87, 0x2c567a],
            Theme::Carbon => [0x6fa8dc, 0x6ec5e9, 0xaad4f5],
            Theme::Obsidian
            | Theme::Pine
            | Theme::Atlantic
            | Theme::Walnut
            | Theme::Aubergine
            | Theme::Graphite => [function, self.accent, self.primary],
            Theme::Paper | Theme::Porcelain | Theme::Linen | Theme::Rose => {
                [self.info, self.accent, self.primary]
            }
        };
        use forge_editor::token;
        let rgb = match color {
            0x10151d => self.canvas,
            token::TEXT => self.primary,
            token::COMMENT => comment,
            0x637693 => self.muted,
            0x60dfc4 => self.accent,
            0xff826d => self.error,
            token::KEYWORD => keyword,
            token::STORAGE => storage,
            token::TYPE => ty,
            token::MACRO => r#macro,
            token::FUNCTION => function,
            token::FIELD => field,
            token::STRING => string,
            token::NUMBER => number,
            other => other,
        };
        self.contrast(rgb, active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::hash::{BuildHasher, RandomState};

    #[test]
    fn contrast_scale_and_direction() {
        assert_eq!(ratio(0, 0xffffff), 21.);
        assert_eq!(ratio(0x123456, 0x123456), 1.);
        assert_eq!(ratio(0xff0000, 0), ratio(0, 0xff0000));
        assert!((ratio(0xff0000, 0) - 5.252).abs() < 1e-9);
        assert!(ratio(0x767676, 0xffffff) >= 4.5);
        assert!(ratio(0x777777, 0xffffff) < 4.5);
    }

    #[test]
    fn modern_catalog_extends_the_legacy_disk_order() {
        let legacy = [
            "Matte Obsidian",
            "Pine Ink",
            "Archival Paper",
            "Atlantic Slate",
            "Smoked Walnut",
            "Aubergine Ink",
            "Lunar Graphite",
            "Porcelain",
            "Oat Linen",
            "Pale Rose",
        ];
        assert!(Theme::ALL.map(Theme::name).starts_with(&legacy));
        assert_eq!(Theme::Rose.next(), Theme::ModernDark);
        assert_eq!(Theme::ModernDark.next(), Theme::ModernLight);
        assert_eq!(Theme::ModernLight.next(), Theme::NordNight);
        assert_eq!(Theme::NordNight.next(), Theme::NordFrost);
        assert_eq!(Theme::NordFrost.next(), Theme::Carbon);
        assert_eq!(Theme::Carbon.names(), ("Carbon", "炭黑"));
        assert_eq!(Theme::Carbon.next(), Theme::Obsidian);
        assert_eq!(Theme::NordNight.names(), ("Nordlys Night", "北境·极夜"));
        assert_eq!(Theme::ModernDark.names(), ("Modern Dark", "现代暗"));
        assert_eq!(Theme::ModernLight.names(), ("Modern Light", "云雾白"));
    }

    #[test]
    fn modern_ui_layers_and_actual_lexer_colors_remain_readable() {
        let sample = forge_editor::highlight_for_path(
            Path::new("board.c"),
            r#"return u32 gpio(17, "on"); // panel"#,
        );
        let expected = [
            (
                Theme::Carbon,
                [0x84978f, 0xc9a1d4, 0x87bddd, 0xdfe6ed, 0xdcb87e, 0x88c8bd],
            ),
            (
                Theme::ModernDark,
                [0x7c8b75, 0xc586c0, 0x4ec9b0, 0xdcdcaa, 0xce9178, 0xb5cea8],
            ),
            (
                Theme::ModernLight,
                [0x2e6f40, 0x871094, 0x24778f, 0x795e26, 0xa31515, 0x087e53],
            ),
        ];
        for (theme, inks) in expected {
            let p = theme.palette();
            for layer in [p.canvas, p.surface, p.elevated, p.hover, p.active] {
                assert!(ratio(p.primary, layer) >= 7.);
                assert!(ratio(p.secondary, layer) >= 4.5);
                assert!(ratio(p.accent, layer) >= 4.5);
            }
            // The editor tints the caret row by 8/256 of the primary ink.
            let channel = |shift: u32| {
                ((((p.canvas >> shift) & 255) * 31 + ((p.primary >> shift) & 255) + 16) / 32)
                    << shift
            };
            let current = channel(16) | channel(8) | channel(0);
            for (text, ink) in ["// panel", "return", "u32", "gpio", r#""on""#, "17"]
                .into_iter()
                .zip(inks)
            {
                let &(_, class) = sample.iter().find(|(s, _)| s == text).unwrap();
                assert_eq!(p.ink(class, true), ink);
                assert!(ratio(ink, current) >= 4.5, "{theme:?} {text}");
                assert!(ratio(p.ink(class, false), p.canvas) >= 4.5);
            }
        }
    }

    #[test]
    fn ordered_catalog_preserves_saved_names_and_contrast() {
        assert_eq!(Theme::default(), Theme::ModernDark);
        assert_eq!(Theme::default().palette().canvas, 0x181818);
        assert_eq!(Theme::Obsidian.name(), "Matte Obsidian");
        assert_eq!(Theme::Pine.name(), "Pine Ink");
        assert_eq!(Theme::Paper.name(), "Archival Paper");
        for (i, t) in Theme::ALL.into_iter().enumerate() {
            assert_eq!(t as usize, i);
            assert!(!t.title().is_empty());
            let p = t.palette();
            for previous in &Theme::ALL[..i] {
                assert_ne!(previous.name(), t.name());
                assert_ne!(previous.title(), t.title());
                assert_ne!(previous.palette().canvas, p.canvas);
                assert_ne!(previous.palette().ansi(), p.ansi());
            }
            assert_eq!(p.soft >> 8, p.accent);
            assert_eq!(p.soft & 255, 0x24);
            assert_eq!(p.terminal().foreground, p.primary);
            assert_eq!(p.terminal().background, p.canvas);
            for surface in [p.canvas, p.surface, p.elevated] {
                assert!(ratio(p.primary, surface) >= 7., "{t:?} primary");
                assert!(ratio(p.secondary, surface) >= 4.5, "{t:?} secondary");
                assert!(ratio(p.accent, surface) >= 4.5, "{t:?} accent");
            }
        }
    }

    #[test]
    fn ansi_and_inactive_text_remain_legible() {
        for theme in Theme::ALL {
            let p = theme.palette();
            let colors = p.ansi();
            assert!(ratio(colors[0], colors[7]) >= 4.5);
            assert_eq!(colors[1..5], [p.error, p.ok, p.warn, p.info]);
            for i in 0..8 {
                assert!(ratio(colors[i + 8], p.canvas) > ratio(colors[i], p.canvas));
            }
            for (i, color) in colors.into_iter().enumerate() {
                assert!(!colors[..i].contains(&color));
                let min = if i == 0 { 3.0 } else { 4.5 };
                assert!(ratio(color, p.canvas) >= min, "{theme:?} ANSI {i}");
                assert_eq!(p.contrast(color, true), color);
                let inactive = p.contrast(color, false);
                assert!(
                    ratio(inactive, p.canvas) >= min,
                    "{theme:?} inactive ANSI {i}"
                );
                if ratio(color, p.canvas) < 4.5 {
                    assert_eq!(inactive, color, "{theme:?} muted ANSI {i}");
                }
            }
            let inactive = p.contrast(p.primary, false);
            assert!(ratio(inactive, p.canvas) >= 7.);
            assert!(ratio(inactive, p.canvas) < ratio(p.primary, p.canvas));
            assert_eq!(p.contrast(p.canvas, false), p.canvas);
            assert_eq!(p.ink(0xd7dfeb, true), p.primary);
            assert_eq!(p.contrast(0xd7dfeb, true), 0xd7dfeb);
        }
    }

    #[test]
    fn tinted_dark_surfaces_step_up_without_losing_text_contrast() {
        for theme in [
            Theme::Atlantic,
            Theme::Walnut,
            Theme::Aubergine,
            Theme::Graphite,
        ] {
            let p = theme.palette();
            let layers = [p.surface, p.canvas, p.elevated, p.hover, p.active];
            for pair in layers.windows(2) {
                assert!(ratio(pair[0], 0) < ratio(pair[1], 0), "{theme:?} order");
                assert!(
                    ratio(pair[0], pair[1]) >= 1.05,
                    "{theme:?} surface separation"
                );
            }
            for bg in layers {
                assert!(ratio(p.primary, bg) >= 7., "{theme:?} body");
                assert!(ratio(p.secondary, bg) >= 4.5, "{theme:?} secondary");
                assert!(ratio(p.accent, bg) >= 4.5, "{theme:?} accent");
            }
            assert!(ratio(p.muted, p.canvas) >= 4.5, "{theme:?} line numbers");
        }
    }

    #[test]
    fn syntax_remains_distinct_even_in_the_inactive_pane() {
        let tokens = [
            0xd7dfeb, 0x8298ad, 0xd4a0ff, 0x66d8cb, 0x83c5ff, 0xaad994, 0xf3bb87,
        ];
        for theme in Theme::ALL {
            let p = theme.palette();
            for active in [true, false] {
                let colors = tokens.map(|id| p.ink(id, active));
                for (i, &color) in colors.iter().enumerate() {
                    assert!(
                        !colors[..i].contains(&color),
                        "{theme:?} duplicate token {i}"
                    );
                    assert!(ratio(color, p.canvas) >= 4.5, "{theme:?} token {i}");
                }
            }
            // Literal custom colors still pass through the editor unchanged.
            assert_eq!(p.ink(0x537f83, true), 0x537f83);
        }
    }

    #[test]
    fn active_state_error_secondary_and_muted_meet_contrast() {
        for theme in Theme::ALL {
            let p = theme.palette();
            for surface in [p.canvas, p.surface, p.elevated, p.hover, p.active] {
                assert!(
                    ratio(p.primary, surface) >= 7.0,
                    "{theme:?} primary on {surface:06x}"
                );
                assert!(
                    ratio(p.secondary, surface) >= 4.5,
                    "{theme:?} secondary on {surface:06x}"
                );
                assert!(
                    ratio(p.error, surface) >= 4.5,
                    "{theme:?} error on {surface:06x}"
                );
                assert!(
                    ratio(p.accent, surface) >= 4.5,
                    "{theme:?} accent on {surface:06x}"
                );
                assert!(ratio(p.ok, surface) >= 4.5, "{theme:?} ok on {surface:06x}");
                assert!(
                    ratio(p.warn, surface) >= 4.5,
                    "{theme:?} warn on {surface:06x}"
                );
                assert!(
                    ratio(p.info, surface) >= 4.5,
                    "{theme:?} info on {surface:06x}"
                );
                assert!(
                    ratio(p.muted, surface) >= 3.0,
                    "{theme:?} muted on {surface:06x}"
                );
            }
        }
        let light = Theme::ModernLight.palette();
        assert_eq!(light.elevated, 0xfcfcfd);
        assert_eq!(Theme::NordFrost.palette().elevated, 0xfcfdfe);
        assert_eq!(light.ink(forge_editor::token::COMMENT, true), 0x2e6f40);
        assert_eq!(light.ink(forge_editor::token::STORAGE, true), 0x1a56b8);
        assert!(ratio(light.ink(forge_editor::token::COMMENT, true), light.canvas) >= 4.5);
        assert!(ratio(light.ink(forge_editor::token::STORAGE, true), light.canvas) >= 4.5);
    }

    #[test]
    fn preference_roundtrip_and_invalid_data_preservation() {
        let base = std::env::temp_dir();
        #[cfg(target_os = "macos")]
        let base = base.canonicalize().unwrap();
        let dir = base.join(format!(
            "ft-theme-{}-{:016x}",
            std::process::id(),
            RandomState::new().hash_one(0)
        ));
        assert_eq!(Theme::read_at(&dir).unwrap(), None);
        assert!(!dir.exists());
        let mut theme = Theme::Obsidian;
        for expected in Theme::ALL {
            assert_eq!(theme, expected);
            theme.save_at(&dir).unwrap();
            assert_eq!(
                fs::read(dir.join(FILE)).unwrap(),
                expected.name().as_bytes()
            );
            assert_eq!(Theme::read_at(&dir).unwrap(), Some(expected));
            theme = theme.next();
        }
        assert_eq!(theme, Theme::Obsidian);
        let path = dir.join(FILE);
        fs::write(&path, b"unknown").unwrap();
        assert!(theme.save_at(&dir).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"unknown");
        fs::remove_file(path).unwrap();
        fs::remove_file(dir.join("workspace.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
