//! Persisted opt-in configuration for the local diagnostics & control channel.
//! Stored atomically in `<config_dir>/diag-v1` (max 256 bytes, JSON).
//! Disabled by default (`enabled: false, allow_control: false`).
use crate::layout;
use serde::{Deserialize, Serialize};
use std::path::Path;

const FILE: &str = "diag-v1";
const LIMIT: usize = 256;
const INVALID: &str = "诊断配置损坏或超出大小限制，已保留原文件";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Config {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub allow_control: bool,
}

impl Config {
    pub(crate) fn read() -> Result<Self, String> {
        read_at(&layout::config_directory()?)
    }

    pub(crate) fn save(&self) -> Result<(), String> {
        save_at(&layout::config_directory()?, self)
    }
}

fn decode(bytes: &[u8]) -> Result<Config, String> {
    if bytes.len() > LIMIT {
        return Err(INVALID.into());
    }
    serde_json::from_slice(bytes).map_err(|_| INVALID.into())
}

fn encode(cfg: &Config) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(cfg).map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err(INVALID.into());
    }
    Ok(bytes)
}

fn read_at(dir: &Path) -> Result<Config, String> {
    let path = dir.join(FILE);
    layout::inspect(&path, true, true)?;
    match layout::read_limited(&path, LIMIT)? {
        None => Ok(Config::default()),
        Some(bytes) => decode(&bytes),
    }
}

fn save_at(dir: &Path, cfg: &Config) -> Result<(), String> {
    let bytes = encode(cfg)?;
    let _guard = layout::lock(dir, true)?;
    let path = dir.join(FILE);
    layout::inspect(&path, true, true)?;
    let before = layout::read_limited(&path, LIMIT)?;
    if let Some(existing) = &before {
        decode(existing)?;
    }
    if before.as_deref() == Some(bytes.as_slice()) {
        return Ok(());
    }
    layout::commit_limited(dir, FILE, before.as_deref(), &bytes, LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        hash::{BuildHasher, RandomState},
        path::PathBuf,
    };

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let base = std::env::temp_dir();
            #[cfg(target_os = "macos")]
            let base = base.canonicalize().unwrap();
            let dir = base.join(format!(
                "ft-diag-cfg-{}-{:016x}",
                std::process::id(),
                RandomState::new().hash_one(0)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            for name in [FILE, "workspace.lock"] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn defaults_to_disabled_and_read_only() {
        let dir = TempDir::new();
        let cfg = read_at(&dir.0).unwrap();
        assert_eq!(
            cfg,
            Config {
                enabled: false,
                allow_control: false,
            }
        );
        assert!(!dir.0.join("workspace.lock").exists());

        fs::write(dir.0.join(FILE), b"{}").unwrap();
        assert_eq!(read_at(&dir.0).unwrap(), Config::default());
    }

    #[test]
    fn round_trips_all_flag_combinations() {
        let dir = TempDir::new();
        for enabled in [false, true] {
            for allow_control in [false, true] {
                let expected = Config {
                    enabled,
                    allow_control,
                };
                save_at(&dir.0, &expected).unwrap();
                assert_eq!(read_at(&dir.0).unwrap(), expected);
                // Saving identical value is a no-op.
                save_at(&dir.0, &expected).unwrap();
                assert_eq!(read_at(&dir.0).unwrap(), expected);
            }
        }
    }

    #[test]
    fn preserves_corrupt_and_oversized_files() {
        let dir = TempDir::new();
        let path = dir.0.join(FILE);
        let samples: [&[u8]; 4] = [
            b"{broken json",
            br#"{"enabled":"yes"}"#,
            b"not json at all",
            &[b' '; LIMIT + 1],
        ];
        for sample in samples {
            fs::write(&path, sample).unwrap();
            assert!(read_at(&dir.0).is_err());
            assert!(
                save_at(
                    &dir.0,
                    &Config {
                        enabled: true,
                        allow_control: false,
                    }
                )
                .is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), sample);
        }
    }
}
