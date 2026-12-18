//! Color AST nodes only where they intersect the requested viewport. A single
//! node can span many lines, e.g. a raw string or a nested Rust block comment.
use crate::highlight::{COMMENT, FUNCTION, KEYWORD, NUMBER, STRING, TEXT, TYPE};
use tree_sitter::{Tree, TreeCursor};

fn color(cursor: &TreeCursor<'_>) -> Option<u32> {
    let node = cursor.node();
    Some(match node.kind() {
        "comment" | "line_comment" | "block_comment" | "doc_comment" => COMMENT,
        "string_literal" | "raw_string_literal" | "char_literal" | "string_value"
        | "color_value" => STRING,
        "integer_literal" | "float_literal" | "boolean_literal" | "integer_value"
        | "float_value" => NUMBER,
        "type_identifier" | "primitive_type" | "lifetime" | "tag_name" | "class_name"
        | "id_name" => TYPE,
        "property_name" | "attribute_name" | "field_identifier" | "function_name" => FUNCTION,
        "identifier" => match cursor.field_name() {
            Some("function" | "macro") => FUNCTION,
            Some("name")
                if node.parent().is_some_and(|p| {
                    matches!(p.kind(), "function_item" | "function_signature_item")
                }) =>
            {
                FUNCTION
            }
            _ => return None,
        },
        "as" | "async" | "await" | "break" | "const" | "continue" | "crate" | "default" | "dyn"
        | "else" | "enum" | "extern" | "fn" | "for" | "gen" | "if" | "impl" | "in" | "let"
        | "loop" | "macro_rules!" | "match" | "mod" | "move" | "mut" | "mutable_specifier"
        | "pub" | "raw" | "ref" | "return" | "self" | "static" | "struct" | "super" | "trait"
        | "type" | "union" | "unsafe" | "use" | "where" | "while" | "yield" | "@media"
        | "@import" | "@charset" | "@namespace" | "@supports" | "@keyframes" | "at_keyword"
        | "important" => KEYWORD,
        _ => return None,
    })
}

fn emit(runs: &mut Vec<(String, u32)>, text: &str, color: u32) {
    if text.is_empty() {
        return;
    }
    match runs.last_mut() {
        Some((s, c)) if *c == color => s.push_str(text),
        _ => runs.push((text.to_owned(), color)),
    }
}

pub(super) fn paint(tree: &Tree, start: usize, text: &str) -> Vec<(String, u32)> {
    let mut cursor = tree.walk();
    let mut runs = Vec::new();
    let end = start + text.len();
    let mut next = 0;
    // Iterative descent also handles extremely deep, incomplete input.
    'walk: loop {
        let node = cursor.node();
        if node.start_byte() >= end {
            break;
        }
        if node.end_byte() > start {
            if let Some(fg) = color(&cursor) {
                let first = node.start_byte().saturating_sub(start).max(next);
                let last = node.end_byte().min(end) - start;
                if last > first && text.is_char_boundary(first) && text.is_char_boundary(last) {
                    emit(&mut runs, &text[next..first], TEXT);
                    emit(&mut runs, &text[first..last], fg);
                    next = last;
                    if next == text.len() {
                        break;
                    }
                }
            } else if cursor.goto_first_child_for_byte(start).is_some() {
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    emit(&mut runs, &text[next..], TEXT);
    runs
}
