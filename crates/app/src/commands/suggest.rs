//! Lightweight inline command suggestions (WindTerm style):
//! - `h` (coral): current session command history
//! - `c` (pink): common Linux / embedded / git commands
//! - `s` (purple): multi-word subcommands & kernel snippets
//!
//! Runs locally on the echoed prompt prefix only; never logs or persists input.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Command,
    History,
    Subcommand,
}

impl Kind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Command => "c",
            Self::History => "h",
            Self::Subcommand => "s",
        }
    }

    pub fn color(self) -> u32 {
        match self {
            Self::Command => 0xd96ba8,
            Self::History => 0xe0746a,
            Self::Subcommand => 0xb37ee0,
        }
    }
}

pub struct Menu {
    pub prefix: String,
    pub items: Vec<Item>,
    pub selected: Option<usize>,
    pub cursor: (usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub text: String,
    pub hint: &'static str,
    pub kind: Kind,
    /// Byte indices of characters matching the typed prefix (for bold highlighting).
    pub matches: Vec<usize>,
    /// True when the suggestion starts with the exact typed prefix (safe to append suffix).
    pub is_prefix: bool,
}

const COMMANDS: &[&str] = &[
    "adb",
    "apt",
    "cat",
    "cd",
    "chmod",
    "chown",
    "clear",
    "cp",
    "curl",
    "df",
    "dmesg",
    "docker",
    "du",
    "echo",
    "export",
    "fastboot",
    "find",
    "free",
    "git",
    "grep",
    "head",
    "htop",
    "ip",
    "journalctl",
    "kill",
    "less",
    "ll",
    "ls",
    "lsblk",
    "lsmod",
    "lspci",
    "lsusb",
    "make",
    "mkdir",
    "mount",
    "mv",
    "nano",
    "ping",
    "ps",
    "pwd",
    "python3",
    "repo",
    "rg",
    "rm",
    "rsync",
    "scp",
    "sed",
    "ssh",
    "ss",
    "sudo",
    "systemctl",
    "tail",
    "tar",
    "top",
    "touch",
    "uname",
    "vi",
    "vim",
    "wget",
    "which",
];

const SUBCOMMANDS: &[&str] = &[
    "git add",
    "git am",
    "git branch",
    "git checkout",
    "git clone",
    "git commit",
    "git diff",
    "git fetch",
    "git log",
    "git log --oneline -20",
    "git pull",
    "git push",
    "git rebase",
    "git reset",
    "git show",
    "git status",
    "git stash",
    "git submodule",
    "dmesg | tail -n 60",
    "df -h",
    "du -sh *",
    "free -h",
    "ip a",
    "ls -la",
    "lsblk -f",
    "ps aux | grep",
    "ss -tulpn",
    "tail -f",
    "uname -a",
    "repo sync",
    "repo status",
    "make menuconfig",
    "make -j$(nproc)",
    "systemctl status",
    "journalctl -xe",
    "cat /proc/device-tree/model",
    "python3 scripts/clang-tools/gen_compile_commands.py",
];

fn match_positions(
    candidate: &str,
    query: &str,
    allow_substring: bool,
) -> Option<(u8, Vec<usize>)> {
    if query.is_empty() || candidate == query {
        return None;
    }
    let cand_lower = candidate.to_ascii_lowercase();
    let q_lower = query.to_ascii_lowercase();
    if candidate.starts_with(query) && candidate.len() > query.len() {
        let pos = candidate
            .char_indices()
            .take(query.chars().count())
            .map(|(i, _)| i)
            .collect();
        return Some((0, pos));
    }
    if cand_lower.starts_with(&q_lower) && candidate.len() > query.len() {
        let pos = candidate
            .char_indices()
            .take(query.chars().count())
            .map(|(i, _)| i)
            .collect();
        return Some((1, pos));
    }
    // Contiguous substring only for user history; never emit noisy scattered
    // subsequence hits like `ls` -> `python3 scripts/clang-tools/...`.
    if allow_substring && let Some(at) = cand_lower.find(&q_lower) {
        let start_chars = cand_lower[..at].chars().count();
        let len_chars = q_lower.chars().count();
        let pos = candidate
            .char_indices()
            .skip(start_chars)
            .take(len_chars)
            .map(|(i, _)| i)
            .collect();
        return Some((2, pos));
    }
    None
}

/// Rank up to 7 autocomplete suggestions for the echoed prompt `prefix`.
/// Skips filesystem paths (`/` or `./` or `~/`) so real shell Tab completion stays native.
pub fn suggest(prefix: &str, history: &[String], history_enabled: bool) -> Vec<Item> {
    if super::slash::is_slash_prefix(prefix) {
        return super::slash::matching(prefix)
            .into_iter()
            .map(|spec| {
                let q_len = prefix.chars().count();
                let matches = if spec.name.starts_with(prefix) {
                    spec.name
                        .char_indices()
                        .take(q_len)
                        .map(|(i, _)| i)
                        .collect()
                } else {
                    Vec::new()
                };
                Item {
                    text: spec.name.to_owned(),
                    hint: spec.hint,
                    kind: Kind::Command,
                    matches,
                    is_prefix: spec.name.starts_with(prefix),
                }
            })
            .collect();
    }
    if prefix.len() < 2
        || prefix.trim().is_empty()
        || prefix.ends_with(' ')
        || prefix.contains('/')
        || prefix.starts_with('.')
        || prefix.starts_with('~')
    {
        return Vec::new();
    }
    let mut ranked: Vec<(u8, u8, usize, Item)> = Vec::new();
    let mut seen = std::collections::HashSet::<String>::new();

    let mut push = |text: &str, kind: Kind, kind_rank: u8, idx: usize| {
        if !seen.insert(text.to_owned()) {
            return;
        }
        let Some((match_rank, matches)) = match_positions(text, prefix, kind == Kind::History)
        else {
            return;
        };
        let is_prefix = text.starts_with(prefix);
        ranked.push((
            match_rank,
            kind_rank,
            idx,
            Item {
                text: text.to_owned(),
                hint: "",
                kind,
                matches,
                is_prefix,
            },
        ));
    };

    if history_enabled {
        for (i, h) in history.iter().enumerate() {
            push(h, Kind::History, 1, i);
        }
    }
    for (i, &c) in COMMANDS.iter().enumerate() {
        push(c, Kind::Command, 0, i);
    }
    for (i, &s) in SUBCOMMANDS.iter().enumerate() {
        push(s, Kind::Subcommand, 2, i);
    }

    ranked.sort_by_key(|(mr, kr, idx, _)| {
        // Keep exact bare commands first, then user history (prefix & fuzzy),
        // then generic built-in subcommands — matching WindTerm's popup order.
        let bucket = match (*mr, *kr) {
            (0, 0) => 0, // Command exact prefix (`git`)
            (0, 1) => 1, // History exact prefix (`git log`)
            (_, 1) => 2, // History substring / fuzzy (`cd gpio`)
            (0, 2) => 3, // Subcommand exact prefix (`git add`)
            (1, _) => 4,
            (2, _) => 5,
            _ => 6,
        };
        (bucket, *mr, *kr, *idx)
    });
    ranked
        .into_iter()
        .take(7)
        .map(|(_, _, _, item)| item)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn ranks_prefix_commands_history_and_subcommands() {
        let hist = vec!["git log".to_owned(), "cd gpio".to_owned()];
        let items = suggest("gi", &hist, true);
        assert_eq!(items[0].text, "git");
        assert_eq!(items[0].kind, Kind::Command);
        assert!(
            items
                .iter()
                .any(|it| it.text == "git log" && it.kind == Kind::History)
        );
        assert!(
            items
                .iter()
                .any(|it| it.text == "git add" && it.kind == Kind::Subcommand)
        );
        let sub = suggest("gp", &hist, true);
        assert!(
            sub.iter()
                .any(|it| it.text == "cd gpio" && it.kind == Kind::History && !it.is_prefix)
        );
        let ls = suggest("ls", &[], false);
        assert!(!ls.iter().any(|it| it.text.contains("gen_compile_commands")));
    }

    #[test]
    fn leaves_paths_to_native_shell_tab_completion() {
        assert!(suggest("drivers/b", &[], false).is_empty());
        assert!(suggest("./run", &[], false).is_empty());
        assert!(suggest("g", &[], false).is_empty());
    }
}
