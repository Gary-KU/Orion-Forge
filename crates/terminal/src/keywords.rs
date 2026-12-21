//! Only the damaged, unstyled portion of a visible row is scanned. The
//! matcher is compiled once per settings change and shared across sessions.
use crate::{Palette, Run};
use regex::{Regex, RegexBuilder};
use std::{net::Ipv4Addr, ops::Range};

#[derive(Debug)]
pub struct Keywords(Regex);

impl Keywords {
    pub fn compile(
        levels: bool,
        ip: bool,
        source: bool,
        terms: &[String],
    ) -> Result<Option<Self>, String> {
        if terms.len() > 8
            || terms
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 64 || s.chars().any(char::is_control))
        {
            return Err("最多 8 条纯文本规则，每条 1–64 字节".into());
        }
        let mut parts = Vec::<String>::new();
        if levels {
            parts.push(r"(?P<error>(?i-u:\b(?:error|fail(?:ed|ure)?|kernel[ ]+panic|oops|panic|fatal|err|assert)\b)|失败|错误)".into());
            parts.push(r"(?P<warn>(?i-u:\b(?:warn(?:ing)?|timed?out)\b)|警告|超时)".into());
            parts.push(r"(?P<ok>(?i-u:\b(?:ok|success|passed|ready)\b)|成功)".into());
            parts.push(r"(?P<info>(?i-u:\b(?:(?:rockchip|rk3566|rk3568)(?:_[a-z0-9_]*)?|info|debug|trace)\b))".into());
        }
        if ip {
            parts.push(r"(?P<ip>(?-u:\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b))".into());
        }
        if source {
            parts.push(r"(?P<source>(?i-u:(?:[a-z]:)?[a-z0-9_./\\-]+\.(?:c|cc|cpp|cxx|h|hpp|rs|py|go|s|dtsi?|sh):[1-9][0-9]{0,8}\b))".into());
        }
        if !terms.is_empty() {
            let words = terms.iter().map(|s| regex::escape(s)).collect::<Vec<_>>();
            parts.push(format!("(?:{})", words.join("|")));
        }
        if parts.is_empty() {
            return Ok(None);
        }
        RegexBuilder::new(&parts.join("|"))
            .size_limit(1 << 20)
            .dfa_size_limit(1 << 20)
            .build()
            .map(|r| Some(Self(r)))
            .map_err(|_| "无法加载高亮规则".to_owned())
    }

    pub fn hits<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (Range<usize>, usize)> + 'a {
        let text = if text.len() > 8192 { "" } else { text };
        self.0.captures_iter(text).take(96).filter_map(move |hit| {
            let m = hit.get(0)?;
            let index = if hit.name("error").is_some() {
                1
            } else if hit.name("warn").is_some() {
                3
            } else if hit.name("ok").is_some() {
                2
            } else if hit.name("ip").is_some() {
                if m.as_str().parse::<Ipv4Addr>().is_err()
                    || text[..m.start()].ends_with('.')
                    || text[m.end()..].starts_with('.')
                {
                    return None;
                }
                6
            } else if hit.name("source").is_some() || hit.name("info").is_some() {
                4
            } else {
                5
            };
            Some((m.range(), index))
        })
    }

    pub(super) fn decorate(&self, line: &mut Vec<Run>, used: &mut usize, p: &Palette) {
        let index = *used - 1;
        let text = &line[index].text;
        if text.len() > 8192 || !self.0.is_match(text.trim_end()) {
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
        for (range, ink) in self.hits(&text) {
            emit(&text[prev..range.start], p.foreground);
            prev = range.end;
            emit(&text[range], p.ansi[ink]);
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
}
