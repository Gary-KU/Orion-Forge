//! Preferences snapshot for the local diagnostics channel (memory vs disk).
use super::*;
use appearance::{Choice, Face, Options, SelectionColors, Typography};
use serde_json::json;

fn face_json(face: &Face) -> Value {
    let Face {
        family,
        custom,
        size,
        height,
    } = *face;
    json!({
        "family": family,
        "custom": custom,
        "name": face.name(),
        "size": size,
        "height": height,
    })
}

fn selection_json(selection: &SelectionColors) -> Value {
    let SelectionColors { bg, fg } = *selection;
    json!({
        "bg": bg,
        "fg": fg,
    })
}

pub(super) fn options_json(o: &Options) -> Value {
    let Options {
        hide_numbers,
        hide_status,
        reduce_motion,
        rich_motion,
        glass,
        dense,
        hide_figure,
        ft_tab,
        ty:
            Typography {
                auto_indent,
                tab_width,
                spaces,
                numbers,
                terminal,
                editor,
            },
        wrap,
        restore,
        auto_copy,
        right_paste,
        cursor,
        history,
        shell,
        crlf,
        selection,
        terminal_numbers,
        terminal_timestamps,
        minimap,
        code_folding,
        indent_guides,
        rainbow_brackets,
        auto_reveal,
        platform_hints,
        weather_feedback,
        fast_save,
        hide_sidebar,
        sidebar_width,
        right_panel,
    } = *o;

    json!({
        "hide_numbers": hide_numbers,
        "hide_status": hide_status,
        "reduce_motion": reduce_motion,
        "rich_motion": rich_motion,
        "glass": glass,
        "dense": dense,
        "hide_figure": hide_figure,
        "ft_tab": ft_tab,
        "ty": {
            "auto_indent": auto_indent,
            "tab_width": tab_width,
            "spaces": spaces,
            "numbers": numbers,
            "terminal": face_json(&terminal),
            "editor": face_json(&editor),
        },
        "wrap": wrap,
        "restore": restore,
        "auto_copy": auto_copy,
        "right_paste": right_paste,
        "cursor": cursor,
        "history": history,
        "shell": shell,
        "crlf": crlf,
        "selection": selection_json(&selection),
        "terminal_numbers": terminal_numbers,
        "terminal_timestamps": terminal_timestamps,
        "minimap": minimap,
        "code_folding": code_folding,
        "indent_guides": indent_guides,
        "rainbow_brackets": rainbow_brackets,
        "auto_reveal": auto_reveal,
        "platform_hints": platform_hints,
        "weather_feedback": weather_feedback,
        "fast_save": fast_save,
        "hide_sidebar": hide_sidebar,
        "sidebar_width": sidebar_width,
        "right_panel": right_panel,
    })
}

fn options_diffs(memory: &Options, disk: &Options) -> Vec<&'static str> {
    let mut diffs = Vec::new();
    macro_rules! cmp_field {
        ($field:ident) => {
            if memory.$field != disk.$field {
                diffs.push(stringify!($field));
            }
        };
        ($field:ident . $sub:ident) => {
            if memory.$field.$sub != disk.$field.$sub {
                diffs.push(concat!(stringify!($field), ".", stringify!($sub)));
            }
        };
    }

    cmp_field!(hide_numbers);
    cmp_field!(hide_status);
    cmp_field!(reduce_motion);
    cmp_field!(rich_motion);
    cmp_field!(glass);
    cmp_field!(dense);
    cmp_field!(hide_figure);
    cmp_field!(ft_tab);
    cmp_field!(ty.auto_indent);
    cmp_field!(ty.tab_width);
    cmp_field!(ty.spaces);
    cmp_field!(ty.numbers);
    cmp_field!(ty.terminal);
    cmp_field!(ty.editor);
    cmp_field!(wrap);
    cmp_field!(restore);
    cmp_field!(auto_copy);
    cmp_field!(right_paste);
    cmp_field!(cursor);
    cmp_field!(history);
    cmp_field!(shell);
    cmp_field!(crlf);
    cmp_field!(selection.bg);
    cmp_field!(selection.fg);
    cmp_field!(terminal_numbers);
    cmp_field!(terminal_timestamps);
    cmp_field!(minimap);
    cmp_field!(code_folding);
    cmp_field!(indent_guides);
    cmp_field!(rainbow_brackets);
    cmp_field!(auto_reveal);
    cmp_field!(weather_feedback);
    cmp_field!(fast_save);
    cmp_field!(hide_sidebar);
    cmp_field!(sidebar_width);
    cmp_field!(right_panel);
    diffs
}

impl Workspace {
    pub(crate) fn diag_prefs_snapshot(&self) -> Value {
        let (disk_read_now, memory_vs_disk_diffs) = match Options::read() {
            Ok(disk) => (
                json!({ "ok": options_json(&disk) }),
                json!(options_diffs(&self.prefs, &disk)),
            ),
            Err(err) => (json!({ "err": err }), Value::Null),
        };

        let mut cached_face_diffs = Vec::new();
        if self.prefs.ty.terminal != self.appearance.saved_face(false) {
            cached_face_diffs.push("ty.terminal");
        }
        if self.prefs.ty.editor != self.appearance.saved_face(true) {
            cached_face_diffs.push("ty.editor");
        }

        let audio = self.audio.current_prefs();
        json!({
            "theme": self.theme.name(),
            "memory": options_json(&self.prefs),
            "disk_read_now": disk_read_now,
            "memory_vs_disk_diffs": memory_vs_disk_diffs,
            "cached_face_diffs": cached_face_diffs,
            "writers": {
                "appearance_saving": self.appearance.saving,
                "saving_theme": self.jobs.saving_theme,
                "saving_options": self.jobs.saving_options,
                "queued_options": self.jobs.queued_options,
                "saving_audio": self.jobs.saving_audio,
                "queued_audio": self.jobs.queued_audio,
            },
            "config_file": {
                "controls_theme": self.config_file.controls_theme(),
                "manages_terminal_numbers": self.config_file.manages(Choice::TerminalNumbers),
                "manages_terminal_timestamps": self.config_file.manages(Choice::TerminalTimestamps),
                "manages_editor_numbers": self.config_file.manages(Choice::Numbers),
                "manages_minimap": self.config_file.manages(Choice::Minimap),
                "manages_folding": self.config_file.manages(Choice::CodeFolding),
                "manages_indent_guides": self.config_file.manages(Choice::IndentGuides),
                "manages_rainbow_brackets": self.config_file.manages(Choice::RainbowBrackets),
                "manages_glass": self.config_file.manages(Choice::Glass),
                "manages_weather_feedback": self.config_file.manages(Choice::WeatherFeedback),
            },
            "audio": {
                "muted": audio.muted,
                "master": audio.master,
                "success": audio.success,
                "failure": audio.failure,
                "focus_active": self.audio.focus_active(),
            },
            "diag": {
                "enabled": self.diag.enabled,
                "allow_control": self.diag.allow_control,
                "forced_by_cli": self.diag.forced_by_cli,
                "endpoint": self.diag.endpoint,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Options, options_diffs, options_json};

    #[test]
    fn options_diffs_reports_only_changed_fields() {
        let a = Options::default();
        assert!(options_diffs(&a, &a).is_empty());

        let mut b = a;
        b.glass = !a.glass;
        b.terminal_timestamps = !a.terminal_timestamps;
        b.ty.tab_width = 2;
        b.ty.terminal.size = 16;
        b.selection.bg = Some(0xC98E52);
        b.sidebar_width = a.sidebar_width + 20;
        b.right_panel = 2;

        assert_eq!(
            options_diffs(&a, &b),
            vec![
                "glass",
                "ty.tab_width",
                "ty.terminal",
                "selection.bg",
                "terminal_timestamps",
                "sidebar_width",
                "right_panel",
            ]
        );

        let serialized = options_json(&b);
        assert_eq!(serialized["glass"].as_bool(), Some(b.glass));
        assert_eq!(serialized["ty"]["tab_width"].as_u64(), Some(2));
        assert_eq!(serialized["ty"]["terminal"]["size"].as_u64(), Some(16));
        assert_eq!(serialized["selection"]["bg"].as_u64(), Some(0xC98E52));
        assert_eq!(serialized["right_panel"].as_u64(), Some(2));
    }
}
