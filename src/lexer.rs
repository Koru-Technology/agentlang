//! Tokens for Agentlang 0.2: an indentation-structured, Python-shaped surface.
//!
//! Blocks are opened by a line ending in `:` and delimited by indentation (Indent/Dedent tokens).
//! Newlines inside (), [] and {} are ignored, so long calls may span lines. `#` comments are
//! accepted and skipped (`agentlang fix` removes them: intent belongs in `why` lines). Familiar
//! operators (`&&`, `||`, `!`, `+=`, single-quoted text) are accepted and printed canonically.

use crate::diag::{Diag, Span};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    Float(f64),
    Text(String),
    /// f-string: literal parts and `{expr[:spec]}` parts (true = expression source)
    FStr(Vec<(bool, String)>),
    Sym(&'static str),
    Newline,
    Indent,
    Dedent,
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
}

pub const KEYWORDS: &[&str] = &[
    "module", "fn", "def", "pub", "type", "enum", "trait", "impl", "let", "var", "const", "mut", "if", "elif", "else",
    "match", "case", "for", "in", "while", "bound", "return", "effects", "requires", "ensures", "invariant", "example",
    "test", "property", "expect", "forall", "covers", "why", "and", "or", "not", "ignore", "allow", "todo", "debug",
    "fail", "result", "old", "true", "false", "lambda",
];

pub fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}

/// Longest first.
const SYMS: &[&str] = &[
    "..<", "..=", "->", "==", "!=", "<=", ">=", "++", "//", "**", "&&", "||", "+=", "-=", "*=", "/=", "(", ")", "[", "]", "{",
    "}", ",", ":", ".", "<", ">", "=", "+", "-", "*", "/", "%", "?", "!", "|",
];

fn foreign(span: Span, found: &str, msg: &str) -> Diag {
    Diag::error("E-FOREIGN-SYNTAX", span, msg.to_string()).found(found.to_string())
}

/// Lines (1-based) that carry a `#` comment, for the note that `agentlang fix` drops them.
pub fn comment_lines(src: &str) -> Vec<u32> {
    let mut out = vec![];
    for (i, line) in src.lines().enumerate() {
        let mut in_str: Option<char> = None;
        let mut esc = false;
        for c in line.chars() {
            if let Some(q) = in_str {
                if esc {
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == q {
                    in_str = None;
                }
                continue;
            }
            if c == '"' || c == '\'' {
                in_str = Some(c);
            } else if c == '#' {
                out.push(i as u32 + 1);
                break;
            }
        }
    }
    out
}

pub fn lex(src: &str) -> Result<Vec<Token>, Diag> {
    let chars: Vec<char> = src.chars().collect();
    let mut toks: Vec<Token> = Vec::new();
    let mut i = 0usize;
    let mut line = 1u32;
    let mut col = 1u32;
    let mut depth = 0i32; // bracket nesting
    let mut indents: Vec<u32> = vec![0];
    let mut at_line_start = true;
    while i < chars.len() {
        // ---- indentation at the start of a logical line
        if at_line_start && depth == 0 {
            let mut width = 0u32;
            let mut j = i;
            while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t') {
                width += if chars[j] == '\t' { 4 } else { 1 };
                j += 1;
            }
            // blank or comment-only line: no tokens at all
            if j >= chars.len() || chars[j] == '\n' || chars[j] == '\r' || chars[j] == '#' {
                while j < chars.len() && chars[j] != '\n' {
                    j += 1;
                }
                if j < chars.len() {
                    j += 1;
                }
                col = 1;
                line += 1;
                i = j;
                continue;
            }
            let span = Span::new(line, width + 1);
            let cur = *indents.last().unwrap();
            if width > cur {
                indents.push(width);
                toks.push(Token { tok: Tok::Indent, span });
            } else if width < cur {
                while width < *indents.last().unwrap() {
                    indents.pop();
                    toks.push(Token { tok: Tok::Dedent, span });
                }
                if width != *indents.last().unwrap() {
                    return Err(Diag::error("E-INDENT", span, "this line's indentation does not match any enclosing block").note("indent blocks by 4 spaces; a block ends where the indentation returns to an outer level"));
                }
            }
            col = width + 1;
            i = j;
            at_line_start = false;
            continue;
        }
        let c = chars[i];
        let span = Span::new(line, col);
        if c == '\n' {
            if depth == 0 {
                toks.push(Token { tok: Tok::Newline, span });
                at_line_start = true;
            }
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if c == ' ' || c == '\t' || c == '\r' {
            i += 1;
            col += 1;
            continue;
        }
        let next = chars.get(i + 1).copied().unwrap_or('\0');
        if c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
                col += 1;
            }
            continue;
        }
        if (c == '/' && next == '*') || (c == '-' && next == '-') {
            return Err(foreign(span, if c == '/' { "/*" } else { "--" }, "comments start with `#`; state intent in a `why \"...\"` line of the function"));
        }
        if c == 'f' && (next == '"' || next == '\'') && !(i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_')) {
            // f"...{expr}..." on one line
            let q = next;
            let mut j = i + 2;
            let mut parts: Vec<(bool, String)> = vec![];
            let mut lit = String::new();
            loop {
                if j >= chars.len() || chars[j] == '\n' {
                    return Err(Diag::error("E-SYNTAX", span, "unterminated f-string"));
                }
                let d = chars[j];
                if d == q {
                    break;
                }
                if d == '\\' {
                    let e = chars.get(j + 1).copied().unwrap_or('\0');
                    lit.push(match e {
                        'n' => '\n',
                        't' => '\t',
                        other => other,
                    });
                    j += 2;
                    continue;
                }
                if d == '{' && chars.get(j + 1) == Some(&'{') {
                    lit.push('{');
                    j += 2;
                    continue;
                }
                if d == '}' && chars.get(j + 1) == Some(&'}') {
                    lit.push('}');
                    j += 2;
                    continue;
                }
                if d == '{' {
                    if !lit.is_empty() {
                        parts.push((false, std::mem::take(&mut lit)));
                    }
                    let mut depth = 0;
                    let mut k = j + 1;
                    let mut inner = String::new();
                    let mut in_q: Option<char> = None;
                    while k < chars.len() && chars[k] != '\n' {
                        let ch = chars[k];
                        if let Some(qq) = in_q {
                            if ch == qq {
                                in_q = None;
                            }
                        } else if (ch == '"' || ch == '\'') && ch != q {
                            in_q = Some(ch);
                        } else if ch == '(' || ch == '[' || ch == '{' {
                            depth += 1;
                        } else if ch == ')' || ch == ']' || (ch == '}' && depth > 0) {
                            depth -= 1;
                        } else if ch == '}' {
                            break;
                        }
                        inner.push(ch);
                        k += 1;
                    }
                    if k >= chars.len() || chars[k] != '}' {
                        return Err(Diag::error("E-SYNTAX", span, "unterminated `{` in f-string"));
                    }
                    parts.push((true, inner));
                    j = k + 1;
                    continue;
                }
                lit.push(d);
                j += 1;
            }
            if !lit.is_empty() {
                parts.push((false, lit));
            }
            let len = j + 1 - i;
            toks.push(Token { tok: Tok::FStr(parts), span });
            i += len;
            col += len as u32;
            continue;
        }
        if c == '"' || c == '\'' {
            let q = c;
            if next == q && chars.get(i + 2) == Some(&q) {
                // triple-quoted text (docstrings): may span lines; whitespace is collapsed
                let mut j = i + 3;
                let mut raw = String::new();
                loop {
                    if j >= chars.len() {
                        return Err(Diag::error("E-SYNTAX", span, "unterminated triple-quoted text"));
                    }
                    if chars[j] == q && chars.get(j + 1) == Some(&q) && chars.get(j + 2) == Some(&q) {
                        break;
                    }
                    raw.push(chars[j]);
                    j += 1;
                }
                let nl = raw.matches('\n').count() as u32;
                let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                toks.push(Token { tok: Tok::Text(text), span });
                i = j + 3;
                if nl > 0 {
                    line += nl;
                    col = (raw.len() - raw.rfind('\n').unwrap()) as u32 + 3;
                } else {
                    col += (raw.chars().count() + 6) as u32;
                }
                continue;
            }
            let mut s = String::new();
            let mut j = i + 1;
            let mut ccol = col + 1;
            loop {
                if j >= chars.len() || chars[j] == '\n' {
                    return Err(Diag::error("E-SYNTAX", span, "unterminated text literal"));
                }
                let d = chars[j];
                if d == q {
                    break;
                }
                if d == '\\' {
                    let e = chars.get(j + 1).copied().unwrap_or('\0');
                    match e {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        '"' => s.push('"'),
                        '\'' => s.push('\''),
                        '\\' => s.push('\\'),
                        _ => {
                            return Err(Diag::error(
                                "E-SYNTAX",
                                Span::new(line, ccol),
                                format!("unknown escape `\\{}`; allowed escapes are \\n \\t \\\" \\' \\\\", e),
                            ))
                        }
                    }
                    j += 2;
                    ccol += 2;
                    continue;
                }
                s.push(d);
                j += 1;
                ccol += 1;
            }
            let len = j + 1 - i;
            toks.push(Token { tok: Tok::Text(s), span });
            i += len;
            col += len as u32;
            continue;
        }
        if c.is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '_') {
                j += 1;
            }
            let mut is_float = false;
            if j + 1 < chars.len() && chars[j] == '.' && chars[j + 1].is_ascii_digit() {
                is_float = true;
                j += 1;
                while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '_') {
                    j += 1;
                }
            }
            if j < chars.len() && chars[j].is_ascii_alphabetic() {
                let text: String = chars[i..=j].iter().collect();
                return Err(Diag::error(
                    "E-SYNTAX",
                    span,
                    format!("malformed number `{}`; integers are plain digits and floats always contain a dot (3.0); no exponents, suffixes or hex", text),
                ));
            }
            let text: String = chars[i..j].iter().filter(|c| **c != '_').collect();
            if is_float {
                let v: f64 = text.parse().map_err(|_| Diag::error("E-SYNTAX", span, "bad float"))?;
                toks.push(Token { tok: Tok::Float(v), span });
            } else {
                let v: i64 = text.parse().map_err(|_| Diag::error("E-SYNTAX", span, "integer literal does not fit in 64 bits"))?;
                toks.push(Token { tok: Tok::Int(v), span });
            }
            col += (j - i) as u32;
            i = j;
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let mut j = i;
            while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let text: String = chars[i..j].iter().collect();
            toks.push(Token { tok: Tok::Ident(text), span });
            col += (j - i) as u32;
            i = j;
            continue;
        }
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        for (op, msg) in [
            ("=>", "`=>` is not Agentlang; match arms are `case Pattern:`, closures are `fn(x: T) -> U: expr`"),
            ("::", "paths use `.`, e.g. std.list.len"),
        ] {
            if two == op {
                return Err(foreign(span, op, msg));
            }
        }
        if c == ';' {
            return Err(foreign(span, ";", "no semicolons: one statement per line"));
        }
        if (c == '&' && next != '&') || c == '^' || c == '~' || c == '@' || c == '$' || c == '`' || c == '\\' {
            return Err(foreign(span, &c.to_string(), &format!("`{}` is not a Agentlang operator", c)));
        }
        let rest: String = chars[i..(i + 3).min(chars.len())].iter().collect();
        let found = SYMS.iter().find(|s| rest.starts_with(**s)).copied();
        match found {
            Some(s) => {
                if s == "." && next == '.' {
                    return Err(Diag::error("E-SYNTAX", span, "ranges are written `a..<b` (exclusive) or `a..=b` (inclusive)").replace_fix("..<"));
                }
                match s {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => depth = (depth - 1).max(0),
                    _ => {}
                }
                toks.push(Token { tok: Tok::Sym(s), span });
                i += s.len();
                col += s.len() as u32;
            }
            None => {
                return Err(Diag::error("E-SYNTAX", span, format!("unexpected character `{}`", c)));
            }
        }
    }
    let end = Span::new(line, 1);
    if !matches!(toks.last().map(|t| &t.tok), Some(Tok::Newline) | None) {
        toks.push(Token { tok: Tok::Newline, span: end });
    }
    while indents.len() > 1 {
        indents.pop();
        toks.push(Token { tok: Tok::Dedent, span: end });
    }
    toks.push(Token { tok: Tok::Eof, span: Span::new(line + 1, 1) });
    Ok(toks)
}
