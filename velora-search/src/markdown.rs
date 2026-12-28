//! The formatting agents write their answers with.

/// Text with one look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Vec<Span>),
    Heading(u8, Vec<Span>),
    /// How deep it is, what goes before it, and what it says.
    Item(usize, String, Vec<Span>),
    Quote(Vec<Span>),
    Code(String),
    Table(Vec<Vec<Vec<Span>>>),
    Rule,
}

/// Reads a text that may still be being written: what is not closed yet stays as it is.
pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut paragraph = String::new();
    let mut lines = text.lines().peekable();
    let flush = |paragraph: &mut String, blocks: &mut Vec<Block>| {
        if !paragraph.trim().is_empty() {
            blocks.push(Block::Paragraph(spans(paragraph.trim())));
        }
        paragraph.clear();
    };
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(fence) = ["```", "~~~"].into_iter().find(|f| trimmed.starts_with(f)) {
            flush(&mut paragraph, &mut blocks);
            let indent = line.len() - line.trim_start().len();
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim().starts_with(fence) {
                    break;
                }
                // Inside a list, the code is indented as much as its fence.
                let lead = line.len() - line.trim_start_matches(' ').len();
                code.push(&line[lead.min(indent)..]);
            }
            blocks.push(Block::Code(code.join("\n").trim_end().to_owned()));
            continue;
        }
        let depth = (line.len() - line.trim_start().len()) / 2;
        if trimmed.is_empty() {
            flush(&mut paragraph, &mut blocks);
        } else if let Some((level, title)) = heading(trimmed) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Heading(level, spans(title)));
        } else if is_rule(trimmed) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Rule);
        } else if let Some((marker, rest)) = item(trimmed) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Item(depth, marker, spans(rest)));
        } else if let Some(rest) = trimmed.strip_prefix('>') {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Quote(spans(rest.trim())));
        } else if trimmed.starts_with('|') && lines.peek().is_some_and(|next| is_divider(next.trim())) {
            flush(&mut paragraph, &mut blocks);
            lines.next();
            let mut rows = vec![cells(trimmed)];
            while let Some(row) = lines.next_if(|l| l.trim().starts_with('|')) {
                rows.push(cells(row.trim()));
            }
            blocks.push(Block::Table(rows));
        } else {
            // A line break in the text is only a space, unless two spaces ask for it.
            if !paragraph.is_empty() {
                paragraph.push(if paragraph.ends_with("  ") { '\n' } else { ' ' });
            }
            paragraph.push_str(line.trim_start());
        }
    }
    flush(&mut paragraph, &mut blocks);
    blocks
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let title = line[level..].strip_prefix(' ')?;
    (1..=6).contains(&level).then(|| (level as u8, title.trim().trim_end_matches('#').trim()))
}

fn is_rule(line: &str) -> bool {
    line.len() >= 3 && ['-', '*', '_'].iter().any(|c| line.chars().all(|l| l == *c))
}

fn item(line: &str) -> Option<(String, &str)> {
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| line.strip_prefix(m)) {
        let task = [("[ ] ", "☐"), ("[x] ", "☑"), ("[X] ", "☑")];
        let done = task.iter().find_map(|(mark, sign)| Some((sign.to_string(), rest.strip_prefix(mark)?)));
        return Some(done.unwrap_or(("•".into(), rest)));
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line[digits..].strip_prefix(". ").or(line[digits..].strip_prefix(") "))?;
    (1..=3).contains(&digits).then(|| (format!("{}.", &line[..digits]), rest))
}

fn is_divider(line: &str) -> bool {
    line.starts_with('|') && line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn cells(line: &str) -> Vec<Vec<Span>> {
    line.trim_matches('|').split('|').map(|c| spans(c.trim())).collect()
}

/// Splits a text by its marks.
fn spans(text: &str) -> Vec<Span> {
    let mut out = Vec::new();
    inline(text, &Span::default(), &mut out);
    out
}

fn push(out: &mut Vec<Span>, look: &Span, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if (last.bold, last.italic, last.code, &last.link) == (look.bold, look.italic, look.code, &look.link) => {
            last.text.push_str(text);
        }
        _ => out.push(Span { text: text.to_owned(), ..look.clone() }),
    }
}

fn inline(text: &str, look: &Span, out: &mut Vec<Span>) {
    let mut plain = 0;
    let mut at = 0;
    let word = |i: usize| text[..i].chars().next_back().is_some_and(char::is_alphanumeric);
    while at < text.len() {
        let rest = &text[at..];
        // What is found here, how it looks, and how much text it takes.
        let found: Option<(&str, Span, usize)> = if let Some(r) = rest.strip_prefix('`') {
            r.find('`').filter(|n| *n > 0).map(|n| (&r[..n], Span { code: true, ..look.clone() }, n + 2))
        } else if let Some(mark) = ["**", "__"].into_iter().find(|m| rest.starts_with(m)) {
            let r = &rest[2..];
            let close = r.find(mark).filter(|n| *n > 0 && !r.starts_with(' ') && (mark == "**" || !word(at)));
            // In "**a *b***" the first of the three closes what is inside.
            let extra = |n: usize| r[n + 2..].bytes().take_while(|b| Some(b) == mark.as_bytes().first()).count();
            close.map(|n| n + extra(n)).map(|n| (&r[..n], Span { bold: true, ..look.clone() }, n + 4))
        } else if let Some(mark) = ['*', '_'].into_iter().find(|m| rest.starts_with(*m)) {
            let r = &rest[1..];
            // "snake_case" and "2 * 3" are not emphasis.
            let open = !r.starts_with([' ', mark]) && (mark == '*' || !word(at));
            let close = r.find(mark).filter(|n| open && *n > 0 && !r[..*n].ends_with(' '));
            close.map(|n| (&r[..n], Span { italic: true, ..look.clone() }, n + 2))
        } else if rest.starts_with('[') {
            link(rest).map(|(name, address, n)| (name, Span { link: Some(address.to_owned()), ..look.clone() }, n))
        } else if rest.starts_with("https://") || rest.starts_with("http://") {
            let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '|')).unwrap_or(rest.len());
            // The end of the sentence is not part of the address.
            let address = rest[..end].trim_end_matches(['.', ',', ';', ':', ')', '*', '_']);
            Some((address, Span { link: Some(address.to_owned()), ..look.clone() }, address.len()))
        } else {
            None
        };
        match found {
            Some((inner, style, length)) => {
                push(out, look, &text[plain..at]);
                if style.code || (style.link.is_some() && inner.starts_with("http")) {
                    push(out, &style, inner);
                } else {
                    inline(inner, &style, out);
                }
                at += length;
                plain = at;
            }
            None => at += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
    push(out, look, &text[plain..]);
}

/// Reads `[name](address)`. Only addresses of the web are followed from an answer.
fn link(text: &str) -> Option<(&str, &str, usize)> {
    let close = text.find("](")?;
    let name = &text[1..close];
    let rest = &text[close + 2..];
    let end = rest.find(')')?;
    let address = rest[..end].split_whitespace().next()?;
    let web = address.starts_with("https://") || address.starts_with("http://");
    (web && !name.is_empty() && !name.contains('[')).then_some((name, address, close + 2 + end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Span {
        Span { text: text.into(), ..Span::default() }
    }

    #[test]
    fn blocks_are_told_apart() {
        let text = "# Título\nuna línea\nque sigue\n\n- uno\n  - dos\n1. tres\n- [x] hecho\n> cita\n---\n```rust\nfn a() {\n    b\n}\n```\nfin";
        assert_eq!(parse(text), [
            Block::Heading(1, vec![plain("Título")]),
            Block::Paragraph(vec![plain("una línea que sigue")]),
            Block::Item(0, "•".into(), vec![plain("uno")]),
            Block::Item(1, "•".into(), vec![plain("dos")]),
            Block::Item(0, "1.".into(), vec![plain("tres")]),
            Block::Item(0, "☑".into(), vec![plain("hecho")]),
            Block::Quote(vec![plain("cita")]),
            Block::Rule,
            Block::Code("fn a() {\n    b\n}".into()),
            Block::Paragraph(vec![plain("fin")]),
        ]);
    }

    #[test]
    fn words_get_their_look() {
        let bold = Span { bold: true, ..plain("fuerte") };
        let code = Span { code: true, ..plain("a*b*c") };
        let link = |t: &str, to: &str| Span { link: Some(to.into()), ..plain(t) };
        assert_eq!(spans("muy **fuerte** y `a*b*c`"), [plain("muy "), bold, plain(" y "), code]);
        assert_eq!(spans("ve a [Rust](https://rust-lang.org)."), [plain("ve a "), link("Rust", "https://rust-lang.org"), plain(".")]);
        assert_eq!(spans("(https://a.es/b_c)."), [plain("("), link("https://a.es/b_c", "https://a.es/b_c"), plain(").")]);
        let both = Span { bold: true, italic: true, ..plain("b") };
        assert_eq!(spans("**a *b***")[1], both);
    }

    #[test]
    fn what_only_looks_like_a_mark_is_left_alone() {
        for text in ["snake_case_name", "2 * 3 * 4", "a ** b", "`sin cerrar", "**a medias", "[x]", "[a](archivo.txt)", "[malo](javascript:alert(1))", "ñ*"] {
            assert_eq!(spans(text), [plain(text)], "{text}");
        }
    }

    #[test]
    fn code_still_being_written_is_code() {
        assert_eq!(parse("mira:\n```\nlet a"), [Block::Paragraph(vec![plain("mira:")]), Block::Code("let a".into())]);
    }

    #[test]
    fn tables_have_rows_and_cells() {
        let [Block::Table(rows)] = &parse("| a | b |\n|---|:-:|\n| 1 | **2** |")[..] else { panic!() };
        assert_eq!((rows.len(), rows[1].len(), rows[1][1][0].bold), (2, 2, true));
    }
}
