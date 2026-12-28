use std::ops::Range;

use gpui::{Font, FontFeatures, SharedString, StyledText, TextRun};

use crate::theme::{MONO_FONT, Palette};

pub(super) const SIZE: f32 = 12.;

pub(super) fn font() -> Font {
    Font {
        family: MONO_FONT.into(),
        features: FontFeatures::disable_ligatures(),
        ..Default::default()
    }
}

pub(super) fn expand_tabs(text: &str) -> SharedString {
    if !text.contains('\t') {
        return SharedString::from(text.to_owned());
    }
    let mut out = String::with_capacity(text.len());
    let mut col = 0;
    for c in text.chars() {
        if c == '\t' {
            let spaces = 4 - col % 4;
            out.extend(std::iter::repeat_n(' ', spaces));
            col += spaces;
        } else {
            out.push(c);
            col += 1;
        }
    }
    out.into()
}

pub(super) fn plain_run(len: usize, p: &Palette) -> TextRun {
    TextRun {
        len,
        font: font(),
        color: p.ink,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

pub(crate) fn styled(text: &str, path: &str, p: &Palette) -> StyledText {
    let text = expand_tabs(text);
    let ext = path.rsplit('.').next().unwrap_or_default();
    let styles = tokens(
        text.as_ref(),
        matches!(ext, "py" | "rb" | "sh" | "toml" | "yml" | "yaml"),
    );
    let base = plain_run(text.len(), p);
    let mut runs = Vec::new();
    let mut ix = 0;
    for (range, token) in styles {
        if range.start > ix {
            runs.push(TextRun {
                len: range.start - ix,
                ..base.clone()
            });
        }
        runs.push(TextRun {
            len: range.len(),
            color: match token {
                Token::Keyword => p.syntax_key,
                Token::String => p.syntax_str,
                Token::Comment => p.muted,
            },
            ..base.clone()
        });
        ix = range.end;
    }
    if ix < text.len() {
        runs.push(TextRun {
            len: text.len() - ix,
            ..base
        });
    }
    StyledText::new(text).with_runs(runs)
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Keyword,
    String,
    Comment,
}

/// Lightweight, single-line syntax runs: a patch need not contain a complete
/// parseable file. Unrecognized text always keeps the source's exact spacing.
fn tokens(text: &str, hash_comments: bool) -> Vec<(Range<usize>, Token)> {
    let mut chars = text.char_indices().peekable();
    let mut runs = Vec::new();
    while let Some((start, ch)) = chars.next() {
        if (ch == '#' && hash_comments)
            || (ch == '/' && chars.peek().is_some_and(|&(_, c)| c == '/'))
        {
            runs.push((start..text.len(), Token::Comment));
            break;
        }
        if matches!(ch, '"' | '\'' | '`') {
            let mut escaped = false;
            for (_, c) in chars.by_ref() {
                if !escaped && c == ch {
                    break;
                }
                escaped = !escaped && c == '\\';
            }
            let end = chars.peek().map_or(text.len(), |&(i, _)| i);
            runs.push((start..end, Token::String));
        } else if ch.is_alphabetic() || ch == '_' || ch == '$' {
            while chars
                .peek()
                .is_some_and(|&(_, c)| c.is_alphanumeric() || c == '_' || c == '$')
            {
                chars.next();
            }
            let end = chars.peek().map_or(text.len(), |&(i, _)| i);
            if matches!(
                &text[start..end],
                "import"
                    | "from"
                    | "export"
                    | "async"
                    | "await"
                    | "let"
                    | "mut"
                    | "const"
                    | "var"
                    | "function"
                    | "fn"
                    | "def"
                    | "return"
                    | "break"
                    | "continue"
                    | "true"
                    | "false"
                    | "null"
                    | "undefined"
                    | "None"
                    | "True"
                    | "False"
                    | "if"
                    | "else"
                    | "elif"
                    | "match"
                    | "case"
                    | "switch"
                    | "try"
                    | "catch"
                    | "finally"
                    | "except"
                    | "throw"
                    | "raise"
                    | "for"
                    | "while"
                    | "in"
                    | "class"
                    | "enum"
                    | "struct"
                    | "interface"
                    | "impl"
                    | "trait"
                    | "type"
                    | "use"
                    | "mod"
                    | "pub"
                    | "static"
                    | "new"
                    | "self"
                    | "super"
                    | "yield"
            ) {
                runs.push((start..end, Token::Keyword));
            }
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_use_four_column_stops_and_keep_spaces() {
        assert_eq!(expand_tabs("  x\t=\t y").as_ref(), "  x =    y");
    }

    #[test]
    fn runs_keep_utf8_boundaries_and_leave_keywords_inside_strings_alone() {
        let text = "export const él = \"let //\"; // note";
        let spans: Vec<_> = tokens(text, false)
            .into_iter()
            .map(|(r, t)| (&text[r], t))
            .collect();
        assert_eq!(
            spans,
            vec![
                ("export", Token::Keyword),
                ("const", Token::Keyword),
                ("\"let //\"", Token::String),
                ("// note", Token::Comment),
            ],
        );
    }
}
