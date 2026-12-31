//! Standalone, zero-regex symbol declaration scanner for Java (`.java`) and Kotlin (`.kt`).
//!
//! Positions are 0-based `line` and 0-based UTF-16 code unit offset `col` (saturating at `u32::MAX`).

mod java_parser;
mod keywords;
mod kotlin_parser;
mod kotlin_skip;
mod lexer;
mod literals;
mod parser;
#[cfg(test)]
mod tests;

use parser::Parser;

/// Kind of symbol declaration detected in a Java or Kotlin source file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaSymbolKind {
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
    Object,
    Method,
    NativeMethod,
    Field,
}

/// A symbol declaration discovered by [`scan_symbols`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaSymbol {
    pub name: String,
    pub kind: JavaSymbolKind,
    /// 0-based line index.
    pub line: u32,
    /// 0-based UTF-16 code unit offset from the start of `line`.
    pub col: u32,
    /// Immediate enclosing type/object name, if any.
    pub container: Option<String>,
    /// `true` for Java `native` methods and Kotlin `external` functions/properties.
    pub is_native: bool,
}

/// Maximum number of symbols collected from a single source file.
pub const MAX_SYMBOLS: usize = 2048;

/// Scan Java or Kotlin source text for symbol declarations, capped at [`MAX_SYMBOLS`].
pub fn scan_symbols(source: &str, is_kotlin: bool) -> Vec<JavaSymbol> {
    let mut parser = Parser::new(source, is_kotlin);
    if is_kotlin {
        parser.parse_kotlin();
    } else {
        parser.parse_java();
    }
    parser.symbols
}

/// Find the best-matching declaration for `name`, preferring types over native methods,
/// native methods over regular methods, and methods over fields.
/// Ties break by earliest declaration in the file.
pub fn find_declaration(source: &str, name: &str, is_kotlin: bool) -> Option<JavaSymbol> {
    if name.is_empty() {
        return None;
    }
    let mut best: Option<(u8, JavaSymbol)> = None;
    for sym in scan_symbols(source, is_kotlin) {
        if sym.name != name {
            continue;
        }
        let prio = declaration_priority(sym.kind);
        if best.as_ref().is_none_or(|(best_prio, _)| prio > *best_prio) {
            best = Some((prio, sym));
            if prio == 3 {
                // Highest possible priority; earliest type declaration wins.
                break;
            }
        }
    }
    best.map(|(_, sym)| sym)
}

fn declaration_priority(kind: JavaSymbolKind) -> u8 {
    match kind {
        JavaSymbolKind::Class
        | JavaSymbolKind::Interface
        | JavaSymbolKind::Enum
        | JavaSymbolKind::Record
        | JavaSymbolKind::Annotation
        | JavaSymbolKind::Object => 3,
        JavaSymbolKind::NativeMethod => 2,
        JavaSymbolKind::Method => 1,
        JavaSymbolKind::Field => 0,
    }
}
