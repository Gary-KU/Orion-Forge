//! Only the damaged, unstyled portion of a visible row is scanned. The
//! matcher is compiled once per settings change and shared across sessions.
use crate::{Palette, Run};
use regex::{Regex, RegexBuilder};
use std::{net::Ipv4Addr, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeywordColor {
    /// Resolve on paint, so theme changes also affect custom rules.
    Ansi(u8),
    Rgb(u32),
}

impl KeywordColor {
    // Error, warning, success, information, IPv4, source location.
    pub const BUILTINS: [Self; 6] = [
        Self::Ansi(1),
        Self::Ansi(3),
        Self::Ansi(2),
        Self::Ansi(4),
        Self::Ansi(6),
        Self::Ansi(4),
    ];
    pub const CUSTOM: Self = Self::Ansi(5);

    pub fn resolve(self, palette: &[u32; 16]) -> u32 {
        match self {
            Self::Ansi(index) => palette
                .get(usize::from(index))
                .copied()
                .unwrap_or(palette[5]),
            Self::Rgb(value) => value & 0xffffff,
        }
    }

    fn valid(self) -> bool {
        matches!(self, Self::Ansi(1..=6) | Self::Rgb(0..=0xffffff))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct KeywordRule<'a> {
    pub text: &'a str,
    pub regex: bool,
    pub color: KeywordColor,
}

impl KeywordRule<'_> {
    pub fn validate(self) -> Result<(), String> {
        if self.text.trim().is_empty()
            || self.text.len() > 64
            || self.text.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err("规则需为 1–64 字节的单行文本".into());
        }
        if !self.color.valid() {
            return Err("高亮颜色无效".into());
        }
        if self.regex {
            // Validate in isolation before joining branches. Captures must
            // belong to us and assertions alone must not consume the hit cap.
            let re = RegexBuilder::new(self.text)
                .nest_limit(8)
                .size_limit(64 * 1024)
                .dfa_size_limit(64 * 1024)
                .build()
                .map_err(|_| "正则无效或过于复杂")?;
            if re.captures_len() != 1 {
                return Err("请用 (?:…) 非捕获组".into());
            }
            if ["", "a", " ", " a ", "字"]
                .iter()
                .any(|s| re.find_iter(s).any(|m| m.is_empty()))
            {
                return Err("正则不能匹配空文本".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct Keywords {
    matcher: Regex,
    colors: Vec<KeywordColor>,
    ip_group: Option<usize>,
}

impl Keywords {
    pub fn compile(
        levels: bool,
        ip: bool,
        source: bool,
        terms: &[String],
    ) -> Result<Option<Self>, String> {
        if terms.len() > 8 {
            return Err("最多 8 条高亮规则".into());
        }
        let custom: Vec<_> = terms
            .iter()
            .map(|text| KeywordRule {
                text,
                regex: false,
                color: KeywordColor::CUSTOM,
            })
            .collect();
        Self::configured(levels, ip, source, KeywordColor::BUILTINS, &custom)
    }

    pub fn configured(
        levels: bool,
        ip: bool,
        source: bool,
        builtin: [KeywordColor; 6],
        custom: &[KeywordRule<'_>],
    ) -> Result<Option<Self>, String> {
        if custom.len() > 8 || builtin.iter().any(|c| !c.valid()) {
            return Err("规则超过 8 条或颜色无效".into());
        }
        let mut parts = Vec::new();
        let mut colors = Vec::new();
        // Earlier user rules can specialize an entire built-in match, e.g.
        // "ERROR 123". Explicit SGR spans never enter this matcher.
        for rule in custom {
            rule.validate()?;
            let pattern = if rule.regex {
                rule.text.to_owned()
            } else {
                regex::escape(rule.text)
            };
            parts.push(format!("({pattern})"));
            colors.push(rule.color);
        }
        if levels {
            colors.extend_from_slice(&builtin[..4]);
            parts.push(r"(?P<error>(?i-u:\b(?:error|fail(?:ed|ure)?|kernel[ ]+panic|oops|panic|fatal|err|assert|denied|refused|invalid|unreachable|not[ ]+enabled|could[ ]+not)\b)|失败|错误)".into());
            parts.push(r"(?P<warn>(?i-u:\b(?:clang|g)\+\+|\b(?:warn(?:ing)?|timed?out|deprecated|retry(?:ing)?|skipped|conflict|mismatch|missing|untracked|static[ ]+link|header-abi-dumper|soong_ui|ninja|rustc|ld\.lld|clang|gcc)\b|\b(?:TARGET|HOST|BUILD|PLATFORM)_[A-Z0-9_]+\b|\bOUT_DIR\b|[0-9]+(?:\.[0-9]+)?[ ]*(?:KiB|MiB|GiB|TiB|KB|MB|GB)(?:/s)?\b)|警告|超时)".into());
            parts.push(r"(?P<ok>(?i-u:\[[ ]*[0-9]{1,3}%[ ]+[0-9]+/[0-9]+\]|\[(?:arm|arm64|x86|x86_64|linux_glibc|common|host|apex[0-9]*)\]|={8,}|\b(?:ok|success|passed|ready|completed|succeeded|enabled|connected|done)\b|100%|up[ ]+to[ ]+date|can[ ]+be[ ]+applied)|成功)".into());
            parts.push(r#"(?P<info>(?i-u:https?://[a-z0-9._~:/?#\[\]@!$&*+,;=%-]+|//(?:external|frameworks|hardware|device|vendor|system|kernel|build|packages|art|bionic|libcore|prebuilts|tools)/[a-z0-9_./:-]+|\b[a-z0-9_./-]+\.(?:cpp|cc|hpp|mk|bp|so|a)\b|\bGIT:[ ]+[a-z0-9_./:@-]+|\b(?:Cloning[ ]+into|Found[ ]+new[ ]+git[ ]+repository|Updating[ ]+files|(?:rockchip|rk3566|rk3568)(?:_[a-z0-9_]*)?|info|debug|trace)\b))"#.into());
        }
        let ip_group = ip.then_some(colors.len());
        if ip {
            colors.push(builtin[4]);
            parts.push(r"(?P<ip>(?-u:\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b))".into());
        }
        if source {
            colors.push(builtin[5]);
            parts.push(r"(?P<source>(?i-u:(?:[a-z]:)?[a-z0-9_./\\-]+\.(?:c|cc|cpp|cxx|h|hpp|rs|py|go|s|dtsi?|sh):[1-9][0-9]{0,8}\b))".into());
        }
        if parts.is_empty() {
            return Ok(None);
        }
        let matcher = RegexBuilder::new(&parts.join("|"))
            .size_limit(1 << 20)
            .dfa_size_limit(1 << 20)
            .build()
            .map_err(|_| "无法加载高亮规则")?;
        if matcher.captures_len() != colors.len() + 1 {
            return Err("正则分组无效".into());
        }
        Ok(Some(Self {
            matcher,
            colors,
            ip_group,
        }))
    }

    pub fn hits<'a>(
        &'a self,
        text: &'a str,
    ) -> impl Iterator<Item = (Range<usize>, KeywordColor)> + 'a {
        let text = if text.len() > 8192 { "" } else { text };
        self.matcher
            .captures_iter(text)
            .take(96)
            .filter_map(move |hit| {
                let m = hit.get(0)?;
                let index = hit.iter().skip(1).position(|group| group.is_some())?;
                if m.is_empty()
                    || (self.ip_group == Some(index)
                        && (m.as_str().parse::<Ipv4Addr>().is_err()
                            || text[..m.start()].ends_with('.')
                            || text[m.end()..].starts_with('.')))
                {
                    return None;
                }
                Some((m.range(), self.colors[index]))
            })
    }

    pub(super) fn decorate(&self, line: &mut Vec<Run>, used: &mut usize, p: &Palette) {
        let index = *used - 1;
        let text = &line[index].text;
        if text.len() > 8192 || !self.matcher.is_match(text.trim_end()) {
            return;
        }
        let text = std::mem::take(&mut line[index].text);
        *used = index;
        let mut emit = |s: &str, fg| {
            if s.is_empty() {
                return;
            }
            if *used == line.len() {
                line.push(Run::default());
            }
            let run = &mut line[*used];
            run.text.clear();
            run.text.push_str(s);
            run.fg = fg;
            run.bg = p.background;
            *used += 1;
        };
        let mut prev = 0;
        for (range, ink) in self.hits(text.trim_end()) {
            emit(&text[prev..range.start], p.foreground);
            prev = range.end;
            emit(&text[range], ink.resolve(&p.ansi));
        }
        emit(&text[prev..], p.foreground);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, Size};
    use alacritty_terminal::{Term, event::VoidListener, vte::ansi::Processor};

    #[test]
    fn bounded_literal_and_builtin_matches() {
        let rules = Keywords::compile(true, true, true, &["[a]+".into(), "电机".into()])
            .unwrap()
            .unwrap();
        let text = "noerror error FAIL Kernel panic Oops WARN 192.168.0.1:22 256.0.0.1 1.2.3.4.5 drivers/io.c:123 not.c:0 [a]+ aaa 电机";
        let hits: Vec<_> = rules.hits(text).map(|(r, _)| &text[r]).collect();
        assert_eq!(
            hits,
            [
                "error",
                "FAIL",
                "Kernel panic",
                "Oops",
                "WARN",
                "192.168.0.1",
                "drivers/io.c:123",
                "[a]+",
                "电机"
            ]
        );
        assert!(
            Keywords::compile(false, false, false, &[])
                .unwrap()
                .is_none()
        );
        assert!(Keywords::compile(false, false, false, &vec!["x".into(); 9]).is_err());
        assert!(Keywords::compile(false, false, false, &["x".repeat(65)]).is_err());
        assert_eq!(rules.hits(&"ERROR ".repeat(1024)).count(), 96);
    }

    #[test]
    fn rule_colors_override_plain_matches_and_keep_ip_validation() {
        let mut colors = KeywordColor::BUILTINS;
        colors[0] = KeywordColor::Rgb(0x995544);
        colors[4] = KeywordColor::Ansi(3);
        let custom = [
            KeywordRule {
                text: r"ERROR #[0-9]+",
                regex: true,
                color: KeywordColor::Rgb(0x82b4c6),
            },
            KeywordRule {
                text: "电机.*",
                regex: false,
                color: KeywordColor::Ansi(2),
            },
        ];
        let rules = Keywords::configured(true, true, true, colors, &custom)
            .unwrap()
            .unwrap();
        let text = "ERROR #15 ERROR WARN 电机.* 电机 10.0.0.9 300.0.0.1 foo.c:123";
        let hits = rules
            .hits(text)
            .map(|(range, color)| (&text[range], color))
            .collect::<Vec<_>>();
        assert_eq!(
            hits,
            [
                ("ERROR #15", custom[0].color),
                ("ERROR", colors[0]),
                ("WARN", colors[1]),
                ("电机.*", custom[1].color),
                ("10.0.0.9", colors[4]),
                ("foo.c:123", colors[5])
            ]
        );
        let rules = Keywords::configured(false, true, false, colors, &custom)
            .unwrap()
            .unwrap();
        assert_eq!(
            rules.hits("300.0.0.1 10.1.1.1 INFO").collect::<Vec<_>>(),
            [(10..18, colors[4])]
        );
        assert_eq!(rules.hits(&"ERROR #1 ".repeat(1024)).count(), 0);
    }

    #[test]
    fn highlights_soong_ninja_and_llvm_build_lines() {
        let rules = Keywords::compile(true, true, true, &[]).unwrap().unwrap();
        let text = "[ 49% 63041/128217] //external/llvm/lib/Bitcode/Reader:libLLVMBitReader clang++ BitReader.cpp [arm]";
        let hits: Vec<_> = rules.hits(text).map(|(r, _)| &text[r]).collect();
        assert_eq!(
            hits,
            [
                "[ 49% 63041/128217]",
                "//external/llvm/lib/Bitcode/Reader:libLLVMBitReader",
                "clang++",
                "BitReader.cpp",
                "[arm]",
            ]
        );
    }

    #[test]
    fn regex_and_palette_input_are_bounded_before_install() {
        let base = KeywordRule {
            text: r"(?i)tty(?:USB|S)[0-9]+",
            regex: true,
            color: KeywordColor::CUSTOM,
        };
        base.validate().unwrap();
        for text in [
            "[",
            ".*",
            "a?",
            "(abc)",
            "(?P<ip>a)",
            r"\b",
            r"(?=x)",
            "x{9999999}",
            "a\u{202e}b",
        ] {
            assert!(KeywordRule { text, ..base }.validate().is_err(), "{text}");
        }
        for color in [KeywordColor::Rgb(0x1000000), KeywordColor::Ansi(16)] {
            assert!(KeywordRule { color, ..base }.validate().is_err());
        }
        assert!(
            Keywords::configured(false, false, false, KeywordColor::BUILTINS, &[base; 9]).is_err()
        );
    }

    #[test]
    fn rgb_keywords_leave_explicit_foregrounds_and_backgrounds_untouched() {
        let mut term = Term::new(Default::default(), &Size(60, 2), VoidListener);
        let mut vte: Processor = Processor::default();
        vte.advance(
            &mut term,
            b"ttyS1 \x1b[32mttyS2\x1b[0m \x1b[41mttyS3\x1b[0m ttyS4",
        );
        let p = Palette::default();
        let custom = KeywordRule {
            text: "ttyS[0-9]+",
            regex: true,
            color: KeywordColor::Rgb(0x6aaeff),
        };
        let rules =
            Keywords::configured(false, false, false, KeywordColor::BUILTINS, &[custom]).unwrap();
        let mut frame = Frame::default();
        frame.refresh_shifted(&mut term, false, &p, 0, rules.as_ref());
        let line = &frame.lines[0];
        let styled = line
            .iter()
            .filter(|r| r.fg == 0x6aaeff)
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(styled, ["ttyS1", "ttyS4"]);
        assert!(line.iter().any(|r| r.text == "ttyS2" && r.fg == p.ansi[2]));
        assert!(
            line.iter()
                .any(|r| r.text == "ttyS3" && r.bg == p.ansi[1] && r.fg == p.foreground)
        );
        let raw = line.iter().map(|r| r.text.as_str()).collect::<String>();
        assert_eq!(raw.trim_end(), "ttyS1 ttyS2 ttyS3 ttyS4");
    }

    #[test]
    fn preserve_explicit_sgr_even_when_it_matches_the_theme_foreground() {
        let mut term = Term::new(Default::default(), &Size(64, 2), VoidListener);
        let mut vte: Processor = Processor::default();
        vte.advance(
            &mut term,
            b"ERROR \x1b[38;2;230;227;220mERROR\x1b[0m \x1b[32mFAIL\x1b[0m WARN",
        );
        let p = Palette::default();
        let rules = Keywords::compile(true, false, false, &[]).unwrap();
        let mut frame = Frame::default();
        frame.refresh_shifted(&mut term, false, &p, 0, rules.as_ref());
        let line = &frame.lines[0];
        assert_eq!(line[0].fg, p.ansi[1]);
        assert!(
            line.iter()
                .any(|r| r.text == "ERROR" && r.fg == p.foreground)
        );
        assert!(line.iter().any(|r| r.text == "FAIL" && r.fg == p.ansi[2]));
        let plain = |f: &Frame| {
            f.lines[0]
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>()
        };
        assert_eq!(plain(&frame), plain(&Frame::capture(&term, false)));
        assert_eq!(plain(&frame).trim_end(), "ERROR ERROR FAIL WARN");
    }

    #[test]
    fn highlights_git_progress_rates_urls_and_ops_status_rails() {
        let rules = Keywords::compile(true, true, true, &[]).unwrap().unwrap();
        let text = "GIT: alps/cts.git 100% 76.98 MiB/s done. https://ubuntu.com/esm denied";
        let hits: Vec<_> = rules.hits(text).map(|(r, c)| (&text[r], c)).collect();
        let ansi = KeywordColor::BUILTINS;
        assert!(hits.contains(&("GIT: alps/cts.git", ansi[3])), "{hits:?}");
        assert!(hits.contains(&("100%", ansi[2])), "{hits:?}");
        assert!(hits.contains(&("76.98 MiB/s", ansi[1])), "{hits:?}");
        assert!(hits.contains(&("done", ansi[2])), "{hits:?}");
        assert!(
            hits.contains(&("https://ubuntu.com/esm", ansi[3])),
            "{hits:?}"
        );
        assert!(hits.contains(&("denied", ansi[0])), "{hits:?}");
    }
}
