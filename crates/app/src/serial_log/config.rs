use super::*;
use forge_terminal::Keywords;
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Arc};

const FILE: &str = "session-log-v1";
const INVALID: &str = "会话日志设置无效，已保留原文件";
const LIMIT: usize = 12 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preferences {
    pub ssh: bool,
    pub serial: bool,
    pub levels: bool,
    pub addresses: bool,
    pub sources: bool,
    pub terms: Vec<String>,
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
            terms: Vec::new(),
            automatic: false,
            timestamps: true,
            folder: None,
        }
    }
}

impl Preferences {
    pub fn add(&mut self, term: &str) -> Result<(), String> {
        let term = term.trim();
        if term.is_empty()
            || term.len() > 64
            || term.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err("请输入 1–64 字节的纯文本".into());
        }
        if self.terms.len() >= 8 || self.terms.iter().any(|s| s == term) {
            return Err("关键词重复或已达到 8 条上限".into());
        }
        self.terms.push(term.into());
        Ok(())
    }

    fn decode(data: &[u8]) -> Result<Self, String> {
        let prefs: Self = serde_json::from_slice(data).map_err(|_| INVALID)?;
        let mut check = Self::default();
        for term in &prefs.terms {
            check.add(term)?;
        }
        if check.terms != prefs.terms {
            return Err(INVALID.into());
        }
        if let Some(dir) = &prefs.folder {
            output::local_path(dir)?;
        }
        Ok(prefs)
    }

    fn load_at(dir: &Path) -> Result<(Self, Option<Vec<u8>>), String> {
        let path = dir.join(FILE);
        layout::inspect(&path, true, true)?;
        let data = layout::read_limited(&path, LIMIT)?;
        let prefs = data
            .as_deref()
            .map(Self::decode)
            .transpose()?
            .unwrap_or_default();
        Ok((prefs, data))
    }

    pub fn save(&self, old: &Self) -> Result<Config, String> {
        let next = Config::compile(self.clone())?;
        if let Some(path) = &self.folder {
            output::check_folder(path)?;
        }
        let dir = layout::config_directory()?;
        let _guard = layout::lock(&dir, true)?;
        let (stored, before) = Self::load_at(&dir)?;
        if &stored != old {
            return Err("其他窗口已修改日志设置，请重新加载".into());
        }
        let data = serde_json::to_vec(self).map_err(|_| INVALID)?;
        Self::decode(&data)?;
        layout::commit_limited(&dir, FILE, before.as_deref(), &data, LIMIT)?;
        Ok(next)
    }
}

pub(crate) struct Config {
    pub prefs: Preferences,
    pub rules: Option<Arc<Keywords>>,
}

impl Config {
    fn compile(prefs: Preferences) -> Result<Self, String> {
        let rules = Keywords::compile(prefs.levels, prefs.addresses, prefs.sources, &prefs.terms)?
            .map(Arc::new);
        Ok(Self { prefs, rules })
    }

    pub fn read(smoke: bool) -> Result<Self, String> {
        Self::compile(if smoke {
            Preferences::default()
        } else {
            Preferences::load_at(&layout::config_directory()?)?.0
        })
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
    fn opt_in_only_and_bounded_settings() {
        let mut p = Preferences::default();
        assert!(!p.automatic && p.ssh && p.serial);
        p.add("字面.*").unwrap();
        assert!(p.add("字面.*").is_err());
        assert!(p.add("\x1b[31m").is_err());
        p.automatic = true;
        p.ssh = false;
        p.timestamps = false;
        assert_eq!(
            Preferences::decode(&serde_json::to_vec(&p).unwrap()).unwrap(),
            p
        );
        p.folder = Some(PathBuf::from("../unsafe"));
        assert!(Preferences::decode(&serde_json::to_vec(&p).unwrap()).is_err());
        p.folder = None;
        p.terms = vec!["x".repeat(65)];
        assert!(Preferences::decode(&serde_json::to_vec(&p).unwrap()).is_err());
    }
}
