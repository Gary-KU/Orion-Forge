use super::*;
use forge_terminal::{KeywordColor, KeywordRule, Keywords};
use serde::{Deserialize, Deserializer, Serialize};
use std::{path::Path, sync::Arc};

const FILE: &str = "session-log-v1";
const INVALID: &str = "会话日志设置无效，已保留原文件";
const LIMIT: usize = 12 * 1024;

// The terminal engine is deliberately independent of our JSON wire format.
#[derive(Deserialize, Serialize)]
#[serde(remote = "KeywordColor")]
enum WireColor {
    Ansi(u8),
    Rgb(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
struct Color(#[serde(with = "WireColor")] KeywordColor);

fn default_colors() -> [Color; 6] {
    KeywordColor::BUILTINS.map(Color)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub text: String,
    pub regex: bool,
    color: Color,
}

impl Rule {
    fn spec(&self) -> KeywordRule<'_> {
        KeywordRule {
            text: &self.text,
            regex: self.regex,
            color: self.color.0,
        }
    }
}

fn read_terms<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<Rule>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Entry {
        Literal(String),
        Styled(Rule),
    }
    Ok(Vec::<Entry>::deserialize(de)?
        .into_iter()
        .map(|entry| match entry {
            Entry::Literal(text) => Rule {
                text,
                regex: false,
                color: Color(KeywordColor::CUSTOM),
            },
            Entry::Styled(rule) => rule,
        })
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preferences {
    pub ssh: bool,
    pub serial: bool,
    pub levels: bool,
    pub addresses: bool,
    pub sources: bool,
    #[serde(default = "default_colors")]
    builtin: [Color; 6],
    #[serde(deserialize_with = "read_terms")]
    pub terms: Vec<Rule>,
    pub automatic: bool,
    pub timestamps: bool,
    pub folder: Option<PathBuf>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            ssh: true,
            serial: true,
            levels: true,
            addresses: true,
            sources: true,
            builtin: default_colors(),
            terms: Vec::new(),
            automatic: false,
            timestamps: true,
            folder: None,
        }
    }
}

impl Preferences {
    pub fn color(&self, slot: usize) -> Option<KeywordColor> {
        if slot < self.builtin.len() {
            Some(self.builtin[slot].0)
        } else {
            self.terms.get(slot - self.builtin.len()).map(|t| t.color.0)
        }
    }

    pub fn assign(&mut self, slot: usize, color: KeywordColor) {
        if slot < self.builtin.len() {
            self.builtin[slot] = Color(color);
        } else if let Some(rule) = self.terms.get_mut(slot - self.builtin.len()) {
            rule.color = Color(color);
        }
    }

    pub fn update(&mut self, index: Option<usize>, term: &str, regex: bool) -> Result<(), String> {
        let term = term.trim();
        if (index.is_none() && self.terms.len() >= 8)
            || self
                .terms
                .iter()
                .enumerate()
                .any(|(i, s)| Some(i) != index && s.text == term && s.regex == regex)
        {
            return Err("关键词重复或已达到 8 条上限".into());
        }
        KeywordRule {
            text: term,
            regex,
            color: KeywordColor::CUSTOM,
        }
        .validate()?;
        if let Some(i) = index {
            let rule = self.terms.get_mut(i).ok_or("该规则已移除")?;
            rule.text = term.to_owned();
            rule.regex = regex;
        } else {
            self.terms.push(Rule {
                text: term.to_owned(),
                regex,
                color: Color(KeywordColor::CUSTOM),
            });
        }
        Ok(())
    }

    fn compile(&self) -> Result<Option<Keywords>, String> {
        let custom: Vec<_> = self.terms.iter().map(Rule::spec).collect();
        Keywords::configured(
            self.levels,
            self.addresses,
            self.sources,
            self.builtin.map(|c| c.0),
            &custom,
        )
    }

    fn decode(data: &[u8]) -> Result<Config, String> {
        let prefs: Self = serde_json::from_slice(data).map_err(|_| INVALID)?;
        if prefs.terms.len() > 8
            || prefs.terms.iter().enumerate().any(|(i, t)| {
                t.text.trim() != t.text
                    || prefs.terms[..i]
                        .iter()
                        .any(|other| t.regex == other.regex && t.text == other.text)
            })
        {
            return Err(INVALID.into());
        }
        if let Some(dir) = &prefs.folder {
            output::local_path(dir)?;
        }
        Config::compile(prefs).map_err(|_| INVALID.to_owned())
    }

    fn load_at(dir: &Path) -> Result<(Config, Option<Vec<u8>>), String> {
        let path = dir.join(FILE);
        layout::inspect(&path, true, true)?;
        let data = layout::read_limited(&path, LIMIT)?;
        let config = match data.as_deref() {
            Some(bytes) => Self::decode(bytes)?,
            None => Config::compile(Self::default())?,
        };
        Ok((config, data))
    }

    fn save_at(&self, dir: &Path, old: &Self) -> Result<Config, String> {
        if self.folder != old.folder
            && let Some(path) = &self.folder
        {
            output::check_folder(path)?;
        }
        let data = serde_json::to_vec(self).map_err(|_| INVALID)?;
        let next = Self::decode(&data)?;
        let _guard = layout::lock(dir, true)?;
        let (stored, before) = Self::load_at(dir)?;
        if &stored.prefs != old {
            return Err("其他窗口已修改日志设置，请重新加载".into());
        }
        layout::commit_limited(dir, FILE, before.as_deref(), &data, LIMIT)?;
        Ok(next)
    }

    pub fn save(&self, old: &Self) -> Result<Config, String> {
        let dir = layout::config_directory()?;
        self.save_at(&dir, old)
    }
}

pub(crate) struct Config {
    pub prefs: Preferences,
    pub rules: Option<Arc<Keywords>>,
}

impl Config {
    fn compile(prefs: Preferences) -> Result<Self, String> {
        let rules = prefs.compile()?.map(Arc::new);
        Ok(Self { prefs, rules })
    }

    pub fn read(smoke: bool) -> Result<Self, String> {
        if smoke {
            Self::compile(Preferences::default())
        } else {
            Ok(Preferences::load_at(&layout::config_directory()?)?.0)
        }
    }

    pub fn rules_for(&self, session: &Session) -> Option<&Arc<Keywords>> {
        let enabled = if session.term.serial_log().is_some() {
            self.prefs.serial
        } else {
            session.desk.is_some() && self.prefs.ssh
        };
        if enabled { self.rules.as_ref() } else { None }
    }

    pub fn apply(&self, session: &Session) {
        if session.desk.is_some() || session.term.serial_log().is_some() {
            session.term.set_keywords(self.rules_for(session).cloned());
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self::read(true).unwrap_or_else(|_| Self {
            prefs: Preferences::default(),
            rules: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn legacy_literal_styles_roundtrip_and_survive_edits() {
        let legacy = br#"{"ssh":true,"serial":true,"levels":true,"addresses":true,"sources":true,"terms":["[a]+"],"automatic":false,"timestamps":true,"folder":null}"#;
        let Config { mut prefs, rules } = Preferences::decode(legacy).unwrap();
        let rules = rules.unwrap();
        assert_eq!(
            rules.hits("[a]+ aaa").collect::<Vec<_>>(),
            [(0..4, KeywordColor::CUSTOM)]
        );
        prefs.assign(0, KeywordColor::Rgb(0xee7777));
        prefs.assign(6, KeywordColor::Ansi(3));
        prefs.update(Some(0), "ttyUSB[0-9]+", true).unwrap();
        prefs.update(None, "关键", false).unwrap();
        prefs.assign(7, KeywordColor::Rgb(0x86aabc));
        let before = prefs.clone();
        assert!(prefs.update(Some(0), "(", true).is_err());
        assert!(prefs.update(Some(0), "关键", false).is_err());
        assert_eq!(before, prefs);
        let read = Preferences::decode(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(read.prefs, prefs);
        let rules = read.rules.unwrap();
        assert_eq!(
            rules
                .hits("ERROR ttyUSB3 关键")
                .map(|(_, color)| color)
                .collect::<Vec<_>>(),
            [
                KeywordColor::Rgb(0xee7777),
                KeywordColor::Ansi(3),
                KeywordColor::Rgb(0x86aabc)
            ]
        );
    }

    #[test]
    fn invalid_rules_and_colors_are_never_loaded_or_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut prefs = Preferences::default();
        prefs.update(None, "[ab]+", true).unwrap();
        let mut broken = prefs.clone();
        broken.terms[0].text = ".*".to_string();
        let mut bad_color = prefs.clone();
        bad_color.assign(6, KeywordColor::Rgb(0xffffff01));
        prefs.assign(0, KeywordColor::Ansi(255));
        for bad in [broken, bad_color, prefs] {
            let data = serde_json::to_vec(&bad).unwrap();
            std::fs::write(&path, &data).unwrap();
            assert!(Preferences::decode(&data).is_err());
            assert!(Preferences::load_at(dir.path()).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), data);
        }
    }

    #[test]
    fn opt_in_only_and_bounded_settings() {
        let mut p = Preferences::default();
        assert!(!p.automatic && p.ssh && p.serial);
        p.update(None, "字面.*", false).unwrap();
        assert!(p.update(None, "字面.*", false).is_err());
        assert!(p.update(None, "\x1b[31m", false).is_err());
        p.automatic = true;
        p.ssh = false;
        p.timestamps = false;
        assert_eq!(
            Preferences::decode(&serde_json::to_vec(&p).unwrap())
                .unwrap()
                .prefs,
            p
        );
        p.folder = Some(PathBuf::from("../unsafe"));
        assert!(Preferences::decode(&serde_json::to_vec(&p).unwrap()).is_err());
        p.folder = None;
        p.terms[0].text = "x".repeat(65);
        assert!(Preferences::decode(&serde_json::to_vec(&p).unwrap()).is_err());
    }

    #[test]
    fn unchanged_missing_folder_allows_toggle_save_but_new_missing_folder_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root =
            PathBuf::from(layout::ordinary(&std::fs::canonicalize(dir.path()).unwrap()).unwrap());
        let folder = root.join("removed-logs");
        std::fs::create_dir(&folder).unwrap();

        let initial = Preferences::default();
        let mut with_folder = initial.clone();
        with_folder.folder = Some(folder.clone());
        let saved = with_folder.save_at(&root, &initial).unwrap();
        assert_eq!(saved.prefs.folder, Some(folder.clone()));

        std::fs::remove_dir(&folder).unwrap();
        assert!(!folder.exists());

        let mut toggled = saved.prefs.clone();
        toggled.levels = !toggled.levels;
        let updated = toggled.save_at(&root, &saved.prefs).unwrap();
        assert_eq!(updated.prefs.levels, toggled.levels);
        assert_eq!(updated.prefs.folder, Some(folder));
        assert_eq!(Preferences::load_at(&root).unwrap().0.prefs, updated.prefs);

        let mut new_missing = updated.prefs.clone();
        new_missing.folder = Some(root.join("never-created"));
        assert!(new_missing.save_at(&root, &updated.prefs).is_err());
        assert_eq!(Preferences::load_at(&root).unwrap().0.prefs, updated.prefs);
    }
}
