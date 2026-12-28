//! Addresses and files in the text, to open them with a click.

use crate::session::State;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use std::path::Path;

pub struct Link {
    pub range: (Point, Point),
    pub target: String,
}

/// What is under a cell, if it can be opened.
pub fn at(state: &State, point: Point) -> Option<Link> {
    let term = &state.term;
    let grid = term.grid();
    // The ones programs declare, except those that are marks of our own.
    if let Some(link) = grid[point.line][point.column].hyperlink().filter(|l| !l.uri().starts_with("velora:")) {
        let same = |column: usize| grid[point.line][Column(column)].hyperlink().as_ref() == Some(&link);
        let from = (0..=point.column.0).rev().take_while(|c| same(*c)).last()?;
        let to = (point.column.0..term.columns()).take_while(|c| same(*c)).last()?;
        let range = (Point::new(point.line, Column(from)), Point::new(point.line, Column(to)));
        return Some(Link { range, target: link.uri().to_owned() });
    }
    // The whole line as it was written, which may take several of the screen.
    let wraps = |line: Line| grid[line][term.last_column()].flags.contains(Flags::WRAPLINE);
    let (mut first, mut last) = (point.line, point.line);
    while first > term.topmost_line() && wraps(first - 1) && point.line - first < 20 {
        first -= 1;
    }
    while last < term.bottommost_line() && wraps(last) && last - point.line < 20 {
        last += 1;
    }
    let mut text: Vec<(char, Point)> = Vec::new();
    for line in first.0..=last.0 {
        for column in 0..term.columns() {
            let cell = &grid[Line(line)][Column(column)];
            if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                text.push((cell.c, Point::new(Line(line), Column(column))));
            }
        }
    }
    let here = text.iter().position(|(_, p)| *p >= point)?;
    let characters: Vec<char> = text.iter().map(|(c, _)| *c).collect();
    let (from, to) = word(&characters, here)?;
    let word: String = characters[from..to].iter().collect();
    let target = target(&word, state.folder.as_deref())?;
    Some(Link { range: (text[from].1, text[to - 1].1), target })
}

/// The piece without spaces around a position, without the punctuation that surrounds it.
fn word(text: &[char], at: usize) -> Option<(usize, usize)> {
    let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '|' | '│');
    if ends(text[at]) {
        return None;
    }
    let mut from = text[..at].iter().rposition(|c| ends(*c)).map_or(0, |i| i + 1);
    let mut to = text[at..].iter().position(|c| ends(*c)).map_or(text.len(), |i| at + i);
    while from < to && matches!(text[from], '(' | '[' | '{') {
        from += 1;
    }
    while to > from {
        let last = text[to - 1];
        // A closing bracket stays when it was opened inside, as in many addresses.
        let open = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        let count = |c: char| text[from..to].iter().filter(|x| **x == c).count();
        let loose = open.is_some_and(|o| count(last) > count(o));
        if !loose && !matches!(last, '.' | ',' | ';' | ':' | '!' | '?') {
            break;
        }
        to -= 1;
    }
    (from <= at && at < to).then_some((from, to))
}

/// What a word opens: an address, or a file that exists.
fn target(word: &str, folder: Option<&str>) -> Option<String> {
    let lower = word.to_lowercase();
    if ["https://", "http://", "mailto:", "file://"].iter().any(|s| lower.starts_with(s) && lower.len() > s.len()) {
        return Some(word.to_owned());
    }
    if lower.starts_with("www.") && lower.len() > 6 {
        return Some(format!("https://{word}"));
    }
    // Compilers add the line and the column.
    let mut path = word;
    for _ in 0..2 {
        match path.rsplit_once(':') {
            Some((rest, number)) if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) => path = rest,
            _ => break,
        }
    }
    let looks_like_one = path.len() > 2 && path.contains(['\\', '/', '.']) && !path.chars().all(|c| matches!(c, '.' | '/' | '\\'));
    if !looks_like_one {
        return None;
    }
    let full = match path.strip_prefix('~') {
        Some(rest) => Path::new(&std::env::var("USERPROFILE").ok()?).join(rest.trim_start_matches(['/', '\\'])),
        None => match path.strip_prefix('/').map(|p| p.split_once('/').unwrap_or((p, ""))) {
            // As the prompt shows them: /c/Users
            Some((drive, rest)) if drive.len() == 1 => Path::new(&format!("{drive}:\\")).join(rest),
            _ => Path::new(folder?).join(path),
        },
    };
    full.exists().then(|| full.to_string_lossy().replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, at: usize) -> Option<String> {
        let characters: Vec<char> = text.chars().collect();
        word(&characters, at).map(|(a, b)| characters[a..b].iter().collect())
    }

    #[test]
    fn addresses_come_without_what_surrounds_them() {
        assert_eq!(found("ver (https://a.com/b_(c)).", 8).as_deref(), Some("https://a.com/b_(c)"));
        assert_eq!(found("en https://a.com/x?y=1, y", 5).as_deref(), Some("https://a.com/x?y=1"));
        assert_eq!(found("a b", 1), None);
        assert_eq!(target("https://a.com", None).as_deref(), Some("https://a.com"));
        assert_eq!(target("www.a.com", None).as_deref(), Some("https://www.a.com"));
    }

    #[test]
    fn only_files_that_exist_are_links() {
        assert_eq!(target("explorer.exe:12:3", Some("C:\\Windows")).as_deref(), Some("C:\\Windows\\explorer.exe"));
        assert_eq!(target("/c/Windows", None).as_deref(), Some("c:\\Windows"));
        assert_eq!(target("nada.txt", Some("C:\\Windows")), None);
        assert_eq!(target("hola", Some("C:\\Windows")), None);
        assert_eq!(target("..", Some("C:\\Windows")), None);
    }
}
