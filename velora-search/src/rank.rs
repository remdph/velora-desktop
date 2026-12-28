//! Decides how well a name matches what was typed.

/// Lower case and without accents, one character for one, so that positions stay the same.
pub fn fold_char(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ì'..='ï' | 'ī' | 'į' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'š' | 'ś' => 's',
        'ž' | 'ź' | 'ż' => 'z',
        c => c,
    }
}

pub fn fold(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

/// What was typed, ready to compare: folded words, and a kind asked for with `/pdf`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub words: Vec<String>,
    pub extension: Option<String>,
}

impl Query {
    pub fn new(text: &str) -> Self {
        let mut query = Self::default();
        for word in fold(text).split_whitespace() {
            match word.strip_prefix('/').filter(|kind| kind.chars().all(char::is_alphanumeric)) {
                Some("") => {}
                Some(kind) => query.extension = Some(kind.to_owned()),
                None => query.words.push(word.to_owned()),
            }
        }
        query
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && self.extension.is_none()
    }
}

fn starts_word(text: &str, at: usize) -> bool {
    text[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric())
}

/// Higher is better; `None` when some word is missing. `name` is folded.
pub fn score(words: &[String], name: &str) -> Option<i32> {
    let mut total = 0;
    for word in words {
        let first = name.find(word.as_str())?;
        let whole = |at: usize| name[at + word.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        // The best place where it appears, not just the first one.
        let best = name.match_indices(word.as_str()).map(|(at, _)| match (at, starts_word(name, at)) {
            (0, _) => 60 + if whole(at) { 25 } else { 0 },
            (_, true) => 40 + if whole(at) { 15 } else { 0 },
            _ => 10,
        });
        total += best.max().unwrap_or(0) - (first as i32 / 8).min(8);
    }
    let count = words.len().max(1) as i32;
    // Among equals, what was typed should be most of the name.
    Some(total / count - (name.len() as i32 / 6).min(20))
}

/// Like [`score`], and also accepts initials, such as "vsc" for Visual Studio Code. For short lists only.
pub fn score_app(words: &[String], name: &str) -> Option<i32> {
    if let Some(score) = score(words, name) {
        return Some(score);
    }
    let [word] = words else { return None };
    let initials: String = name.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect();
    if word.len() >= 2 && initials.starts_with(word.as_str()) {
        return Some(45);
    }
    // "chrm": every letter in order, starting where the name does.
    let mut rest = name.chars();
    let ordered = word.chars().all(|c| rest.any(|n| n == c));
    (word.len() >= 3 && ordered && name.starts_with(&word[..1])).then_some(5)
}

/// Positions, in characters, of what matched in the name as shown.
pub fn matches(words: &[String], shown: &str) -> Vec<bool> {
    let folded: Vec<char> = shown.chars().map(fold_char).collect();
    let mut marks = vec![false; folded.len()];
    for word in words {
        let word: Vec<char> = word.chars().collect();
        let places = (0..folded.len().saturating_sub(word.len() - 1)).filter(|&i| folded[i..].starts_with(&word));
        let best = places.min_by_key(|&i| i > 0 && folded[i - 1].is_alphanumeric());
        if let Some(at) = best {
            marks[at..at + word.len()].fill(true);
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank(query: &str, name: &str) -> Option<i32> {
        score(&Query::new(query).words, &fold(name))
    }

    #[test]
    fn accents_and_case_do_not_matter() {
        assert!(rank("informacion", "Información Fiscal.pdf").is_some());
        assert!(rank("ÑANDU", "ñandú.png").is_some());
        assert_eq!(fold("Ábrelo").chars().count(), 6);
    }

    #[test]
    fn beginnings_go_before_middles() {
        assert!(rank("rust", "rust.md") > rank("rust", "notes-rust.md"));
        assert!(rank("rust", "notes-rust.md") > rank("rust", "trustworthy.md"));
        assert!(rank("code", "code.txt") > rank("code", "codeowners.txt"));
        assert_eq!(rank("rust go", "rust.md"), None);
    }

    #[test]
    fn applications_answer_to_initials_and_shortcuts() {
        let app = |q: &str, name: &str| score_app(&Query::new(q).words, &fold(name));
        assert!(app("vsc", "Visual Studio Code").is_some());
        assert!(app("chrm", "Google Chrome").is_none());
        assert!(app("gchr", "Google Chrome").is_some());
        assert!(app("chrome", "Google Chrome") > app("gchr", "Google Chrome"));
    }

    #[test]
    fn a_slash_asks_for_a_kind() {
        let query = Query::new("factura /PDF");
        assert_eq!((query.words, query.extension), (vec!["factura".to_owned()], Some("pdf".to_owned())));
        assert!(Query::new(" / ").is_empty());
    }

    #[test]
    fn marks_what_matched_even_with_accents() {
        let marks = matches(&Query::new("cion").words, "Canción");
        assert_eq!(marks, [false, false, false, true, true, true, true]);
        // Prefers the beginning of a word.
        assert_eq!(matches(&Query::new("a").words, "ba a"), [false, false, false, true]);
    }
}
