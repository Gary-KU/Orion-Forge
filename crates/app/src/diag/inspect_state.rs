//! Read-only workspace state and layout snapshots for local diagnostics.
use super::*;
use std::path::Path;

const MAX_STATUS_CHARS: usize = 512;
const MAX_TAB_NAME_CHARS: usize = 128;
const DEFAULT_REMOTE_LIST_MAX: usize = 200;
const MAX_REMOTE_LIST_ENTRIES: usize = 500;
const DEFAULT_ATLAS_LIMIT: usize = 8;
const MAX_ATLAS_LIMIT: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
struct RemoteListEntry {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    expanded: bool,
}

fn parse_bounded_usize(
    params: &Value,
    key: &str,
    default: usize,
    min: usize,
    max: usize,
) -> Result<usize, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => {
            let n = value
                .as_u64()
                .ok_or_else(|| format!("参数 {key} 必须为整数"))?;
            let min_u64 = min as u64;
            let max_u64 = max as u64;
            if !(min_u64..=max_u64).contains(&n) {
                return Err(format!("参数 {key} 超出范围（{min}..={max}）：{n}"));
            }
            Ok(n as usize)
        }
    }
}

fn parse_optional_str<'a>(params: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("参数 {key} 必须为字符串")),
    }
}

fn filter_and_truncate_entries(
    entries: impl IntoIterator<Item = RemoteListEntry>,
    filter: Option<&str>,
    max_entries: usize,
) -> (Vec<Value>, usize, bool) {
    let needle = filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let mut total = 0usize;
    let mut selected = Vec::new();
    for entry in entries {
        if let Some(ref needle) = needle
            && !entry.name.to_lowercase().contains(needle)
        {
            continue;
        }
        total += 1;
        if selected.len() < max_entries {
            selected.push(serde_json::json!({
                "name": entry.name,
                "path": entry.path,
                "is_dir": entry.is_dir,
                "size": entry.size,
                "expanded": entry.expanded,
            }));
        }
    }
    let truncated = total > selected.len();
    (selected, total, truncated)
}

fn truncate_chars(input: &str, max: usize) -> String {
    match input.char_indices().nth(max) {
        Some((idx, _)) => input[..idx].to_owned(),
        None => input.to_owned(),
    }
}

fn section_name(section: Section) -> &'static str {
    match section {
        Section::Sessions => "Sessions",
        Section::Remote => "Remote",
        Section::Project => "Project",
        Section::Tools => "Tools",
        Section::Git => "Git",
    }
}

fn route_name(route: crate::focus::Route) -> &'static str {
    use crate::focus::Route;
    match route {
        Route::Workspace => "Workspace",
        Route::EditorTool => "EditorTool",
        Route::TerminalSearch => "TerminalSearch",
        Route::Drawer => "Drawer",
        Route::Menu => "Menu",
        Route::Hub => "Hub",
        Route::Settings => "Settings",
        Route::Session => "Session",
        Route::Picker => "Picker",
        Route::Prompt => "Prompt",
        Route::Welcome => "Welcome",
        Route::Preview => "Preview",
    }
}

fn active_tab_index(tab_count: usize, active: usize) -> Option<usize> {
    (active < tab_count).then_some(active)
}

fn prompt_kind(mode: &Mode) -> &'static str {
    match mode {
        Mode::Hub => "Hub",
        Mode::Appearance => "Appearance",
        Mode::Keys => "Keys",
        Mode::Switch(_) => "Switch",
        Mode::Quick(_) => "Quick",
        Mode::SerialLog(_) => "SerialLog",
        Mode::AgentSearch(_) => "AgentSearch",
        Mode::Mkdir(_) => "Mkdir",
        Mode::NewRemoteEntry { .. } => "NewRemoteEntry",
        Mode::NewLocalEntry { .. } => "NewLocalEntry",
        Mode::Restore(_) => "Restore",
        Mode::Upload(..) => "Upload",
        Mode::DropUpload(_) => "DropUpload",
        Mode::Publish(_) => "Publish",
        Mode::Replace(_) => "Replace",
        Mode::Intel(_) => "Intel",
        Mode::Index(_) => "Index",
        Mode::DevTools => "DevTools",
        Mode::GitLink(_) => "GitLink",
        Mode::AddSftp => "AddSftp",
        Mode::DeleteProfile => "DeleteProfile",
        Mode::FilterProfiles => "FilterProfiles",
        Mode::Browse => "Browse",
        Mode::ConfirmFollow => "ConfirmFollow",
        Mode::RemoteDirectory { .. } => "RemoteDirectory",
        Mode::Connect(_) => "Connect",
        Mode::Sftp => "Sftp",
        Mode::Hex { .. } => "Hex",
        Mode::SerialTools(_) => "SerialTools",
        Mode::SerialBaud { .. } => "SerialBaud",
        Mode::Search => "Search",
        Mode::GitFilter(_) => "GitFilter",
        Mode::Paste(_) => "Paste",
        Mode::EnableFt(_) => "EnableFt",
        Mode::ConfirmFtProject(_) => "ConfirmFtProject",
        Mode::ReloadLocal(_) => "ReloadLocal",
        Mode::Discard(_) => "Discard",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabKind {
    Shell,
    Code,
    Graph,
}

impl TabKind {
    fn from_content(content: &Content) -> Self {
        match content {
            Content::Shell(_) => Self::Shell,
            Content::Code(_) => Self::Code,
            Content::Graph(_) => Self::Graph,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Code => "code",
            Self::Graph => "graph",
        }
    }
}

fn sanitize_path_label(raw: &str) -> &str {
    let trimmed = raw.trim();
    let looks_like_drive = {
        let bytes = trimmed.as_bytes();
        bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/')
    };
    let looks_like_unc = trimmed.starts_with(r"\\");
    let looks_like_unix_abs =
        trimmed.starts_with('/') && trimmed.len() > 1 && !trimmed.contains(" / ");
    if looks_like_drive || looks_like_unc || looks_like_unix_abs {
        if let Some(name) = Path::new(trimmed).file_name().and_then(|n| n.to_str())
            && !name.is_empty()
        {
            return name;
        }
        return trimmed
            .rsplit(['\\', '/'])
            .find(|part| !part.is_empty())
            .unwrap_or("<path>");
    }
    raw
}

fn sanitize_tab_name(raw: &str) -> String {
    let label = sanitize_path_label(raw);
    truncate_chars(&super::events::redact(label), MAX_TAB_NAME_CHARS)
}

fn redacted_status(status: &str) -> String {
    truncate_chars(&super::events::redact(status), MAX_STATUS_CHARS)
}

fn tab_snapshot(index: usize, tab: &Tab, active_index: usize) -> serde_json::Value {
    let (has_desk, is_serial) = match &tab.content {
        Content::Shell(sh) => (sh.desk.is_some(), sh.term.serial_log().is_some()),
        Content::Code(_) | Content::Graph(_) => (false, false),
    };
    serde_json::json!({
        "index": index,
        "name": sanitize_tab_name(&tab.name),
        "kind": TabKind::from_content(&tab.content).as_str(),
        "active": index == active_index,
        "dirty": tab.dirty(),
        "has_desk": has_desk,
        "is_serial": is_serial,
    })
}

impl Workspace {
    pub(crate) fn diag_state_snapshot(&self) -> serde_json::Value {
        let operation_active = self.jobs.operation.is_some();
        let operation_elapsed_ms = if operation_active {
            self.jobs
                .operation_started
                .map(|started| started.elapsed().as_millis() as u64)
        } else {
            None
        };
        let prompt_kind_value = self.prompt.as_ref().map(|p| prompt_kind(&p.mode));
        let tabs: Vec<serde_json::Value> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| tab_snapshot(index, tab, self.active))
            .collect();

        serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
            "tab_count": self.tabs.len(),
            "active": active_tab_index(self.tabs.len(), self.active),
            "has_split": self.split.is_some(),
            "maximized": self.layout.maximized,
            "grid": [self.grid.0, self.grid.1],
            "status": redacted_status(&self.status),
            "panels": {
                "sidebar_hidden": self.panels.sidebar_hidden,
                "sidebar_width": self.rail_width(),
                "section": section_name(self.panels.section),
                "right_tools": self.panels.right_tools,
                "shortcut_rail": self.panels.shortcut_rail,
                "right_panel_pref": self.prefs.right_panel,
            },
            "overlays": {
                "settings_open": self.appearance_open(),
                "dev_tools_open": self.dev_tools_open(),
                "hub_open": self.hub_open(),
                "picker_open": self.picker.is_some(),
                "welcome_open": self.welcome.is_some(),
                "term_search_open": self.interaction.term_search.open,
                "focus_route": route_name(self.focus_route()),
                "prompt_kind": prompt_kind_value,
            },
            "jobs": {
                "operation_active": operation_active,
                "operation_elapsed_ms": operation_elapsed_ms,
                "tool_change": self.jobs.tool_change,
                "saving_theme": self.jobs.saving_theme,
                "saving_options": self.jobs.saving_options,
                "saving_audio": self.jobs.saving_audio,
                "saving_settings": self.appearance.saving,
                "transfers_pending": self.jobs.transfers.pending(),
            },
            "tabs": tabs,
        })
    }

    pub(crate) fn diag_layout_snapshot(&self) -> serde_json::Value {
        let face = self.face(self.active);
        serde_json::json!({
            "origin": [f32::from(self.origin.x), f32::from(self.origin.y)],
            "grid": [self.grid.0, self.grid.1],
            "cell": [face.cell(), f32::from(face.height)],
            "has_split": self.split.is_some(),
            "sidebar_hidden": self.panels.sidebar_hidden,
            "sidebar_preferred": self.panels.rail.preferred,
            "right_expanded": self.right_expanded(),
            "footer_visible": !self.prefs.hide_status || !self.status.is_empty(),
            "minimap_hidden": self.minimap.hidden,
        })
    }

    pub(crate) fn diag_remote_list(&self, params: &Value) -> Result<Value, String> {
        let Some((sh, desk)) = self
            .desk_index()
            .and_then(|idx| self.tabs.get(idx))
            .and_then(|tab| match &tab.content {
                Content::Shell(sh) => sh.desk.as_deref().map(|desk| (sh.as_ref(), desk)),
                _ => None,
            })
        else {
            return Err("当前没有已打开的远程项目/目录".to_owned());
        };
        let exited = sh.term.exited();
        let connected = match sh.term.serial_state() {
            Some(state) => !exited && state != forge_terminal::SerialState::Disconnected,
            None => !exited,
        };
        let max_entries = parse_bounded_usize(
            params,
            "max_entries",
            DEFAULT_REMOTE_LIST_MAX,
            1,
            MAX_REMOTE_LIST_ENTRIES,
        )?;
        let filter = parse_optional_str(params, "filter")?;
        let dir = desk.folder.as_ref().map(|f| f.path.as_str()).unwrap_or("");
        let scope_root = desk.scope.as_ref().map(|s| s.root().to_owned());
        let (entries, total, truncated) = match desk.tree_rows() {
            Some(rows) => filter_and_truncate_entries(
                rows.iter().map(|row| {
                    let entry = row.entry();
                    RemoteListEntry {
                        name: entry.name.clone(),
                        path: row.path(),
                        is_dir: entry.is_dir,
                        size: entry.size,
                        expanded: row.expanded,
                    }
                }),
                filter,
                max_entries,
            ),
            None => (Vec::new(), 0, false),
        };
        let returned = entries.len();
        let mut out = serde_json::json!({
            "host": desk.host,
            "connected": connected,
            "exited": exited,
            "dir": dir,
            "scope_root": scope_root,
            "total": total,
            "returned": returned,
            "truncated": truncated,
            "entries": entries,
        });
        if let Some(hint) = crate::platform_atlas::describe_path(dir) {
            out["platform_hint"] = serde_json::json!({
                "platform": hint.platform,
                "badge": hint.badge,
                "summary": hint.summary,
            });
        }
        Ok(out)
    }

    pub(crate) fn diag_atlas_lookup(&self, params: &Value) -> Result<Value, String> {
        let query = parse_optional_str(params, "query")?.unwrap_or("");
        let limit = parse_bounded_usize(params, "limit", DEFAULT_ATLAS_LIMIT, 1, MAX_ATLAS_LIMIT)?;
        let matches = crate::platform_atlas::search_resources(query);
        let total = matches.len();
        let results: Vec<Value> = matches
            .into_iter()
            .take(limit)
            .map(|r| {
                serde_json::json!({
                    "id": r.id,
                    "category": r.category,
                    "title": r.title,
                    "keywords": r.keywords,
                    "mtk_paths": r.mtk_paths,
                    "rk_paths": r.rk_paths,
                    "aosp_paths": r.aosp_paths,
                    "config_keys": r.config_keys,
                    "search_hint": r.search_hint,
                    "notes": r.notes,
                })
            })
            .collect();
        Ok(serde_json::json!({
            "query": query,
            "safe_grep_prefix": crate::platform_atlas::SAFE_GREP_TEMPLATE,
            "total": total,
            "results": results,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Mode, Prompt, Section, TabKind, board, prompt_kind, sanitize_path_label, section_name,
        truncate_chars,
    };

    #[test]
    fn prompt_kind_redacts_values_and_reports_variant_names() {
        let secret = "super-secret-password-123";
        let appearance = Prompt {
            mode: Mode::Appearance,
            value: secret.to_owned(),
        };
        let hub = Prompt {
            mode: Mode::Hub,
            value: secret.to_owned(),
        };
        let paste = Prompt {
            mode: Mode::Paste(board::Paste {
                id: std::rc::Weak::new(),
                generation: Some(1),
                bracketed: false,
            }),
            value: secret.to_owned(),
        };
        let dev_tools = Prompt {
            mode: Mode::DevTools,
            value: secret.to_owned(),
        };
        let filter = Prompt {
            mode: Mode::FilterProfiles,
            value: secret.to_owned(),
        };
        let hex = Prompt {
            mode: Mode::Hex {
                owner: std::rc::Weak::new(),
                generation: Some(1),
                error: Some(secret.to_owned()),
            },
            value: secret.to_owned(),
        };
        let remote_dir = Prompt {
            mode: Mode::RemoteDirectory {
                host: "secret-host.internal".to_owned(),
                reported: true,
            },
            value: secret.to_owned(),
        };

        assert_eq!(prompt_kind(&appearance.mode), "Appearance");
        assert_eq!(prompt_kind(&hub.mode), "Hub");
        assert_eq!(prompt_kind(&paste.mode), "Paste");
        assert_eq!(prompt_kind(&dev_tools.mode), "DevTools");
        assert_eq!(prompt_kind(&filter.mode), "FilterProfiles");
        assert_eq!(prompt_kind(&hex.mode), "Hex");
        assert_eq!(prompt_kind(&remote_dir.mode), "RemoteDirectory");
        for mode_label in [
            prompt_kind(&appearance.mode),
            prompt_kind(&hub.mode),
            prompt_kind(&paste.mode),
            prompt_kind(&hex.mode),
            prompt_kind(&remote_dir.mode),
        ] {
            assert!(!mode_label.contains(secret));
            assert!(!mode_label.contains("secret-host.internal"));
        }
    }

    #[test]
    fn tab_kind_and_path_label_sanitization() {
        assert_eq!(TabKind::Shell.as_str(), "shell");
        assert_eq!(TabKind::Code.as_str(), "code");
        assert_eq!(TabKind::Graph.as_str(), "graph");

        assert_eq!(
            sanitize_path_label(r"C:\Users\alice\projects\ForgeTerm\main.rs"),
            "main.rs"
        );
        assert_eq!(sanitize_path_label("/home/alice/.ssh/config"), "config");
        assert_eq!(sanitize_path_label("PowerShell"), "PowerShell");
        assert_eq!(sanitize_path_label("dev / staging"), "dev / staging");
        assert_eq!(section_name(Section::Sessions), "Sessions");
        assert_eq!(section_name(Section::Remote), "Remote");
        assert_eq!(section_name(Section::Project), "Project");
        assert_eq!(section_name(Section::Tools), "Tools");
        assert_eq!(section_name(Section::Git), "Git");
    }

    #[test]
    fn truncate_chars_preserves_utf8_boundaries() {
        let text = "你好世界abcdef";
        assert_eq!(truncate_chars(text, 4), "你好世界");
        assert_eq!(truncate_chars(text, 100), text);
    }

    #[test]
    fn active_tab_and_route_names() {
        use super::{active_tab_index, route_name};
        use crate::focus::Route;

        assert_eq!(active_tab_index(0, 0), None);
        assert_eq!(active_tab_index(2, 1), Some(1));
        assert_eq!(route_name(Route::Workspace), "Workspace");
        assert_eq!(route_name(Route::TerminalSearch), "TerminalSearch");
        assert_eq!(route_name(Route::Hub), "Hub");
        assert_eq!(route_name(Route::Preview), "Preview");
    }

    #[test]
    fn remote_list_filter_and_truncation() {
        use super::{RemoteListEntry, filter_and_truncate_entries};

        let sample = vec![
            RemoteListEntry {
                name: "Audio".into(),
                path: "/alps/Audio".into(),
                is_dir: true,
                size: 0,
                expanded: true,
            },
            RemoteListEntry {
                name: "audio_policy.conf".into(),
                path: "/alps/Audio/audio_policy.conf".into(),
                is_dir: false,
                size: 128,
                expanded: false,
            },
            RemoteListEntry {
                name: "Makefile".into(),
                path: "/alps/Makefile".into(),
                is_dir: false,
                size: 64,
                expanded: false,
            },
            RemoteListEntry {
                name: "AUDIO_HAL.cpp".into(),
                path: "/alps/Audio/AUDIO_HAL.cpp".into(),
                is_dir: false,
                size: 512,
                expanded: false,
            },
        ];

        // No filter, no truncation
        let (rows, total, truncated) = filter_and_truncate_entries(sample.clone(), None, 10);
        assert_eq!(total, 4);
        assert_eq!(rows.len(), 4);
        assert!(!truncated);
        assert_eq!(rows[0]["expanded"], true);

        // Blank filter behaves like no filter and truncates to max_entries
        let (rows, total, truncated) = filter_and_truncate_entries(sample.clone(), Some("   "), 2);
        assert_eq!(total, 4);
        assert_eq!(rows.len(), 2);
        assert!(truncated);
        assert_eq!(rows[0]["name"], "Audio");
        assert_eq!(rows[1]["name"], "audio_policy.conf");

        // Case-insensitive substring filter + truncation
        let (rows, total, truncated) =
            filter_and_truncate_entries(sample.clone(), Some("  AuDiO "), 2);
        assert_eq!(total, 3);
        assert_eq!(rows.len(), 2);
        assert!(truncated);
        assert_eq!(rows[0]["name"], "Audio");
        assert_eq!(rows[1]["name"], "audio_policy.conf");

        // Unmatched filter
        let (rows, total, truncated) = filter_and_truncate_entries(sample, Some("nonexistent"), 10);
        assert_eq!(total, 0);
        assert!(rows.is_empty());
        assert!(!truncated);
    }

    #[test]
    fn param_parsers_validate_defaults_types_and_bounds() {
        use super::{parse_bounded_usize, parse_optional_str};
        use serde_json::json;

        assert_eq!(
            parse_bounded_usize(&json!({}), "max_entries", 200, 1, 500),
            Ok(200)
        );
        assert_eq!(
            parse_bounded_usize(&json!({"max_entries": null}), "max_entries", 200, 1, 500),
            Ok(200)
        );
        assert_eq!(
            parse_bounded_usize(&json!({"max_entries": 1}), "max_entries", 200, 1, 500),
            Ok(1)
        );
        assert_eq!(
            parse_bounded_usize(&json!({"max_entries": 500}), "max_entries", 200, 1, 500),
            Ok(500)
        );
        assert!(parse_bounded_usize(&json!({"max_entries": 0}), "max_entries", 200, 1, 500).is_err());
        assert!(
            parse_bounded_usize(&json!({"max_entries": 501}), "max_entries", 200, 1, 500).is_err()
        );
        assert!(
            parse_bounded_usize(&json!({"max_entries": "10"}), "max_entries", 200, 1, 500).is_err()
        );
        assert!(
            parse_bounded_usize(&json!({"max_entries": -1}), "max_entries", 200, 1, 500).is_err()
        );

        assert_eq!(parse_optional_str(&json!({}), "filter"), Ok(None));
        assert_eq!(
            parse_optional_str(&json!({"filter": null}), "filter"),
            Ok(None)
        );
        assert_eq!(
            parse_optional_str(&json!({"filter": "audio"}), "filter"),
            Ok(Some("audio"))
        );
        assert!(parse_optional_str(&json!({"filter": 42}), "filter").is_err());
    }
}
