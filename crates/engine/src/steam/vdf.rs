//! Valve KeyValues (VDF/ACF) lexer, bounded recursive-descent parser, byte-span scanner, and
//! two-escape string codec (`#436`, `#390`).
//!
//! # Architectural Role
//! Steam uses Valve's text KeyValues grammar across `libraryfolders.vdf`, `appmanifest_*.acf`, and
//! per-user `localconfig.vdf` files. Centralizing VDF parsing and byte-span scanning in one module
//! gives [`super::library`] a clean AST reader while giving [`super::localconfig`] exact byte
//! offsets (`SpanToken`) so launch-option edits splice only the target field in place without
//! re-serializing comments, tabs, CRLF line endings, or Windows paths elsewhere in the file.

use std::ops::Range;

/// AST node in a parsed Valve KeyValues (VDF/ACF) document: either a leaf string or an ordered
/// nested `{ ... }` block of key/value pairs.
#[derive(Debug, PartialEq)]
pub(crate) enum Value {
    /// Unescaped string literal from `"key" "value"`.
    Text(String),
    /// Nested list of `(key, Value)` pairs inside `{ ... }`.
    Block(Vec<Pair>),
}

/// Single `(key, Value)` entry inside a VDF block; stored as a `Vec<Pair>` rather than a map so
/// duplicate keys preserve Steam's first-match precedence and original order.
pub(crate) type Pair = (String, Value);

/// Lexical token produced by [`tokenize`] while scanning a VDF/ACF document.
enum Token {
    /// Quoted string token with `\\` and `\"` escapes resolved.
    Text(String),
    /// Opening brace `{` starting a nested [`Value::Block`].
    Open,
    /// Closing brace `}` ending a nested [`Value::Block`].
    Close,
}

/// Byte-spanned VDF token tracking both unescaped string text and exact source byte offsets for
/// in-place `localconfig.vdf` splicing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SpanToken {
    /// Quoted string carrying its decoded value and the `start..end` byte range *inside* (excluding)
    /// the surrounding double quotes.
    Text(String, Range<usize>),
    /// `{` block-open delimiter at the given byte offset.
    Open(usize),
    /// `}` block-close delimiter at the given byte offset.
    Close(usize),
}

/// Recursion guard capping nested `{ ... }` block depth (`64` levels) so crafted or corrupted VDF
/// files return `None` cleanly instead of exhausting the call stack.
pub(crate) const MAX_DEPTH: usize = 64;

/// Looks up the first [`Value::Text`] entry under `key` in `pairs`, matching `key`
/// case-insensitively (`eq_ignore_ascii_case`, matching Valve's KeyValues lookup rules).
pub(crate) fn field<'a>(pairs: &'a [Pair], key: &str) -> Option<&'a str> {
    pairs.iter().find_map(|(k, value)| match value {
        Value::Text(text) if k.eq_ignore_ascii_case(key) => Some(text.as_str()),
        _ => None,
    })
}

/// Looks up the first [`Value::Block`] slice under `key` in `pairs`, matching `key`
/// case-insensitively (`eq_ignore_ascii_case`, e.g. `"libraryfolders"` vs `"LibraryFolders"`).
pub(crate) fn block<'a>(pairs: &'a [Pair], key: &str) -> Option<&'a [Pair]> {
    pairs.iter().find_map(|(k, value)| match value {
        Value::Block(pairs) if k.eq_ignore_ascii_case(key) => Some(pairs.as_slice()),
        _ => None,
    })
}

/// Decodes the interior of a VDF quoted string using Valve's two-escape rule: `\\` -> `\` and
/// `\"` -> `"`, leaving lone backslashes before any other character (e.g. `C:\Games`) literal.
pub(crate) fn decode_vdf_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some('\\' | '"')) => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    out
}

/// Encodes `value` for placement inside VDF double quotes so [`decode_vdf_value`] round-trips it
/// losslessly.
///
/// - When `double_all` is `true` (Steam's canonical style when `\\` was detected in the original
///   value), every `\` becomes `\\`.
/// - When `double_all` is `false` (hand-edited Windows paths like `C:\foo`), only backslashes that
///   would otherwise escape a following `\`, `"`, or the closing quote at end-of-string are
///   doubled.
pub(crate) fn encode_vdf_value(value: &str, double_all: bool) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' if double_all => out.push_str("\\\\"),
            '\\' => match chars.peek() {
                None | Some('\\') | Some('"') => out.push_str("\\\\"),
                Some(_) => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    out
}

/// Parses a complete Valve KeyValues (VDF/ACF) text document into top-level `(key, Value)` pairs,
/// returning `None` on any lexical error, unbalanced brace, missing value, or depth > [`MAX_DEPTH`].
pub(crate) fn parse(text: &str) -> Option<Vec<Pair>> {
    let tokens = tokenize(text)?;
    let mut pos = 0;
    parse_pairs(&tokens, &mut pos, true, 0)
}

/// Recursive-descent KeyValues block parser reading `(key, Value)` pairs from `tokens[*pos..]`.
fn parse_pairs(
    tokens: &[Token],
    pos: &mut usize,
    top_level: bool,
    depth: usize,
) -> Option<Vec<Pair>> {
    let mut pairs = Vec::new();
    loop {
        let key = match tokens.get(*pos) {
            None => return top_level.then_some(pairs),
            Some(Token::Close) => {
                *pos += 1;
                return (!top_level).then_some(pairs);
            }
            Some(Token::Open) => return None,
            Some(Token::Text(key)) => key.clone(),
        };
        *pos += 1;
        let value = match tokens.get(*pos)? {
            Token::Text(text) => {
                *pos += 1;
                Value::Text(text.clone())
            }
            Token::Open => {
                *pos += 1;
                if depth >= MAX_DEPTH {
                    return None;
                }
                Value::Block(parse_pairs(tokens, pos, false, depth + 1)?)
            }
            Token::Close => return None,
        };
        pairs.push((key, value));
    }
}

/// Tokenizes Valve KeyValues text into quoted [`Token::Text`] literals and `{` / `}` braces.
///
/// Skips leading/embedded UTF-8 BOM (`\u{feff}`) characters and `//` line comments, and treats only
/// `\\` and `\"` as escape sequences inside `"..."` so unquoted Windows paths (`C:\new\tools`)
/// survive intact.
fn tokenize(text: &str) -> Option<Vec<Token>> {
    Some(
        tokenize_spanned(text)?
            .into_iter()
            .map(|token| match token {
                SpanToken::Text(value, _) => Token::Text(value),
                SpanToken::Open(_) => Token::Open,
                SpanToken::Close(_) => Token::Close,
            })
            .collect(),
    )
}

/// Tokenizes VDF `text` while recording exact byte offsets for braces and interior byte spans for
/// quoted strings.
pub(crate) fn tokenize_spanned(text: &str) -> Option<Vec<SpanToken>> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.peek().copied() {
        match c {
            c if c.is_whitespace() || c == '\u{feff}' => {
                chars.next();
            }
            '/' => {
                chars.next();
                if chars.next().map(|(_, c)| c) != Some('/') {
                    return None;
                }
                for (_, c) in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '{' => {
                chars.next();
                tokens.push(SpanToken::Open(at));
            }
            '}' => {
                chars.next();
                tokens.push(SpanToken::Close(at));
            }
            '"' => {
                let (quote_at, _) = chars.next()?;
                let mut value = String::new();
                let end = loop {
                    let (pos, ch) = chars.next()?;
                    match ch {
                        '"' => break pos,
                        '\\' => match chars.peek().copied() {
                            Some((_, next @ ('\\' | '"'))) => {
                                chars.next();
                                value.push(next);
                            }
                            _ => value.push('\\'),
                        },
                        other => value.push(other),
                    }
                };
                tokens.push(SpanToken::Text(value, (quote_at + 1)..end));
            }
            _ => return None,
        }
    }
    Some(tokens)
}

/// Finds the token index of the matching [`SpanToken::Close`] balancing [`SpanToken::Open`] at
/// `open`.
pub(crate) fn block_end(tokens: &[SpanToken], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token {
            SpanToken::Open(_) => depth += 1,
            SpanToken::Close(_) => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            SpanToken::Text(_, _) => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyvalues_keep_escaped_quotes_and_windows_paths() {
        let parsed = parse("\"a\" \"say \\\"hi\\\" C:\\Games\"\n\"b\" \"x\\\\y\"").unwrap();
        assert_eq!(
            parsed,
            vec![
                ("a".into(), Value::Text("say \"hi\" C:\\Games".into())),
                ("b".into(), Value::Text("x\\y".into())),
            ]
        );
    }

    #[test]
    fn an_unclosed_block_is_malformed() {
        assert!(parse("\"libraryfolders\" {\n\"0\" { \"path\" \"/x\"\n").is_none());
    }

    #[test]
    fn a_byte_order_mark_at_the_start_is_skipped() {
        let parsed = parse("\u{feff}\"a\" \"b\"").unwrap();
        assert_eq!(parsed, vec![("a".into(), Value::Text("b".into()))]);
    }

    #[test]
    fn blocks_nested_past_the_limit_are_malformed() {
        let nested = |depth: usize| format!("{}{}", "\"x\" {".repeat(depth), "}".repeat(depth));
        assert!(parse(&nested(MAX_DEPTH)).is_some());
        assert!(parse(&nested(MAX_DEPTH + 1)).is_none());
    }

    #[test]
    fn a_stray_closing_brace_is_malformed() {
        assert!(parse("\"a\" \"b\" }").is_none());
    }

    #[test]
    fn a_single_backslash_stays_a_backslash() {
        assert_eq!(
            parse("\"path\" \"C:\\new\\tools\""),
            Some(vec![(
                "path".to_string(),
                Value::Text("C:\\new\\tools".to_string())
            )])
        );
    }

    #[test]
    fn a_comment_ends_at_the_line_end() {
        let pair = || vec![("a".to_string(), Value::Text("b".to_string()))];
        assert_eq!(parse("// note\n\"a\" \"b\"\n"), Some(pair()));
        assert_eq!(parse("// note\r\n\"a\" \"b\"\r\n"), Some(pair()));
    }

    #[test]
    fn a_lone_slash_is_malformed() {
        assert!(parse("\"a\" \"b\" / \"c\" \"d\"").is_none());
    }

    #[test]
    fn an_unterminated_string_is_malformed() {
        assert!(parse("\"a\" \"b").is_none());
    }

    #[test]
    fn a_key_without_a_value_is_malformed() {
        assert!(parse("\"block\" { \"1\" }").is_none());
    }

    #[test]
    fn encode_and_decode_vdf_values_round_trip_both_backslash_styles() {
        let win = r#"~/lsfg DXVK_CONFIG="a=1" C:\foo \n %command%"#;
        let single_style = encode_vdf_value(win, false);
        assert!(single_style.contains(r"C:\foo"));
        assert_eq!(decode_vdf_value(&single_style), win);

        let double_style = encode_vdf_value(win, true);
        assert!(double_style.contains(r"C:\\foo"));
        assert_eq!(decode_vdf_value(&double_style), win);
    }
}
