use crate::{Document, indent_for_path, tab_advance};
use std::path::Path;

fn doc(text: &str) -> Document {
    Document::from_remote(text).unwrap()
}

#[test]
fn reverse_selection_survives_undo_and_crlf_paste() {
    let mut d = doc("\u{feff}a中🙂\r\nb!\n");
    d.set_cursor(1, 1);
    d.extend_cursor(0, 1);
    assert_eq!(d.selection(), Some(((0, 1), (1, 1))));
    assert_eq!(d.selected_text().as_deref(), Some("中🙂\r\nb"));
    let old = d.stamp();
    assert!(!d.complete(old, 1, "bad"));
    d.insert("新\n🦀");
    assert_eq!(d.export_text().unwrap(), "\u{feff}a新\r\n🦀!\n");
    assert!(d.selection().is_none());
    assert_eq!(d.cursor(), (1, 1));
    d.undo();
    assert_eq!(d.stamp(), old);
    assert_eq!(d.selected_text().as_deref(), Some("中🙂\r\nb"));
    d.redo();
    assert!(d.selection().is_none());
    d.undo();
    d.backspace();
    assert_eq!(d.export_text().unwrap(), "\u{feff}a!\n");
    d.undo();
    d.delete();
    assert_eq!(d.export_text().unwrap(), "\u{feff}a!\n");
}

#[test]
fn identical_paste_collapses_selection_without_losing_redo() {
    let mut d = doc("a中\r\nb");
    d.set_cursor(1, 1);
    d.extend_cursor(0, 1);
    d.insert("x");
    d.undo();
    d.insert("中\nb");
    assert_eq!(d.cursor(), (1, 1));
    assert!(d.selection().is_none());
    assert!(!d.dirty());
    d.redo();
    assert_eq!(d.export_text().unwrap(), "ax");
}

#[test]
fn shift_motion_retains_anchor_and_preferred_column() {
    let mut d = doc("abcd\r\nx\n1234");
    d.set_cursor(0, 3);
    d.extend_by(0, 1);
    d.extend_by(0, 1);
    assert_eq!(d.selection(), Some(((0, 3), (2, 3))));
    d.move_by(-1, 0);
    assert_eq!(d.cursor(), (0, 3));
    assert!(d.selection().is_none());
    d.extend_by(1, 0);
    d.extend_by(1, 0);
    assert_eq!(d.selected_text().as_deref(), Some("d\r\n"));
    d.move_by(1, 0);
    assert_eq!(d.cursor(), (1, 0));
    d.extend_cursor(0, 0);
    d.extend_cursor(2, 0);
    assert_eq!(d.selected_text().as_deref(), Some("x\n"));
    assert!(!d.dirty());
}

#[test]
fn word_line_and_all_clamp_to_scalar_boundaries() {
    let mut d = doc("中_test2  🙂\r\nlast");
    d.select_word(0, 3);
    assert_eq!(d.selected_text().as_deref(), Some("中_test2"));
    d.select_word(0, 8);
    assert_eq!(d.selected_text().as_deref(), Some("  "));
    d.select_word(0, 100);
    assert_eq!(d.selected_text().as_deref(), Some("🙂"));
    d.select_line(0);
    assert_eq!(d.selected_text().as_deref(), Some("中_test2  🙂\r\n"));
    d.select_line(usize::MAX);
    assert_eq!(d.selected_text().as_deref(), Some("last"));
    d.select_all();
    d.delete();
    assert_eq!(d.cursor(), (0, 0));
    d.select_word(0, 0);
    assert!(d.selection().is_none());
    assert_eq!(d.byte_len(), 0);
}

#[test]
fn indent_preserves_direction_excludes_trailing_line_and_undoes_once() {
    let mut d = doc("α\r\nb\nc");
    d.set_cursor(2, 0);
    d.extend_cursor(0, 0);
    d.indent(false, 2, true);
    assert_eq!(d.export_text().unwrap(), "  α\r\n  b\nc");
    assert_eq!(d.selected_text().as_deref(), Some("  α\r\n  b\n"));
    assert_eq!(d.cursor(), (0, 0));
    d.indent(true, 2, true);
    assert_eq!(d.export_text().unwrap(), "α\r\nb\nc");
    d.undo();
    d.undo();
    assert!(!d.dirty());
    d.select_all();
    d.indent(false, 8, false);
    assert_eq!(d.export_text().unwrap(), "\tα\r\n\tb\n\tc");
    d.indent(true, 8, false);
    assert_eq!(d.export_text().unwrap(), "α\r\nb\nc");
}

#[test]
fn tab_stops_and_newline_copy_only_the_leading_indent() {
    let mut d = doc("\t中\r\n");
    d.set_cursor(0, 2);
    d.indent(false, 4, true);
    assert_eq!(d.line(0), "\t中  ");
    d.newline();
    assert_eq!(d.export_text().unwrap(), "\t中  \r\n\t\r\n");
    d.undo();
    d.indent(true, 4, true);
    assert_eq!(d.line(0), "中  ");
    d.set_cursor(1, 0);
    d.indent(false, 8, true);
    assert_eq!(d.line(1), "        ");
}

#[test]
fn tab_stops_follow_visual_cells_without_moving_past_the_suffix() {
    for (prefix, width, spaces) in [
        ("A\t中e\u{301}", 4, 1),
        ("e\u{301}", 4, 3),
        ("汉字", 4, 4),
        ("🙂\t中", 8, 6),
        ("中a", 2, 1),
    ] {
        let mut d = doc(&format!("xyz\r\n{prefix}!"));
        let col = prefix.chars().count();
        d.set_cursor(1, col);
        d.indent(false, width, true);
        assert_eq!(d.line(1), format!("{prefix}{}!", " ".repeat(spaces)));
        assert_eq!(d.cursor(), (1, col + spaces));
        d.undo();
        assert_eq!(d.cursor(), (1, col));
        d.indent(false, width, false);
        assert_eq!(d.line(1), format!("{prefix}\t!"));
    }
    assert_eq!(tab_advance(8, 8), 8);
    assert_eq!(tab_advance(6, 0), 2);
    assert_eq!(tab_advance(usize::MAX, 8), 1);
}

#[test]
fn linux_indentation_and_comments_respect_real_file_names() {
    for (path, marker) in [
        ("drivers/clk/clk-rk3568.c", "//"),
        ("include/linux/gpio.h", "//"),
        ("板卡/rk3566.dts", "//"),
        ("rk356x.dtsi", "//"),
        ("drivers/Makefile", "#"),
        ("arch/arm64/Kconfig", "#"),
    ] {
        let path = Path::new(path);
        assert_eq!(indent_for_path(path), Some((8, false)));
        let mut d = doc("\tfoo\r\n \n\t  bar\nbaz");
        d.set_cursor(3, 0);
        d.extend_cursor(0, 0);
        d.toggle_comment_for_path(path);
        assert_eq!(
            d.export_text().unwrap(),
            format!("\t{marker} foo\r\n \n\t  {marker} bar\nbaz")
        );
        assert_eq!(d.cursor(), (0, 0));
        d.toggle_comment_for_path(path);
        assert_eq!(d.export_text().unwrap(), "\tfoo\r\n \n\t  bar\nbaz");
        d.undo();
        assert_eq!(d.line(0), format!("\t{marker} foo"));
        d.undo();
        assert!(!d.dirty());
    }
    for (name, width) in [
        ("build.py", 4),
        ("Cargo.toml", 4),
        ("dt.yaml", 2),
        ("ci.yml", 2),
        ("schema.JSON", 2),
    ] {
        assert_eq!(indent_for_path(Path::new(name)), Some((width, true)));
    }
    for name in [
        "Makefile.bak",
        "Kconfig.old",
        "README",
        "script.rs",
        "main.c.orig",
    ] {
        assert_eq!(indent_for_path(Path::new(name)), None);
    }
    let mut json = doc("{}");
    json.toggle_comment_for_path(Path::new("schema.json"));
    assert!(!json.dirty());
}

#[test]
fn newline_over_reverse_selection_inherits_only_the_start_line_indent() {
    let mut d = doc("\t  echo old\r\n\tend\n");
    d.set_cursor(1, 1);
    d.extend_cursor(0, 7);
    d.newline();
    assert_eq!(d.export_text().unwrap(), "\t  echo\r\n\t  end\n");
    assert_eq!(d.cursor(), (1, 3));
    d.undo();
    assert_eq!(d.selected_text().as_deref(), Some(" old\r\n\t"));
    assert_eq!(d.cursor(), (0, 7));
    d.redo();
    assert_eq!(d.cursor(), (1, 3));
}

#[test]
fn comment_round_trip_preserves_whitespace_and_mixed_endings() {
    for (ext, expected) in [
        ("c", "  // 中"),
        ("PY", "  # 中"),
        ("css", "  /* 中 */"),
        ("md", "  <!-- 中 -->"),
    ] {
        let mut d = doc("  中\r\n\n\tx  ");
        d.select_all();
        d.toggle_comment(ext);
        assert_eq!(d.line(0), expected);
        assert_eq!(d.line(1), "");
        d.toggle_comment(ext);
        assert_eq!(d.export_text().unwrap(), "  中\r\n\n\tx  ");
        d.undo();
        d.undo();
        assert!(!d.dirty());
    }
}

#[test]
fn position_is_one_based_and_invalid_input_preserves_the_selection() {
    let mut d = doc("x\r\n中文🙂");
    assert!(d.goto_position(" 2:3 "));
    assert_eq!(d.cursor(), (1, 2));
    assert!(d.goto_position("2:100"));
    assert_eq!(d.cursor(), (1, 3));
    assert!(d.goto_position("1"));
    assert_eq!(d.cursor(), (0, 0));
    d.select_all();
    let selected = d.selection();
    for bad in [
        "0",
        "2:0",
        "1:1:5",
        "3",
        "1:",
        "-1",
        "99999999999999999999999999",
    ] {
        assert!(!d.goto_position(bad));
        assert_eq!(d.selection(), selected);
    }
}

#[test]
fn search_wraps_both_ways_with_overlaps_and_unicode_case() {
    let mut d = doc("AaA\r\nÉ🙂é");
    assert!(d.search("aa", false, false));
    assert_eq!(d.selected_text().as_deref(), Some("Aa"));
    assert!(d.search("aa", true, false));
    assert_eq!(d.selected_text().as_deref(), Some("aA"));
    assert!(d.search("aa", false, false));
    assert_eq!(d.selected_text().as_deref(), Some("Aa"));
    assert!(!d.search("aa", false, true));
    assert!(d.search("é", false, false));
    assert_eq!(d.selected_text().as_deref(), Some("É"));
    assert!(d.search("é", false, true));
    assert_eq!(d.selected_text().as_deref(), Some("é"));
    assert!(!d.dirty());
}

#[test]
fn changed_query_can_match_at_the_start_of_the_old_selection() {
    let mut d = doc("rk3566\r\nrk3568");
    assert!(d.search("rk3566", false, true));
    assert!(d.search("rk35", false, true));
    assert_eq!(d.selection(), Some(((0, 0), (0, 4))));
    assert!(d.search("rk35", false, true));
    assert_eq!(d.selection(), Some(((1, 0), (1, 4))));
    assert!(d.search("rk35", true, true));
    assert_eq!(d.replace_query("rk35", "RK35", false, true), Ok(1));
    assert_eq!(d.export_text().unwrap(), "RK3566\r\nrk3568");
    d.undo();
    assert_eq!(d.selection(), Some(((0, 0), (0, 4))));
    d.redo();
    assert_eq!(d.cursor(), (0, 4));
}

#[test]
fn replace_current_and_all_are_atomic_and_do_not_revisit_insertions() {
    let mut d = doc("aaAa\r\nAA\n🙂");
    d.set_cursor(0, 2);
    assert!(d.search("aa", false, false));
    assert_eq!(d.replace_query("aa", "Z", false, false), Ok(1));
    assert_eq!(d.line(0), "aaZ");
    d.undo();
    assert_eq!(d.selected_text().as_deref(), Some("Aa"));
    assert_eq!(d.replace_query("aa", "aaa", true, false), Ok(3));
    assert_eq!(d.export_text().unwrap(), "aaaaaa\r\naaa\n🙂");
    d.undo();
    assert!(!d.dirty());
    assert_eq!(d.replace_query("absent", "!", true, true), Ok(0));
    assert!(d.replace_query("", "!", true, true).is_err());
    assert!(!d.dirty());
}

#[test]
fn matching_across_rope_chunks_and_crlf_never_leaves_half_a_break() {
    let prefix = "中".repeat(4095);
    let mut d = doc(&format!("{prefix}a\r\nb\nc"));
    assert!(d.search("a\nb", false, true));
    assert_eq!(d.selected_text().as_deref(), Some("a\r\nb"));
    assert_eq!(d.replace_query("\n", "", true, true), Ok(2));
    assert_eq!(d.export_text().unwrap(), format!("{prefix}abc"));
    d.undo();
    assert_eq!(d.replace_query("a\nb", "z\nk", false, true), Ok(1));
    assert_eq!(d.export_text().unwrap(), format!("{prefix}z\r\nk\nc"));
}

#[test]
fn replace_limit_is_checked_before_modifying_a_remote_document() {
    let mut d = doc("\u{feff}aa");
    let replacement = "b".repeat(512 * 1024);
    assert!(d.replace_query("a", &replacement, true, true).is_err());
    assert!(!d.dirty());
    assert_eq!(d.export_text().unwrap(), "\u{feff}aa");
}

#[test]
fn paged_selection_is_copyable_but_every_edit_is_blocked() {
    let mut d = Document::from_text("a\r\nb", None, Some((0, 1)));
    d.select_all();
    d.insert("x");
    d.backspace();
    d.delete();
    d.newline();
    d.indent(false, 4, true);
    d.toggle_comment("rs");
    assert!(d.replace_query("a", "x", true, true).is_err());
    assert_eq!(d.selected_text().as_deref(), Some("a\r\nb"));
    assert!(!d.dirty());
}
