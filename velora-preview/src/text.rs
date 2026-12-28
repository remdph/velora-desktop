//! What a page says: selecting it with the mouse, looking for something in it, and reading it from a picture.

use crate::geometry::{Point, grown, inside, joined};
use crate::pdf::Letter;
use velora_core::gfx::RectF;

/// A place between two letters of a document: the page, and how many letters go before it.
pub type Place = (usize, usize);

fn middle(r: &RectF) -> Point {
    ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}

/// Whether two letters are on the same line of text, whichever way it goes.
fn together(a: &RectF, b: &RectF) -> bool {
    let share = |a0: f32, a1: f32, b0: f32, b1: f32| (a1.min(b1) - a0.max(b0)) / (a1 - a0).min(b1 - b0).max(0.01);
    share(a.top, a.bottom, b.top, b.bottom) > 0.5 && b.left < a.right + (a.bottom - a.top) * 6.0
        || share(a.left, a.right, b.left, b.right) > 0.5 && b.top < a.bottom + (a.right - a.left) && b.bottom > a.top - (a.right - a.left)
            && share(a.top, a.bottom, b.top, b.bottom) > -0.6
}

/// The lines that some letters take, as few areas as possible.
pub fn lines(letters: &[Letter]) -> Vec<RectF> {
    let mut out: Vec<RectF> = Vec::new();
    let mut last: Option<RectF> = None;
    for l in letters {
        if l.letter == '\n' || l.letter == '\r' {
            last = None;
            continue;
        }
        if l.area.right <= l.area.left && l.area.bottom <= l.area.top {
            continue;
        }
        match (&last, out.last_mut()) {
            (Some(before), Some(line)) if together(before, &l.area) => *line = joined(line, &l.area),
            _ if l.letter.is_whitespace() => continue,
            _ => out.push(l.area),
        }
        last = Some(l.area);
    }
    out
}

/// The place between letters that is nearest to a point.
pub fn nearest(letters: &[Letter], p: Point) -> usize {
    let far = |r: &RectF| {
        let dx = (r.left - p.0).max(p.0 - r.right).max(0.0);
        let dy = (r.top - p.1).max(p.1 - r.bottom).max(0.0);
        // The line the pointer is on matters more than the letter below or above it.
        dx + dy * 4.0
    };
    let visible = letters.iter().enumerate().filter(|(_, l)| !l.letter.is_control());
    let Some((i, l)) = visible.min_by(|a, b| far(&a.1.area).total_cmp(&far(&b.1.area))) else { return 0 };
    // Text that goes down instead of across.
    let next = letters.get(i + 1).filter(|n| !n.letter.is_control());
    let down = next.is_some_and(|n| (middle(&n.area).1 - middle(&l.area).1).abs() > (middle(&n.area).0 - middle(&l.area).0).abs() * 2.0);
    let past = if down { p.1 > middle(&l.area).1 } else { p.0 > middle(&l.area).0 };
    if past { i + 1 } else { i }
}

/// Whether there is something to select at a point.
pub fn is_on(letters: &[Letter], p: Point) -> bool {
    letters.iter().any(|l| !l.letter.is_control() && inside(&grown(&l.area, 1.5), p))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\u{2019}'
}

/// The word around a place.
pub fn word(letters: &[Letter], at: usize) -> (usize, usize) {
    if letters.is_empty() {
        return (0, 0);
    }
    let at = at.min(letters.len() - 1);
    let kind = |i: usize| is_word(letters[i].letter);
    let mut at = at;
    // Right after a word is still that word.
    if !kind(at) && at > 0 && kind(at - 1) {
        at -= 1;
    }
    let same = |i: usize| kind(i) == kind(at) && !letters[i].letter.is_whitespace() || i == at;
    let from = (0..at).rev().take_while(|i| same(*i)).last().unwrap_or(at);
    let to = (at + 1..letters.len()).take_while(|i| same(*i)).last().unwrap_or(at);
    (from, to + 1)
}

/// The paragraph line around a place.
pub fn line(letters: &[Letter], at: usize) -> (usize, usize) {
    let at = at.min(letters.len().saturating_sub(1));
    let ends = |l: &Letter| l.letter == '\n' || l.letter == '\r';
    let from = letters[..at].iter().rposition(ends).map_or(0, |i| i + 1);
    let to = letters[at..].iter().position(ends).map_or(letters.len(), |i| at + i);
    (from, to)
}

/// As it is copied.
pub fn copied(letters: &[Letter]) -> String {
    let text: String = letters.iter().map(|l| l.letter).collect();
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.trim_matches('\n').replace('\n', "\r\n")
}

/// A letter without accents and in lower case, for which it takes the same as others.
fn plain(c: char) -> impl Iterator<Item = char> {
    let base = match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' | 'Á' | 'À' | 'Ä' | 'Â' | 'Ã' | 'Å' => 'a',
        'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'Ó' | 'Ò' | 'Ö' | 'Ô' | 'Õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'u',
        'ç' | 'Ç' => 'c',
        '’' | '‘' => '\'',
        '“' | '”' => '"',
        '–' | '—' => '-',
        other => other,
    };
    let more: &[char] = match c {
        'ﬁ' => &['f', 'i'],
        'ﬂ' => &['f', 'l'],
        'ﬀ' => &['f', 'f'],
        'ﬃ' => &['f', 'f', 'i'],
        'ﬄ' => &['f', 'f', 'l'],
        _ => &[],
    };
    let one = more.is_empty().then(|| base.to_lowercase());
    more.iter().copied().chain(one.into_iter().flatten())
}

/// What to look for, ready to be compared.
pub fn wanted(text: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for c in text.trim().chars() {
        if c.is_whitespace() {
            if out.last() != Some(&' ') {
                out.push(' ');
            }
        } else {
            out.extend(plain(c));
        }
    }
    out
}

/// Where something is said: from which letter to which. Neither accents nor capitals matter, nor how the lines were cut.
pub fn find(letters: &[Letter], what: &[char]) -> Vec<(usize, usize)> {
    if what.is_empty() {
        return Vec::new();
    }
    // Each letter as it is compared, with where it comes from.
    let mut said: Vec<(char, usize)> = Vec::with_capacity(letters.len());
    let mut i = 0;
    while i < letters.len() {
        if !letters[i].letter.is_whitespace() {
            said.extend(plain(letters[i].letter).map(|c| (c, i)));
            i += 1;
            continue;
        }
        // Several spaces are one, and so is the end of a line.
        let end = (i..letters.len()).find(|n| !letters[*n].letter.is_whitespace()).unwrap_or(letters.len());
        let new_line = letters[i..end].iter().any(|l| l.letter != ' ');
        // A word that was cut at the end of its line goes on in the next.
        let cut = new_line && matches!(said[..], [.., (before, _), ('-', _)] if before.is_alphabetic()) && letters.get(end).is_some_and(|n| n.letter.is_lowercase());
        if cut {
            said.pop();
        } else {
            said.push((' ', i));
        }
        i = end;
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at + what.len() <= said.len() {
        if said[at..at + what.len()].iter().zip(what).all(|(s, w)| s.0 == *w) {
            out.push((said[at].1, said[at + what.len() - 1].1 + 1));
            at += what.len();
        } else {
            at += 1;
        }
    }
    out
}

/// A selection of text, from where it began to where it is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Selection {
    pub from: Place,
    pub to: Place,
}

impl Selection {
    pub fn ordered(&self) -> (Place, Place) {
        if self.from <= self.to { (self.from, self.to) } else { (self.to, self.from) }
    }

    pub fn is_empty(&self) -> bool {
        self.from == self.to
    }

    /// The part of it on a page with so many letters.
    pub fn on(&self, page: usize, count: usize) -> Option<std::ops::Range<usize>> {
        let (a, b) = self.ordered();
        if page < a.0 || page > b.0 {
            return None;
        }
        let from = if page == a.0 { a.1.min(count) } else { 0 };
        let to = if page == b.0 { b.1.min(count) } else { count };
        (from < to).then_some(from..to)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use velora_core::gfx::rect;

    /// Letters ten wide and twenty high, line after line.
    pub fn written(text: &str) -> Vec<Letter> {
        let (mut x, mut y) = (0.0, 0.0);
        let mut out = Vec::new();
        for c in text.chars() {
            if c == '\n' {
                out.push(Letter { letter: '\r', area: RectF::default() });
                out.push(Letter { letter: '\n', area: RectF::default() });
                (x, y) = (0.0, y + 30.0);
                continue;
            }
            out.push(Letter { letter: c, area: rect(x, y, 10.0, 20.0) });
            x += 10.0;
        }
        out
    }

    fn found(text: &str, what: &str) -> Vec<String> {
        let letters = written(text);
        find(&letters, &wanted(what)).into_iter().map(|(a, b)| letters[a..b].iter().map(|l| l.letter).collect()).collect()
    }

    #[test]
    fn accents_capitals_and_cut_lines_do_not_matter() {
        assert_eq!(found("El Camión y el camion", "CAMIÓN"), ["Camión", "camion"]);
        assert_eq!(found("una frase\nlarga", "frase larga"), ["frase\r\nlarga"]);
        assert_eq!(found("una pala-\nbra cortada", "palabra"), ["pala-\r\nbra"]);
        assert_eq!(found("bien-\nEstar", "bienestar"), Vec::<String>::new());
        assert_eq!(found("o\u{FB01}cina", "oficina"), ["o\u{FB01}cina"]);
        assert_eq!(found("aaaa", "aa").len(), 2);
        assert!(found("algo", "  ").is_empty());
        // The ñ is another letter, not an n with something above.
        assert!(found("año", "ano").is_empty());
    }

    #[test]
    fn a_click_goes_to_the_nearest_letter() {
        let l = written("hola mundo\notra linea");
        assert_eq!(nearest(&l, (22.0, 10.0)), 2);
        assert_eq!(nearest(&l, (28.0, 10.0)), 3);
        // Past the end of a line, and in the space between two.
        assert_eq!(nearest(&l, (500.0, 8.0)), 10);
        assert_eq!(nearest(&l, (1.0, 27.0)), 12);
        assert!(is_on(&l, (5.0, 5.0)) && !is_on(&l, (300.0, 5.0)));
    }

    #[test]
    fn two_clicks_take_a_word_and_three_a_line() {
        let l = written("hola, mundo_1\notra");
        let said = |(a, b): (usize, usize)| l[a..b].iter().map(|l| l.letter).collect::<String>();
        assert_eq!(said(word(&l, 2)), "hola");
        assert_eq!(said(word(&l, 4)), "hola");
        assert_eq!(said(word(&l, 8)), "mundo_1");
        assert_eq!(said(line(&l, 8)), "hola, mundo_1");
        assert_eq!(said(line(&l, 17)), "otra");
    }

    #[test]
    fn a_selection_paints_one_area_for_each_line() {
        let l = written("hola mundo\notra linea");
        let areas = lines(&l[5..]);
        assert_eq!(areas.len(), 2);
        assert_eq!((areas[0].left, areas[0].right, areas[1].right), (50.0, 100.0, 100.0));
        assert_eq!(copied(&l), "hola mundo\r\notra linea");
        // Columns are not joined across the space between them.
        let two = [written("izq"), written("der").iter().map(|l| Letter { area: RectF { left: l.area.left + 300.0, right: l.area.right + 300.0, ..l.area }, ..*l }).collect()].concat();
        assert_eq!(lines(&two).len(), 2);
    }

    #[test]
    fn letters_that_go_down_are_one_line_too() {
        let l: Vec<Letter> = "abajo".chars().enumerate().map(|(i, letter)| Letter { letter, area: rect(100.0, i as f32 * 10.0, 20.0, 10.0) }).collect();
        assert_eq!(lines(&l).len(), 1);
        assert_eq!((nearest(&l, (110.0, 11.0)), nearest(&l, (110.0, 18.0))), (1, 2));
    }

    #[test]
    fn a_selection_goes_through_several_pages() {
        let s = Selection { from: (3, 2), to: (1, 5) };
        assert_eq!((s.on(0, 9), s.on(1, 9), s.on(2, 9), s.on(3, 9), s.on(4, 9)), (None, Some(5..9), Some(0..9), Some(0..2), None));
        assert!(Selection { from: (1, 1), to: (1, 1) }.on(1, 5).is_none());
    }
}
