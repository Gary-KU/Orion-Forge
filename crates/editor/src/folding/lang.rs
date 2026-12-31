//! Language classification and C/C++ preprocessor/bracket syntax helpers.
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScanLang {
    C,
    Cpp,
    Rust,
    Css,
    Js,
    Json,
    Python,
    HashLine,
    Plain,
}

impl ScanLang {
    pub(super) fn detect(path: &Path) -> Self {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(name.as_str(), "makefile" | "gnumakefile" | "kbuild") || ext == "mk" {
            return Self::HashLine;
        }
        if name == "kconfig" || name.starts_with("kconfig.") || name.ends_with("_defconfig") {
            return Self::HashLine;
        }
        match ext.as_str() {
            "c" | "h" | "dts" | "dtsi" | "ld" | "lds" => Self::C,
            "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "inl" => Self::Cpp,
            "rs" => Self::Rust,
            "css" | "scss" | "less" => Self::Css,
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "java" | "kt" | "kts" | "go" | "bp" => {
                Self::Js
            }
            "json" => Self::Json,
            "py" | "pyi" => Self::Python,
            "yml" | "yaml" | "toml" | "sh" | "bash" | "zsh" | "ini" | "cfg" | "conf" => {
                Self::HashLine
            }
            _ => Self::Plain,
        }
    }

    pub(super) fn has_c_comments(self) -> bool {
        matches!(
            self,
            Self::C | Self::Cpp | Self::Rust | Self::Css | Self::Js | Self::Plain
        )
    }

    pub(super) fn has_line_slash_comments(self) -> bool {
        matches!(self, Self::C | Self::Cpp | Self::Rust | Self::Js)
    }

    pub(super) fn has_hash_comments(self) -> bool {
        matches!(self, Self::Python | Self::HashLine)
    }

    pub(super) fn has_preprocessor(self) -> bool {
        matches!(self, Self::C | Self::Cpp)
    }

    pub(super) fn nested_block_comments(self) -> bool {
        self == Self::Rust
    }
}

pub(super) fn matching_closer(open: u8) -> u8 {
    match open {
        b'{' => b'}',
        b'[' => b']',
        b'(' => b')',
        _ => 0,
    }
}

pub(super) fn is_zero_condition(cond: &[u8]) -> bool {
    let mut s = cond;
    if let Some(idx) = s.windows(2).position(|w| w == b"//") {
        s = &s[..idx];
    }
    while let Some(start) = s.windows(2).position(|w| w == b"/*") {
        if let Some(rel_end) = s[start + 2..].windows(2).position(|w| w == b"*/") {
            let after = start + 2 + rel_end + 2;
            let trimmed = s[..start].trim_ascii();
            let rest = s[after..].trim_ascii();
            if !trimmed.is_empty() && rest.is_empty() {
                s = trimmed;
                continue;
            }
            if trimmed.is_empty() {
                s = rest;
                continue;
            }
            return false;
        } else {
            s = &s[..start];
            break;
        }
    }
    let trimmed = s.trim_ascii();
    let inner = trimmed
        .strip_prefix(b"(")
        .and_then(|s| s.strip_suffix(b")"))
        .map(<[u8]>::trim_ascii)
        .unwrap_or(trimmed);
    inner == b"0"
}

pub(super) fn parse_pp_directive(line_bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let trimmed = line_bytes.trim_ascii_start();
    let rest = trimmed.strip_prefix(b"#")?.trim_ascii_start();
    let kw_len = rest.iter().take_while(|b| b.is_ascii_alphabetic()).count();
    if kw_len == 0 {
        return None;
    }
    Some((&rest[..kw_len], &rest[kw_len..]))
}
