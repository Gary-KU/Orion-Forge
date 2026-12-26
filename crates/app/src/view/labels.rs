//! Compact captions only. The original tab title, destination and path remain
//! available to the switcher. Nothing here inspects terminal output or does I/O.
use super::*;
use std::collections::{HashMap, HashSet};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

type Identity<'a> = (&'a str, &'a str, &'a str);

pub(super) fn remote_host(tab: &Tab) -> Option<&str> {
    match &tab.content {
        Content::Shell(shell) => shell.desk.as_ref().map(|desk| desk.host.as_str()),
        Content::Code(editor) => editor.origin.remote().map(|file| file.host.as_str()),
        Content::Graph(_) => None,
    }
}

/// Borrow the cache key, including the complete path even for equal file names.
pub(super) fn identity(tab: &Tab) -> (&str, &str, &str) {
    let title = tab.name.as_str();
    match &tab.content {
        Content::Shell(s) => (
            title,
            s.reconnect
                .as_ref()
                .map(|c| c.destination.as_str())
                .or_else(|| s.desk.as_ref().map(|d| d.host.as_str()))
                .unwrap_or(""),
            "",
        ),
        Content::Graph(g) => (title, "", &g.title),
        Content::Code(e) => match &e.origin {
            Origin::Remote { file, .. } | Origin::Log { file, .. } => {
                (title, &file.host, &file.path)
            }
            Origin::Local(path) => (title, "", path.to_str().unwrap_or("")),
        },
    }
}

#[derive(Default)]
struct Parts<'a> {
    base: &'a str,
    protocol: &'a str,
    host: &'a str,
    user: &'a str,
    port: &'a str,
    dir: &'a str,
}

fn address(raw: &str) -> (&str, &str, &str) {
    let (user, target) = raw.rsplit_once('@').unwrap_or(("", raw));
    if let Some(v6) = target.strip_prefix('[')
        && let Some((host, tail)) = v6.split_once(']')
    {
        return (user, host, tail.strip_prefix(':').unwrap_or(""));
    }
    if let Some((host, port)) = target.split_once(':')
        && !port.contains(':')
    {
        return (user, host, port);
    }
    (user, target, "")
}

fn parts<'a>((title, destination, path): Identity<'a>) -> Parts<'a> {
    let name = title.trim();
    let (user, host, port) = address(destination.trim());
    if !path.is_empty() {
        let (dir, base) = path.rsplit_once(['/', '\\']).unwrap_or(("", path));
        return Parts {
            base,
            dir,
            user,
            host,
            port,
            protocol: "",
        };
    }
    if !destination.is_empty() {
        let sftp = name.starts_with("SFTP  ");
        // Saved sessions may have a user-chosen alias. It takes precedence
        // over the login address; only strip synthesized connection titles.
        let base = if sftp || name.starts_with("SSH  ") || name == destination {
            host
        } else {
            name
        };
        return Parts {
            base,
            host,
            user,
            port,
            protocol: if sftp { "SFTP" } else { "SSH" },
            dir: "",
        };
    }
    if let Some(raw) = name.strip_prefix("Telnet  ") {
        let (_, host, port) = address(raw);
        return Parts {
            base: host,
            host,
            port,
            protocol: "Telnet",
            ..Default::default()
        };
    }
    if let Some((device, baud)) = name.split_once(' ')
        && baud.trim().parse::<u32>().is_ok()
    {
        let device = device.strip_prefix(r"\\.\").unwrap_or(device);
        if device
            .get(..3)
            .is_some_and(|s| s.eq_ignore_ascii_case("COM"))
            && device[3..].parse::<u32>().is_ok()
            || device.starts_with("/dev/")
        {
            return Parts {
                base: device.rsplit('/').next().unwrap_or(device),
                port: baud.trim(),
                ..Default::default()
            };
        }
    }
    Parts {
        base: name,
        ..Default::default()
    }
}

pub(super) fn safe(text: &str) -> String {
    text.chars().filter(|&c| !c.is_control() &&
        !matches!(c,'\u{061c}'|'\u{200e}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .collect()
}

fn parent(dir: &str, depth: usize) -> &str {
    dir.rsplit(['/', '\\']).nth(depth).unwrap_or("")
}

fn qualified(item: &Parts<'_>, all: &[Parts<'_>], peers: &[usize]) -> String {
    if peers.len() == 1 {
        return safe(item.base);
    }
    let mut title = String::new();
    let others = || peers.iter().map(|&i| &all[i]);
    let same_host = || others().filter(|p| p.host == item.host);
    if !item.protocol.is_empty() && same_host().any(|p| p.protocol != item.protocol) {
        title.push_str(item.protocol);
        title.push(' ');
    }
    if !item.user.is_empty() && same_host().any(|p| p.user != item.user && p.port == item.port) {
        title.push_str(item.user);
        title.push('@');
    }
    if item.base != item.host && !item.host.is_empty() && others().any(|p| p.host != item.host) {
        title.push_str(item.host);
        title.push('/');
    }
    // For two src/main.rs files, skip the identical "src" and use the first
    // meaningful parent. Never reveal a full home directory by default.
    if !item.dir.is_empty() && same_host().any(|p| p.dir != item.dir) {
        for (depth, name) in item.dir.rsplit(['/', '\\']).enumerate() {
            if !name.is_empty()
                && name != "."
                && same_host()
                    .filter(|p| p.dir != item.dir)
                    .all(|p| parent(p.dir, depth) != name)
            {
                title.push_str(name);
                title.push('/');
                break;
            }
        }
    }
    title.push_str(item.base);
    if !item.port.is_empty() && same_host().any(|p| p.port != item.port) {
        title.push(':');
        title.push_str(item.port);
    }
    safe(&title)
}

// Preserve grapheme boundaries. Reserve about two thirds for the useful tail
// (file extension, board suffix or final IPv4 octets).
pub(crate) fn fit(text: &str, columns: usize) -> String {
    if columns == 0 {
        return String::new();
    }
    if text.width() <= columns {
        return text.to_owned();
    }
    let budget = columns - 1;
    let mut used = 0;
    let mut left = 0;
    for g in text.graphemes(true) {
        if used + g.width() > (budget / 3).max((budget / 2).min(2)) {
            break;
        }
        left += g.len();
        used += g.width();
    }
    let mut right = text.len();
    for g in text[left..].graphemes(true).rev() {
        if used + g.width() > budget {
            break;
        }
        right -= g.len();
        used += g.width();
    }
    format!("{}…{}", &text[..left], &text[right..])
}

fn qualify(entries: Vec<Parts<'_>>) -> Vec<String> {
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, item) in entries.iter().enumerate() {
        groups.entry(item.base).or_default().push(i);
    }
    entries
        .iter()
        .map(|item| qualified(item, &entries, &groups[item.base]))
        .collect()
}

// Only elision and collision handling depend on available width.
pub(super) fn fit_all(names: &[String], columns: usize) -> Vec<String> {
    let mut short: Vec<_> = names.iter().map(|name| fit(name, columns)).collect();
    // A shared prefix may eat the only distinguishing part (east/west,
    // board id, parent directory). Trim it before falling back to numbering.
    if columns >= 5 {
        let mut collisions = HashMap::<String, Vec<usize>>::new();
        for (i, label) in short.iter().enumerate() {
            collisions.entry(label.clone()).or_default().push(i);
        }
        for group in collisions.values().filter(|g| g.len() > 1) {
            let first = &names[group[0]];
            let mut prefix = first.as_str();
            for &i in &group[1..] {
                let len = prefix
                    .graphemes(true)
                    .zip(names[i].graphemes(true))
                    .take_while(|(a, b)| a == b)
                    .map(|(a, _)| a.len())
                    .sum();
                prefix = &first[..len];
            }
            if prefix.is_empty() || group.iter().all(|&i| names[i] == *first) {
                continue;
            }
            for &i in group {
                let tail = &names[i][prefix.len()..];
                if !tail.is_empty() {
                    short[i] = format!("…{}", fit(tail, columns - 1));
                }
            }
        }
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for s in &short {
        *counts.entry(s).or_default() += 1;
    }
    if counts.len() == short.len() {
        return short;
    }
    // Number *all* colliding labels in tab order. Reserve literal labels
    // first, so a real file called "2·CMD" cannot collide with a numbered one.
    let mut used: HashSet<String> = short
        .iter()
        .filter(|s| counts[s.as_str()] == 1)
        .cloned()
        .collect();
    let mut next = HashMap::new();
    short
        .iter()
        .map(|compact| {
            if counts[compact.as_str()] == 1 {
                return compact.clone();
            }
            let n = next.entry(compact).or_insert(0usize);
            loop {
                *n += 1;
                let prefix = format!("{n}·");
                let size = prefix.width();
                if size >= columns {
                    let numeric = n.to_string();
                    if numeric.len() > columns {
                        return fit(&numeric, columns);
                    }
                    if used.insert(numeric.clone()) {
                        return numeric;
                    }
                    continue;
                }
                let label = format!("{prefix}{}", fit(compact, columns - size));
                if used.insert(label.clone()) {
                    return label;
                }
            }
        })
        .collect()
}

pub(super) fn qualified_names(tabs: &[Tab]) -> Vec<String> {
    qualify(tabs.iter().map(|tab| parts(identity(tab))).collect())
}

#[cfg(test)]
fn build(entries: Vec<Parts<'_>>, columns: usize) -> Vec<String> {
    fit_all(&qualify(entries), columns)
}

#[cfg(test)]
mod tests {
    use super::address;
    use super::{HashSet, UnicodeWidthStr, build, fit, parts, safe};

    #[test]
    fn shared_captions_follow_width_path_order_and_count() {
        use super::super::{Captions, RemoteFile, Tab};

        let file = |dir: &str| {
            Tab::from_remote(
                RemoteFile {
                    host: "fixture".into(),
                    path: format!("./{dir}/main.rs"),
                },
                String::new(),
            )
            .unwrap()
        };
        let mut tabs = vec![file("113"), file("112")];
        let mut cache = Captions::default();
        cache.refresh(&tabs, 16);
        let side = cache.side.clone();
        let first = cache.numbers[0].clone();
        assert_ne!(side[0], side[1]);
        assert_eq!(first.as_ref(), "01");
        assert_eq!(side[0].as_ptr(), cache.names[0].as_ptr());
        let qualified = cache.qualified[0].as_ptr();
        cache.refresh(&tabs, 8);
        assert_eq!(qualified, cache.qualified[0].as_ptr());
        assert_eq!(side[0].as_ptr(), cache.side[0].as_ptr());
        let narrow = cache.names[0].clone();
        cache.refresh(&tabs, 8);
        assert_eq!(narrow.as_ptr(), cache.names[0].as_ptr());
        tabs.swap(0, 1);
        cache.refresh(&tabs, 16);
        assert_eq!(cache.names[0], side[1]);
        assert_eq!(cache.numbers[0].as_ptr(), first.as_ptr());
        tabs[0] = file("119");
        cache.refresh(&tabs, 16);
        assert_ne!(cache.names[0], side[1]);
        tabs.extend((2..100).map(|i| file(&format!("board-{i}"))));
        cache.refresh(&tabs, 10);
        assert_eq!(cache.numbers[99].as_ref(), "100");
        for width in [6, 8, 12, 16, 22, 9] {
            cache.refresh(&tabs, width);
            let uncached = build(
                tabs.iter().map(|tab| parts(super::identity(tab))).collect(),
                width,
            );
            assert!(
                cache
                    .names
                    .iter()
                    .map(|s| s.as_ref())
                    .eq(uncached.iter().map(String::as_str))
            );
        }
        tabs.clear();
        cache.refresh(&tabs, 10);
        assert!(cache.qualified.is_empty());
        assert!(cache.numbers.is_empty() && cache.names.is_empty() && cache.side.is_empty());
    }

    #[test]
    #[ignore = "Timing probe for resizing 100 same-name tabs, run explicitly without other workloads"]
    fn resize_same_name_tabs() {
        use super::super::{Captions, RemoteFile, Tab};
        let tabs = (0..100)
            .map(|i| {
                Tab::from_remote(
                    RemoteFile {
                        host: "fixture".into(),
                        path: format!("./device-{i}/src/main.rs"),
                    },
                    String::new(),
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let mut cache = Captions::default();
        cache.refresh(&tabs, 16);
        for _ in 0..3 {
            let start = std::time::Instant::now();
            for width in (8..20).cycle().take(36) {
                cache.refresh(&tabs, width);
                std::hint::black_box(&cache.names);
            }
            eprintln!(
                "100 tabs, 36 width changes: {} us",
                start.elapsed().as_micros()
            );
            assert_eq!(cache.names.len(), 100);
            assert_eq!(cache.names.iter().collect::<HashSet<_>>().len(), 100);
        }
    }

    #[test]
    fn preserves_board_suffixes_serial_and_saved_alias() {
        let labels = build(
            vec![
                parts(("SSH  u@dev-board-113", "u@dev-board-113", "")),
                parts(("SSH  u@dev-board-113-2", "u@dev-board-113-2", "")),
                parts(("SSH  u@dev-board-112", "u@dev-board-112", "")),
                parts(("COM5 115200", "", "")),
                parts(("构建机", "dev@10.0.0.1", "")),
            ],
            8,
        );
        assert!(labels[0].ends_with("113"));
        assert!(labels[1].ends_with("113-2"));
        assert!(labels[2].ends_with("112"));
        assert_eq!(labels[3], "COM5");
        assert_eq!(labels[4], "构建机");
        assert!(labels.iter().all(|v| v.width() <= 8));
    }

    #[test]
    fn only_add_context_where_needed() {
        let labels = build(
            vec![
                parts(("main.rs", "", r"C:\alpha\src\main.rs")),
                parts(("main.rs", "", r"C:\beta\src\main.rs")),
                parts(("SSH  a@dev", "a@dev", "")),
                parts(("SSH  b@dev", "b@dev", "")),
                parts(("SSH  build:21", "build:21", "")),
                parts(("SSH  build:22", "build:22", "")),
                parts(("SFTP  notes.css", "u@pc", "./src/notes.css")),
            ],
            24,
        );
        assert_eq!(
            labels,
            [
                "alpha/main.rs",
                "beta/main.rs",
                "a@dev",
                "b@dev",
                "build:21",
                "build:22",
                "notes.css"
            ]
        );
        assert_eq!(address("u@[::1]:2202"), ("u", "::1", "2202"));
    }

    #[test]
    fn preserves_differences_inside_shared_prefix_and_suffix() {
        for (a, b, x, y) in [
            ("dev-east-113", "dev-west-113", "e", "w"),
            ("工程甲主板-113", "工程乙主板-113", "甲", "乙"),
        ] {
            let labels = build(vec![parts((a, "", "")), parts((b, "", ""))], 8);
            for (label, diff) in labels.iter().zip([x, y]) {
                assert!(label.contains(diff) && label.ends_with("113"), "{label}");
                assert!(label.width() <= 8);
            }
        }
        let labels = build(
            [
                "alpha/src/main.rs",
                "beta/src/main.rs",
                "tools/test/main.rs",
            ]
            .into_iter()
            .map(|path| parts(("main.rs", "", path)))
            .collect(),
            18,
        );
        assert_eq!(labels, ["alpha/main.rs", "beta/main.rs", "test/main.rs"]);
        let labels = build(
            ["board-113/src/main.rs", "board-112/src/main.rs"]
                .into_iter()
                .map(|path| parts(("main.rs", "", path)))
                .collect(),
            12,
        );
        assert!(labels[0].contains('3') && labels[1].contains('2'));
        assert!(labels.iter().all(|s| s.ends_with("main.rs")));
    }

    #[test]
    fn unicode_and_post_elision_collisions() {
        for width in 0..6 {
            assert!(fit("a中文112", width).width() <= width);
        }
        let keys = [
            "CMD",
            "CMD",
            "2·CMD",
            "长文件名甲甲.rs",
            "长文件名乙乙.rs",
            "A👩‍💻e\u{301}中文文件.rs",
        ];
        for width in 5..18 {
            let labels = build(
                keys.iter().map(|name| parts((name, "", ""))).collect(),
                width,
            );
            assert_eq!(labels.iter().collect::<HashSet<_>>().len(), keys.len());
            assert!(labels.iter().all(|name| name.width() <= width));
        }
        assert_eq!(safe("a\u{202e}\n文"), "a文");
        assert!(
            fit("abcdefgh.tar.gz", 10).ends_with(".tar.gz")
                || fit("abcdefgh.tar.gz", 10).ends_with("tar.gz")
        );
    }
}
