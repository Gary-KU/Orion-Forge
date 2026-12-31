//! Java declaration and member parsing for `Parser`.

use super::JavaSymbolKind;
use super::keywords::{is_control_or_skip_keyword, is_java_modifier, is_java_primitive_type};
use super::lexer::{Tok, TokKind};
use super::parser::{Parser, Scope};

impl<'a> Parser<'a> {
    pub(super) fn parse_java(&mut self) {
        while !self.at_cap() {
            let Some(tok) = self.lex.peek() else {
                break;
            };
            if tok.kind == TokKind::RBrace {
                self.lex.next_tok();
                self.scopes.pop();
                continue;
            }
            if tok.kind == TokKind::Semi {
                self.lex.next_tok();
                if let Some(scope) = self.scopes.last_mut() {
                    scope.in_enum_constants = false;
                }
                continue;
            }
            if self.scopes.last().is_some_and(|s| s.in_enum_constants) {
                self.skip_enum_constants();
                continue;
            }
            self.parse_java_declaration();
        }
    }

    fn parse_java_declaration(&mut self) {
        let mut has_native = false;
        // Consume leading modifiers and annotations.
        loop {
            let Some(tok) = self.lex.peek() else {
                return;
            };
            match tok.kind {
                TokKind::At => {
                    self.lex.next_tok();
                    if self
                        .lex
                        .peek()
                        .is_some_and(|t| t.kind == TokKind::Ident && self.lex.slice(t) == "interface")
                    {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Annotation);
                        return;
                    }
                    self.skip_annotation(false);
                }
                TokKind::Ident => {
                    let word = self.lex.slice(tok);
                    if word == "native" {
                        has_native = true;
                        self.lex.next_tok();
                    } else if word == "non" {
                        self.lex.next_tok();
                        if self.lex.peek().is_some_and(|t| t.kind == TokKind::Minus) {
                            self.lex.next_tok();
                            if self.lex.peek().is_some_and(|t| {
                                t.kind == TokKind::Ident && self.lex.slice(t) == "sealed"
                            }) {
                                self.lex.next_tok();
                                continue;
                            }
                        }
                        // Not `non-sealed`; treat as start of member header starting with `non`.
                        self.parse_java_member_after_first(Some(tok), has_native);
                        return;
                    } else if is_java_modifier(word) {
                        self.lex.next_tok();
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }

        let Some(tok) = self.lex.peek() else {
            return;
        };
        match tok.kind {
            TokKind::LBrace => {
                // Static or instance initializer block.
                self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
            }
            TokKind::RBrace | TokKind::Semi => {
                // Handled by outer loop.
            }
            TokKind::Ident => {
                match self.lex.slice(tok) {
                    "class" => {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Class);
                    }
                    "interface" => {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Interface);
                    }
                    "enum" => {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Enum);
                    }
                    "record" => {
                        self.lex.next_tok();
                        self.parse_java_type_decl(JavaSymbolKind::Record);
                    }
                    "package" | "import" => {
                        self.skip_until_semi_or_brace();
                    }
                    "module" => {
                        self.skip_java_module();
                    }
                    kw if is_control_or_skip_keyword(kw) => {
                        self.skip_java_statement();
                    }
                    _ => {
                        self.parse_java_member_after_first(None, has_native);
                    }
                }
            }
            TokKind::LAngle => {
                // Generic method or constructor: `<T extends Foo> T bar(...)`.
                self.skip_balanced(TokKind::LAngle, TokKind::RAngle);
                self.parse_java_member_after_first(None, has_native);
            }
            TokKind::LParen => {
                // e.g. `synchronized (lock) { ... }` or malformed paren block.
                self.skip_balanced(TokKind::LParen, TokKind::RParen);
                if self.lex.peek().is_some_and(|t| t.kind == TokKind::LBrace) {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                }
            }
            _ => {
                self.lex.next_tok();
            }
        }
    }

    fn parse_java_type_decl(&mut self, kind: JavaSymbolKind) {
        let Some(name_tok) = self.lex.next_tok() else {
            return;
        };
        if name_tok.kind != TokKind::Ident {
            return;
        }
        let name = self.lex.slice(name_tok).to_owned();
        if is_control_or_skip_keyword(&name) {
            return;
        }
        self.emit(name_tok, kind, false);

        // Skip type parameters, record header, extends/implements/permits until `{` or `;`.
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LBrace => {
                    self.lex.next_tok();
                    self.scopes.push(Scope {
                        name,
                        in_enum_constants: kind == JavaSymbolKind::Enum,
                    });
                    return;
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                TokKind::LAngle => {
                    self.skip_balanced(TokKind::LAngle, TokKind::RAngle);
                }
                TokKind::LParen => {
                    self.skip_balanced(TokKind::LParen, TokKind::RParen);
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn parse_java_member_after_first(&mut self, first: Option<Tok>, has_native: bool) {
        let mut last_ident: Option<Tok> = first;
        let mut ident_count: usize = usize::from(first.is_some());

        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Ident => {
                    self.lex.next_tok();
                    last_ident = Some(tok);
                    ident_count += 1;
                }
                TokKind::LAngle => {
                    self.skip_balanced(TokKind::LAngle, TokKind::RAngle);
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                TokKind::Dot | TokKind::Question | TokKind::Other => {
                    self.lex.next_tok();
                }
                TokKind::LParen => {
                    // Method or constructor declaration.
                    if let Some(name_tok) = last_ident {
                        let name = self.lex.slice(name_tok);
                        if !is_control_or_skip_keyword(name) && !is_java_primitive_type(name) {
                            let kind = if has_native {
                                JavaSymbolKind::NativeMethod
                            } else {
                                JavaSymbolKind::Method
                            };
                            self.emit(name_tok, kind, has_native);
                        }
                    }
                    self.skip_balanced(TokKind::LParen, TokKind::RParen);
                    self.skip_java_method_tail();
                    return;
                }
                TokKind::Eq | TokKind::Semi | TokKind::Comma => {
                    // Field declaration (requires at least a type and a name).
                    if ident_count >= 2
                        && let Some(name_tok) = last_ident
                    {
                        let name = self.lex.slice(name_tok);
                        if !is_control_or_skip_keyword(name) && !is_java_primitive_type(name) {
                            self.emit(name_tok, JavaSymbolKind::Field, has_native);
                        }
                    }
                    self.skip_java_field_rest(has_native);
                    return;
                }
                TokKind::LBrace => {
                    // Compact record constructor (`public Point { ... }`) or malformed block.
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_method_tail(&mut self) {
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                TokKind::LParen => {
                    self.skip_balanced(TokKind::LParen, TokKind::RParen);
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                TokKind::LAngle => {
                    self.skip_balanced(TokKind::LAngle, TokKind::RAngle);
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_field_rest(&mut self, has_native: bool) {
        loop {
            let Some(tok) = self.lex.peek() else {
                return;
            };
            match tok.kind {
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                TokKind::Eq => {
                    self.lex.next_tok();
                    self.skip_java_expr_until_comma_or_semi();
                }
                TokKind::Comma => {
                    self.lex.next_tok();
                    // Additional declarator in the same field declaration: `int a = 1, b = 2;`
                    if let Some(next) = self.lex.peek()
                        && next.kind == TokKind::Ident
                    {
                        self.lex.next_tok();
                        let name = self.lex.slice(next);
                        if !is_control_or_skip_keyword(name) && !is_java_primitive_type(name) {
                            self.emit(next, JavaSymbolKind::Field, has_native);
                        }
                    }
                    while self.lex.peek().is_some_and(|t| t.kind == TokKind::LBracket) {
                        self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                    }
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_expr_until_comma_or_semi(&mut self) {
        let mut paren_depth: usize = 0;
        let mut bracket_depth: usize = 0;
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LParen => {
                    paren_depth += 1;
                    self.lex.next_tok();
                }
                TokKind::RParen => {
                    paren_depth = paren_depth.saturating_sub(1);
                    self.lex.next_tok();
                }
                TokKind::LBracket => {
                    bracket_depth += 1;
                    self.lex.next_tok();
                }
                TokKind::RBracket => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                    self.lex.next_tok();
                }
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                }
                TokKind::Comma | TokKind::Semi if paren_depth == 0 && bracket_depth == 0 => {
                    return;
                }
                TokKind::RBrace if paren_depth == 0 && bracket_depth == 0 => {
                    return;
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_module(&mut self) {
        self.lex.next_tok();
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_java_statement(&mut self) {
        self.lex.next_tok();
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                TokKind::LParen => {
                    self.skip_balanced(TokKind::LParen, TokKind::RParen);
                }
                TokKind::LBracket => {
                    self.skip_balanced(TokKind::LBracket, TokKind::RBracket);
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }

    fn skip_until_semi_or_brace(&mut self) {
        while let Some(tok) = self.lex.peek() {
            match tok.kind {
                TokKind::Semi => {
                    self.lex.next_tok();
                    return;
                }
                TokKind::LBrace => {
                    self.skip_balanced(TokKind::LBrace, TokKind::RBrace);
                    return;
                }
                TokKind::RBrace => {
                    return;
                }
                _ => {
                    self.lex.next_tok();
                }
            }
        }
    }
}
