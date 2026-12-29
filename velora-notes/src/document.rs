//! What a note says, and everything that can be done to it. It knows nothing about how it looks.
//!
//! A note is a row of blocks: lines of text with a style, tables, pictures and files. Text is kept as units of UTF-16,
//! each one with its own look, because that is how Windows measures it.

use serde_json::{Value, json};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Colour of the highlighter, from 1. Nothing with 0.
    pub mark: u8,
    /// Position in the links of the note, from 1.
    pub link: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    Title,
    Heading,
    Subheading,
    #[default]
    Body,
    Mono,
    Bullet,
    Dash,
    Number,
    Check(bool),
    Quote,
}

impl Style {
    pub fn is_list(self) -> bool {
        matches!(self, Self::Bullet | Self::Dash | Self::Number | Self::Check(_))
    }

    fn name(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Heading => "heading",
            Self::Subheading => "subheading",
            Self::Body => "body",
            Self::Mono => "mono",
            Self::Bullet => "bullet",
            Self::Dash => "dash",
            Self::Number => "number",
            Self::Check(false) => "todo",
            Self::Check(true) => "done",
            Self::Quote => "quote",
        }
    }

    fn named(name: &str) -> Self {
        [Self::Title, Self::Heading, Self::Subheading, Self::Mono, Self::Bullet, Self::Dash, Self::Number, Self::Check(false), Self::Check(true), Self::Quote]
            .into_iter()
            .find(|s| s.name() == name)
            .unwrap_or_default()
    }
}

thread_local! {
    static STAMP: Cell<u64> = const { Cell::new(0) };
}

/// Two things with the same stamp are the same, so what was measured once is good.
fn stamp() -> u64 {
    STAMP.with(|s| {
        s.set(s.get() + 1);
        s.get()
    })
}

#[derive(Clone, Debug)]
pub struct Line {
    pub stamp: u64,
    pub style: Style,
    /// How far in a list is inside others.
    pub level: u8,
    text: Vec<u16>,
    looks: Vec<Look>,
}

impl PartialEq for Line {
    fn eq(&self, other: &Self) -> bool {
        (self.style, self.level, &self.text, &self.looks) == (other.style, other.level, &other.text, &other.looks)
    }
}

impl Line {
    pub fn new(style: Style, text: &str) -> Self {
        let text: Vec<u16> = text.encode_utf16().collect();
        Self { stamp: stamp(), style, level: 0, looks: vec![Look::default(); text.len()], text }
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn units(&self) -> &[u16] {
        &self.text
    }

    pub fn string(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }

    fn slice(&self, r: Range<usize>) -> Self {
        Self { stamp: stamp(), style: self.style, level: self.level, text: self.text[r.clone()].to_vec(), looks: self.looks[r].to_vec() }
    }

    fn insert(&mut self, at: usize, text: &[u16], looks: &[Look]) {
        self.text.splice(at..at, text.iter().copied());
        self.looks.splice(at..at, looks.iter().copied());
        self.stamp = stamp();
    }

    fn remove(&mut self, r: Range<usize>) {
        self.text.drain(r.clone());
        self.looks.drain(r);
        self.stamp = stamp();
    }

    fn append(&mut self, other: &Self) {
        self.insert(self.len(), &other.text, &other.looks);
    }

    /// Pieces that look the same.
    pub fn runs(&self) -> Vec<(Range<usize>, Look)> {
        let mut out: Vec<(Range<usize>, Look)> = Vec::new();
        for (i, look) in self.looks.iter().enumerate() {
            match out.last_mut() {
                Some((range, last)) if last == look => range.end = i + 1,
                _ => out.push((i..i + 1, *look)),
            }
        }
        out
    }

    pub fn look(&self, at: usize) -> Look {
        self.looks.get(at).copied().unwrap_or_default()
    }

    /// Where the character before a position begins, with everything that goes on it.
    pub fn before(&self, at: usize) -> usize {
        let mut i = at.min(self.len());
        loop {
            if i == 0 {
                return 0;
            }
            i -= 1;
            if (0xDC00..0xE000).contains(&self.text[i]) && i > 0 {
                i -= 1;
            }
            // Accents, tones of skin and what joins two pictures belong to the one before.
            let joined = i > 0 && self.text[i - 1] == 0x200D;
            if !is_added(&self.text[i..]) && !joined {
                return i;
            }
            if joined {
                i -= 1;
            }
        }
    }

    pub fn after(&self, at: usize) -> usize {
        let mut i = (at + 1).min(self.len());
        while i < self.len() && self.before(i + 1).max(self.before(i)) < i && self.before(i + 1) <= at {
            i += 1;
        }
        if i < self.len() && (0xDC00..0xE000).contains(&self.text[i]) {
            i += 1;
        }
        i
    }

    fn kind(&self, i: usize) -> u8 {
        match char::from_u32(self.text[i] as u32) {
            Some(c) if c.is_whitespace() => 0,
            Some(c) if c.is_alphanumeric() || c == '_' => 1,
            // Halves of a pair are pictures, or letters of other languages.
            None => 1,
            _ => 2,
        }
    }

    /// Where the word before a position begins.
    pub fn word_before(&self, at: usize) -> usize {
        let mut i = at.min(self.len());
        while i > 0 && self.kind(i - 1) == 0 {
            i -= 1;
        }
        if i > 0 {
            let kind = self.kind(i - 1);
            while i > 0 && self.kind(i - 1) == kind {
                i -= 1;
            }
        }
        i
    }

    pub fn word_after(&self, at: usize) -> usize {
        let mut i = at.min(self.len());
        if i < self.len() {
            let kind = self.kind(i);
            while i < self.len() && self.kind(i) == kind && kind != 0 {
                i += 1;
            }
        }
        while i < self.len() && self.kind(i) == 0 {
            i += 1;
        }
        i
    }

    pub fn word_at(&self, at: usize) -> Range<usize> {
        if self.is_empty() {
            return 0..0;
        }
        let i = at.min(self.len() - 1);
        let kind = self.kind(i);
        let (mut from, mut to) = (i, i + 1);
        while from > 0 && self.kind(from - 1) == kind {
            from -= 1;
        }
        while to < self.len() && self.kind(to) == kind {
            to += 1;
        }
        from..to
    }

    /// Web addresses written as they are, which are links without anybody saying so.
    pub fn addresses(&self) -> Vec<(Range<usize>, String)> {
        let text = &self.text;
        let mut out = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let start = i;
            while i < text.len() && self.kind(i) != 0 {
                i += 1;
            }
            let word = String::from_utf16_lossy(&text[start..i]);
            let clean = word.trim_end_matches(['.', ',', ';', ':', ')', ']', '!', '?', '"', '\'', '»']);
            let lower = clean.to_lowercase();
            let web = ["http://", "https://"].iter().any(|p| lower.strip_prefix(p).is_some_and(|r| r.contains('.') || r.starts_with("localhost")));
            let bare = lower.starts_with("www.") && lower.matches('.').count() > 1;
            if web || bare {
                let units = clean.encode_utf16().count();
                out.push((start..start + units, if web { clean.to_owned() } else { format!("https://{clean}") }));
            }
            i += 1;
        }
        out
    }

    /// Words that begin with `#`.
    pub fn tags(&self) -> Vec<(Range<usize>, String)> {
        let text = &self.text;
        let mut out = Vec::new();
        for i in 0..text.len() {
            let begins = text[i] == b'#' as u16 && (i == 0 || self.kind(i - 1) == 0 || text[i - 1] == b'(' as u16);
            if !begins {
                continue;
            }
            let mut end = i + 1;
            while end < text.len() && (self.kind(end) == 1 || text[end] == b'-' as u16) {
                end += 1;
            }
            let name = String::from_utf16_lossy(&text[i + 1..end]);
            // A number is not one: it may be the first of something.
            if name.chars().any(char::is_alphabetic) {
                out.push((i..end, name));
            }
        }
        out
    }

    fn to_json(&self) -> Value {
        let looks: Vec<Value> = self
            .runs()
            .into_iter()
            .filter(|(_, l)| *l != Look::default())
            .map(|(r, l)| {
                let mut say = String::new();
                for (on, c) in [(l.bold, 'b'), (l.italic, 'i'), (l.underline, 'u'), (l.strike, 's')] {
                    if on {
                        say.push(c);
                    }
                }
                json!([r.start, r.len(), say, l.mark, l.link])
            })
            .collect();
        let mut out = json!({ "style": self.style.name(), "text": self.string() });
        if self.level > 0 {
            out["level"] = json!(self.level);
        }
        if !looks.is_empty() {
            out["looks"] = json!(looks);
        }
        out
    }

    fn from_json(v: &Value) -> Self {
        let mut line = Self::new(Style::named(v["style"].as_str().unwrap_or_default()), v["text"].as_str().unwrap_or_default());
        line.level = v["level"].as_u64().unwrap_or(0).min(MOST_LEVELS as u64) as u8;
        for look in v["looks"].as_array().into_iter().flatten() {
            let (start, long) = (look[0].as_u64().unwrap_or(0) as usize, look[1].as_u64().unwrap_or(0) as usize);
            let say = look[2].as_str().unwrap_or_default();
            let new = Look {
                bold: say.contains('b'),
                italic: say.contains('i'),
                underline: say.contains('u'),
                strike: say.contains('s'),
                mark: look[3].as_u64().unwrap_or(0) as u8,
                link: look[4].as_u64().unwrap_or(0) as u16,
            };
            let end = start.saturating_add(long).min(line.len());
            line.looks.get_mut(start.min(end)..end).into_iter().flatten().for_each(|l| *l = new);
        }
        line
    }
}

fn is_added(text: &[u16]) -> bool {
    let first = text[0];
    let tone = text.len() > 1 && first == 0xD83C && (0xDFFB..=0xDFFF).contains(&text[1]);
    (0x300..0x370).contains(&first) || (0xFE00..=0xFE0F).contains(&first) || first == 0x200D || (0x20D0..0x2100).contains(&first) || tone
}

const MOST_LEVELS: u8 = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub columns: usize,
    /// Row after row.
    pub cells: Vec<Line>,
}

impl Table {
    pub fn new(rows: usize, columns: usize) -> Self {
        Self { columns, cells: (0..rows * columns).map(|_| Line::new(Style::Body, "")).collect() }
    }

    pub fn rows(&self) -> usize {
        self.cells.len() / self.columns.max(1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Line(Line),
    Table(Table),
    /// Its file, its size, and how much of the width it takes, from 0 to 1.
    Picture(String, (u32, u32), f32),
    File(String),
}

impl Block {
    fn is_object(&self) -> bool {
        matches!(self, Self::Picture(..) | Self::File(_))
    }
}

/// A point between two characters. Those that are not lines or tables have two: before them and after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place {
    pub block: usize,
    pub cell: usize,
    pub at: usize,
}

impl Place {
    pub fn new(block: usize, at: usize) -> Self {
        Self { block, cell: 0, at }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    /// Where it began, and where the cursor is.
    pub anchor: Place,
    pub head: Place,
}

impl Span {
    pub fn at(place: Place) -> Self {
        Self { anchor: place, head: place }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn ends(&self) -> (Place, Place) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }
}

#[derive(Clone)]
struct Moment {
    blocks: Vec<Rc<Block>>,
    links: Vec<String>,
    span: Span,
}

/// Things that are undone together when they come one after another.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Writing,
    Deleting,
    Other,
}

pub struct Document {
    blocks: Vec<Rc<Block>>,
    links: Vec<String>,
    pub span: Span,
    before: Vec<Moment>,
    after: Vec<Moment>,
    doing: Option<(Doing, Instant)>,
    /// How what is written next will look, when it has just been chosen.
    pending: Option<Look>,
    /// Goes up with every change.
    pub version: u64,
}

const MOST_MOMENTS: usize = 300;

impl Default for Document {
    fn default() -> Self {
        Self::of(vec![Block::Line(Line::new(Style::Title, ""))], Vec::new())
    }
}

impl Document {
    fn of(blocks: Vec<Block>, links: Vec<String>) -> Self {
        let mut document = Self {
            blocks: blocks.into_iter().map(Rc::new).collect(),
            links,
            span: Span::default(),
            before: Vec::new(),
            after: Vec::new(),
            doing: None,
            pending: None,
            version: 0,
        };
        document.settle();
        document
    }

    pub fn blocks(&self) -> &[Rc<Block>] {
        &self.blocks
    }

    pub fn link(&self, look: Look) -> Option<&str> {
        self.links.get((look.link as usize).checked_sub(1)?).map(String::as_str)
    }

    /// There is always somewhere to write.
    fn settle(&mut self) {
        if !self.blocks.iter().any(|b| matches!(**b, Block::Line(_))) {
            self.blocks.push(Rc::new(Block::Line(Line::new(if self.blocks.is_empty() { Style::Title } else { Style::Body }, ""))));
        }
        self.span = Span { anchor: self.within(self.span.anchor), head: self.within(self.span.head) };
    }

    /// The nearest place that exists.
    pub fn within(&self, p: Place) -> Place {
        let block = p.block.min(self.blocks.len().saturating_sub(1));
        if p.block > block {
            return self.end_of(block);
        }
        match &*self.blocks[block] {
            Block::Line(line) => Place { block, cell: 0, at: p.at.min(line.len()) },
            Block::Table(t) => {
                let cell = p.cell.min(t.cells.len().saturating_sub(1));
                Place { block, cell, at: p.at.min(t.cells[cell].len()) }
            }
            _ => Place { block, cell: 0, at: p.at.min(1) },
        }
    }

    pub fn start_of(&self, block: usize) -> Place {
        Place::new(block, 0)
    }

    pub fn end_of(&self, block: usize) -> Place {
        match &*self.blocks[block] {
            Block::Line(line) => Place::new(block, line.len()),
            Block::Table(t) => Place { block, cell: t.cells.len() - 1, at: t.cells.last().map_or(0, Line::len) },
            _ => Place::new(block, 1),
        }
    }

    pub fn end(&self) -> Place {
        self.end_of(self.blocks.len() - 1)
    }

    pub fn line(&self, p: Place) -> Option<&Line> {
        match &**self.blocks.get(p.block)? {
            Block::Line(line) => Some(line),
            Block::Table(t) => t.cells.get(p.cell),
            _ => None,
        }
    }

    fn line_mut(&mut self, p: Place) -> Option<&mut Line> {
        match Rc::make_mut(self.blocks.get_mut(p.block)?) {
            Block::Line(line) => Some(line),
            Block::Table(t) => t.cells.get_mut(p.cell),
            _ => None,
        }
    }

    pub fn table(&self, p: Place) -> Option<&Table> {
        match &**self.blocks.get(p.block)? {
            Block::Table(t) => Some(t),
            _ => None,
        }
    }

    // Going back and forth in time.

    fn moment(&self) -> Moment {
        Moment { blocks: self.blocks.clone(), links: self.links.clone(), span: self.span }
    }

    /// Before each change.
    fn note(&mut self, doing: Doing) {
        const TOGETHER: u128 = 1500;
        let same = doing != Doing::Other && self.doing.is_some_and(|(d, t)| d == doing && t.elapsed().as_millis() < TOGETHER);
        if !same {
            self.before.push(self.moment());
            let extra = self.before.len().saturating_sub(MOST_MOMENTS);
            self.before.drain(..extra);
        }
        self.after.clear();
        self.doing = Some((doing, Instant::now()));
        self.version += 1;
    }

    fn jump(&mut self, to: Moment) -> Moment {
        let now = self.moment();
        (self.blocks, self.links, self.span) = (to.blocks, to.links, to.span);
        self.doing = None;
        self.pending = None;
        self.version += 1;
        now
    }

    pub fn undo(&mut self) -> bool {
        let Some(last) = self.before.pop() else { return false };
        let now = self.jump(last);
        self.after.push(now);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.after.pop() else { return false };
        let now = self.jump(next);
        self.before.push(now);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.before.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.after.is_empty()
    }

    // The cursor.

    /// What comes next is another thing, and not more of the same.
    pub fn go(&mut self, to: Place, extend: bool) {
        let to = self.within(to);
        self.span = if extend { Span { head: to, ..self.span } } else { Span::at(to) };
        self.doing = None;
        self.pending = None;
    }

    pub fn left(&self, p: Place, word: bool) -> Place {
        if let Some(line) = self.line(p)
            && p.at > 0
        {
            return Place { at: if word { line.word_before(p.at) } else { line.before(p.at) }, ..p };
        }
        if self.line(p).is_none() && p.at == 1 {
            return Place { at: 0, ..p };
        }
        if self.table(p).is_some() && p.cell > 0 {
            let cell = p.cell - 1;
            return self.within(Place { cell, at: usize::MAX, ..p });
        }
        if p.block > 0 { self.end_of(p.block - 1) } else { p }
    }

    pub fn right(&self, p: Place, word: bool) -> Place {
        if let Some(line) = self.line(p)
            && p.at < line.len()
        {
            return Place { at: if word { line.word_after(p.at) } else { line.after(p.at) }, ..p };
        }
        if self.line(p).is_none() && p.at == 0 {
            return Place { at: 1, ..p };
        }
        if self.table(p).is_some_and(|t| p.cell + 1 < t.cells.len()) {
            return Place { cell: p.cell + 1, at: 0, ..p };
        }
        if p.block + 1 < self.blocks.len() { self.start_of(p.block + 1) } else { p }
    }

    pub fn select_all(&mut self) {
        // In a table, first its cell.
        let head = self.span.head;
        if self.table(head).is_some() {
            let cell = Span { anchor: Place { at: 0, ..head }, head: self.within(Place { at: usize::MAX, ..head }) };
            if self.span != cell && !cell.is_empty() {
                self.span = cell;
                return;
            }
        }
        self.span = Span { anchor: Place::default(), head: self.end() };
    }

    /// The lines that are chosen, or the one of the cursor.
    fn chosen(&self) -> Vec<Place> {
        let (a, b) = self.span.ends();
        let mut out = Vec::new();
        for (block, what) in self.blocks.iter().enumerate().take(b.block + 1).skip(a.block) {
            match &**what {
                // One that is only touched at its beginning is not chosen.
                Block::Line(_) if block > a.block && block == b.block && b.at == 0 => {}
                Block::Line(_) => out.push(Place::new(block, 0)),
                Block::Table(t) => {
                    let first = if block == a.block { a.cell } else { 0 };
                    let last = if block == b.block { b.cell } else { t.cells.len() - 1 };
                    out.extend((first..=last).map(|cell| Place { block, cell, at: 0 }));
                }
                _ => {}
            }
        }
        out
    }

    /// The part of a line that is chosen.
    pub fn part_of(&self, p: Place) -> Range<usize> {
        let (a, b) = self.span.ends();
        let long = self.line(p).map_or(1, Line::len);
        let here = |q: Place| (q.block, q.cell) == (p.block, p.cell);
        let this = (p.block, p.cell);
        if this < (a.block, a.cell) || this > (b.block, b.cell) {
            return 0..0;
        }
        (if here(a) { a.at } else { 0 })..(if here(b) { b.at } else { long })
    }

    // Changing.

    /// Takes out what is chosen. Returns whether there was anything.
    fn cut(&mut self) -> bool {
        let (mut a, mut b) = self.span.ends();
        if a == b {
            return false;
        }
        if a.block == b.block {
            match self.table(a).map(|t| t.cells.len()) {
                Some(_) if a.cell != b.cell => {
                    // Several cells are emptied, and the table stays.
                    for cell in a.cell..=b.cell {
                        if let Some(line) = self.line_mut(Place { cell, ..a }) {
                            line.remove(0..line.len());
                        }
                    }
                    a.at = 0;
                }
                _ => match self.line_mut(a) {
                    Some(line) => line.remove(a.at..b.at),
                    None => {
                        self.blocks[a.block] = Rc::new(Block::Line(Line::new(Style::Body, "")));
                        a.at = 0;
                    }
                },
            }
            self.span = Span::at(a);
            self.settle();
            return true;
        }
        // A table that is only partly inside goes whole.
        let whole = |document: &Self, p: Place| document.table(p).is_some();
        let keep_first = if whole(self, a) {
            a = self.start_of(a.block);
            false
        } else {
            self.line(a).is_some() || a.at == 1
        };
        let keep_last = if whole(self, b) {
            b = self.end_of(b.block);
            false
        } else {
            self.line(b).is_some() || b.at == 0
        };
        let rest = match (&*self.blocks[b.block], keep_last) {
            (Block::Line(line), _) => Some(line.slice(b.at..line.len())),
            _ => None,
        };
        let object_after = keep_last && self.blocks[b.block].is_object();
        let from = if keep_first { a.block + 1 } else { a.block };
        let to = if object_after { b.block } else { b.block + 1 };
        self.blocks.drain(from..to);
        match (self.line_mut(a).filter(|_| keep_first), rest) {
            (Some(line), rest) => {
                let end = line.len();
                line.remove(a.at..end);
                if let Some(rest) = rest {
                    line.append(&rest);
                }
                self.span = Span::at(a);
            }
            (None, Some(mut rest)) => {
                rest.stamp = stamp();
                self.blocks.insert(from, Rc::new(Block::Line(rest)));
                self.span = Span::at(Place::new(from, 0));
            }
            (None, None) => {
                // Nothing to write in was left there.
                self.blocks.insert(from, Rc::new(Block::Line(Line::new(Style::Body, ""))));
                self.span = Span::at(Place::new(from, 0));
            }
        }
        self.settle();
        true
    }

    pub fn delete_chosen(&mut self) -> bool {
        if self.span.is_empty() {
            return false;
        }
        self.note(Doing::Other);
        self.cut()
    }

    /// How something written at the cursor looks: as what is before it.
    pub fn look_here(&self) -> Look {
        if let Some(look) = self.pending {
            return look;
        }
        let (a, _) = self.span.ends();
        let Some(line) = self.line(a) else { return Look::default() };
        let look = if self.span.is_empty() && a.at > 0 { line.look(a.at - 1) } else { line.look(a.at) };
        // At its end a link is over.
        let over = self.span.is_empty() && look.link > 0 && line.look(a.at).link != look.link;
        if over { Look { link: 0, underline: false, ..look } } else { look }
    }

    pub fn style_here(&self) -> Style {
        self.line(self.span.ends().0).map_or(Style::Body, |l| l.style)
    }

    /// Writes at the cursor. New lines are new lines of the note.
    pub fn write(&mut self, text: &str) {
        let look = self.look_here();
        let typing = text.chars().count() == 1 && text != "\n";
        self.note(if typing && self.span.is_empty() { Doing::Writing } else { Doing::Other });
        self.cut();
        self.put(text, look);
        self.pending = None;
        if text == " " {
            self.shortcut();
        }
    }

    fn put(&mut self, text: &str, look: Look) {
        let head = self.span.head;
        if self.line(head).is_none() {
            // Beside a picture: a line of its own.
            let at = head.block + head.at;
            self.blocks.insert(at, Rc::new(Block::Line(Line::new(Style::Body, ""))));
            self.span = Span::at(Place::new(at, 0));
        }
        let in_table = self.table(self.span.head).is_some();
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        for (i, piece) in text.split('\n').enumerate() {
            if i > 0 && !in_table {
                self.split();
            }
            let piece = if i > 0 && in_table { format!("\n{piece}") } else { piece.to_owned() };
            let units: Vec<u16> = piece.encode_utf16().filter(|u| *u >= 32 || *u == 9 || *u == 10).collect();
            let head = self.span.head;
            if let Some(line) = self.line_mut(head) {
                line.insert(head.at, &units, &vec![look; units.len()]);
                self.span = Span::at(Place { at: head.at + units.len(), ..head });
            }
        }
    }

    /// `* `, `1. ` and the like at the beginning of a line say what it is.
    fn shortcut(&mut self) {
        let head = self.span.head;
        let Some(line) = self.line(head).filter(|l| l.style == Style::Body && self.table(head).is_none()) else { return };
        let begins = String::from_utf16_lossy(&line.text[..head.at]);
        let style = match begins.as_str() {
            "* " | "• " => Style::Bullet,
            "- " | "– " => Style::Dash,
            "1. " | "1) " => Style::Number,
            "[] " | "[ ] " => Style::Check(false),
            "[x] " | "[X] " => Style::Check(true),
            "# " => Style::Title,
            "## " => Style::Heading,
            "### " => Style::Subheading,
            "> " => Style::Quote,
            _ => return,
        };
        // On its own, so that it can be undone and the signs stay.
        self.doing = None;
        self.note(Doing::Other);
        if let Some(line) = self.line_mut(head) {
            line.remove(0..head.at);
            line.style = style;
            self.span = Span::at(Place { at: 0, ..head });
        }
    }

    /// Cuts the line in two at the cursor.
    fn split(&mut self) {
        let head = self.span.head;
        let Some(line) = self.line_mut(head) else { return };
        let mut rest = line.slice(head.at..line.len());
        line.remove(head.at..line.len());
        rest.style = match line.style {
            Style::Title | Style::Heading | Style::Subheading if rest.is_empty() => Style::Body,
            Style::Check(_) => Style::Check(false),
            style => style,
        };
        self.blocks.insert(head.block + 1, Rc::new(Block::Line(rest)));
        self.span = Span::at(Place::new(head.block + 1, 0));
    }

    /// The Enter key.
    pub fn enter(&mut self) {
        self.note(Doing::Other);
        self.cut();
        self.pending = None;
        let head = self.span.head;
        if let Some(table) = self.table(head) {
            // The cell below, in a new row after the last.
            let (columns, cell) = (table.columns, head.cell + table.columns);
            if cell >= table.cells.len() {
                self.grow(head.block, table.rows(), true);
            }
            self.span = Span::at(Place { block: head.block, cell: cell.max(columns), at: 0 });
            return;
        }
        if self.line(head).is_none() {
            let at = head.block + head.at;
            self.blocks.insert(at, Rc::new(Block::Line(Line::new(Style::Body, ""))));
            // Before it, the cursor stays with the picture.
            self.span = Span::at(if head.at == 0 { Place::new(at + 1, 0) } else { Place::new(at, 0) });
            return;
        }
        let empty_list = self.line(head).is_some_and(|l| l.is_empty() && (l.style.is_list() || l.style == Style::Quote));
        if empty_list {
            // Twice in a list goes out of it, one level at a time.
            if let Some(line) = self.line_mut(head) {
                if line.level > 0 { line.level -= 1 } else { line.style = Style::Body }
                line.stamp = stamp();
            }
            return;
        }
        self.split();
    }

    pub fn back(&mut self, word: bool) {
        self.delete(word, false);
    }

    pub fn forward(&mut self, word: bool) {
        self.delete(word, true);
    }

    fn delete(&mut self, word: bool, forward: bool) {
        if !self.span.is_empty() {
            self.note(Doing::Other);
            self.cut();
            return;
        }
        let head = self.span.head;
        let edge = match self.line(head) {
            Some(line) => if forward { head.at == line.len() } else { head.at == 0 },
            None => (head.at == 1) == forward,
        };
        if !edge {
            let other = if forward { self.right(head, word) } else { self.left(head, word) };
            self.note(Doing::Deleting);
            self.span = Span { anchor: other, head };
            self.cut();
            return;
        }
        if self.table(head).is_some() {
            return;
        }
        let special = self.line(head).is_some_and(|l| l.style.is_list() || l.style == Style::Quote);
        if !forward && special {
            self.note(Doing::Other);
            if let Some(line) = self.line_mut(head) {
                if line.level > 0 { line.level -= 1 } else { line.style = Style::Body }
                line.stamp = stamp();
            }
            return;
        }
        let other = if forward { head.block + 1 } else { head.block.wrapping_sub(1) };
        let Some(next) = self.blocks.get(other) else { return };
        let empty = self.line(head).is_some_and(Line::is_empty) && self.blocks.len() > 1;
        match &**next {
            Block::Line(_) => {
                self.note(Doing::Deleting);
                let (a, b) = if forward { (head, self.start_of(other)) } else { (self.end_of(other), head) };
                // An empty line gives way to the other with its style.
                let gives_way = !forward && matches!(&*self.blocks[other], Block::Line(l) if l.is_empty());
                let style = self.line(head).map(|l| (l.style, l.level));
                self.span = Span { anchor: a, head: b };
                self.cut();
                if gives_way
                    && let (Some((style, level)), Some(line)) = (style, self.line_mut(a))
                {
                    (line.style, line.level, line.stamp) = (style, level, stamp());
                }
            }
            _ if empty => {
                self.note(Doing::Deleting);
                self.blocks.remove(head.block);
                let other = if forward { head.block } else { other };
                self.span = Span::at(if forward { self.start_of(other) } else { self.end_of(other) });
                self.settle();
            }
            Block::Table(_) => self.span = Span::at(if forward { self.start_of(other) } else { self.end_of(other) }),
            _ => {
                self.note(Doing::Deleting);
                self.blocks.remove(other);
                self.span = Span::at(if forward { head } else { Place::new(other, 0) });
                self.settle();
            }
        }
    }

    /// Gives what is chosen a style. A list that already is one stops being it.
    pub fn set_style(&mut self, style: Style) {
        self.note(Doing::Other);
        let chosen: Vec<Place> = self.chosen().into_iter().filter(|p| self.table(*p).is_none()).collect();
        let same = |s: Style| s == style || matches!((s, style), (Style::Check(_), Style::Check(_)));
        let all = chosen.iter().all(|p| self.line(*p).is_some_and(|l| same(l.style)));
        let style = if all && (style.is_list() || matches!(style, Style::Quote | Style::Mono)) { Style::Body } else { style };
        for p in chosen {
            if let Some(line) = self.line_mut(p) {
                line.style = style;
                if !style.is_list() {
                    line.level = 0;
                }
                line.stamp = stamp();
            }
        }
    }

    /// Changes how what is chosen looks or, without anything, what is written next.
    pub fn set_look(&mut self, change: impl Fn(&mut Look)) {
        if self.span.is_empty() {
            let mut look = self.look_here();
            change(&mut look);
            self.pending = Some(look);
            return;
        }
        self.note(Doing::Other);
        for p in self.chosen() {
            let part = self.part_of(p);
            if let Some(line) = self.line_mut(p) {
                line.looks[part].iter_mut().for_each(&change);
                line.stamp = stamp();
            }
        }
    }

    /// Whether all that is chosen has something.
    pub fn all_look(&self, has: impl Fn(&Look) -> bool) -> bool {
        if self.span.is_empty() {
            return has(&self.look_here());
        }
        let mut any = false;
        for p in self.chosen() {
            let part = self.part_of(p);
            let Some(line) = self.line(p) else { continue };
            any |= !part.is_empty();
            if !line.looks[part].iter().all(&has) {
                return false;
            }
        }
        any
    }

    /// Turns what is chosen into a link, or writes one. An empty address takes it out.
    pub fn set_link(&mut self, address: &str, text: &str) {
        let link = if address.is_empty() {
            0
        } else {
            let known = self.links.iter().position(|l| l == address);
            let at = known.unwrap_or_else(|| {
                self.links.push(address.to_owned());
                self.links.len() - 1
            });
            at as u16 + 1
        };
        if self.span.is_empty() && link > 0 {
            self.note(Doing::Other);
            let look = Look { link, ..self.look_here() };
            self.put(text, look);
            self.pending = Some(Look { link: 0, ..look });
            return;
        }
        self.set_look(|l| l.link = link);
    }

    /// The whole link at a place.
    pub fn link_at(&self, p: Place) -> Option<(Range<usize>, String)> {
        let line = self.line(p)?;
        let look = line.look(p.at);
        if let Some(address) = self.link(look) {
            let (mut from, mut to) = (p.at, p.at);
            while from > 0 && line.look(from - 1).link == look.link {
                from -= 1;
            }
            while to < line.len() && line.look(to).link == look.link {
                to += 1;
            }
            return Some((from..to, address.to_owned()));
        }
        line.addresses().into_iter().find(|(r, _)| r.contains(&p.at))
    }

    /// The Tab key. Returns whether it was for something.
    pub fn tab(&mut self, back: bool) -> bool {
        let head = self.span.head;
        if let Some(table) = self.table(head) {
            let (count, rows) = (table.cells.len(), table.rows());
            if back {
                if head.cell > 0 {
                    self.go(Place { cell: head.cell - 1, at: usize::MAX, ..head }, false);
                }
            } else {
                if head.cell + 1 == count {
                    self.note(Doing::Other);
                    self.grow(head.block, rows, true);
                }
                self.go(Place { cell: head.cell + 1, at: 0, ..head }, false);
            }
            return true;
        }
        let chosen = self.chosen();
        if chosen.iter().any(|p| self.line(*p).is_some_and(|l| l.style.is_list())) {
            self.note(Doing::Other);
            for p in chosen {
                if let Some(line) = self.line_mut(p)
                    && line.style.is_list()
                {
                    line.level = if back { line.level.saturating_sub(1) } else { (line.level + 1).min(MOST_LEVELS) };
                    line.stamp = stamp();
                }
            }
            return true;
        }
        if !back {
            self.write("\t");
        }
        !back
    }

    /// Marks a line as done, or as not done. What hangs from it goes along.
    pub fn check(&mut self, block: usize) {
        let Some(Block::Line(Line { style: Style::Check(done), level, .. })) = self.blocks.get(block).map(|b| &**b) else { return };
        let (done, level) = (!*done, *level);
        self.note(Doing::Other);
        for i in block..self.blocks.len() {
            let Some(line) = self.line_mut(Place::new(i, 0)) else { break };
            let hangs = i == block || (matches!(line.style, Style::Check(_)) && line.level > level);
            if !hangs {
                break;
            }
            line.style = Style::Check(done);
            line.stamp = stamp();
        }
    }

    /// Those that are done go after the others, each list on its own.
    pub fn sort_checks(&mut self) {
        self.note(Doing::Other);
        let is_check = |b: &Rc<Block>| matches!(&**b, Block::Line(l) if matches!(l.style, Style::Check(_)));
        let mut i = 0;
        while i < self.blocks.len() {
            if !is_check(&self.blocks[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < self.blocks.len() && is_check(&self.blocks[i]) {
                i += 1;
            }
            // Families: one of the first level and what hangs from it.
            let mut families: Vec<Vec<Rc<Block>>> = Vec::new();
            for b in &self.blocks[start..i] {
                let Block::Line(l) = &**b else { continue };
                match families.last_mut() {
                    Some(last) if l.level > 0 => last.push(b.clone()),
                    _ => families.push(vec![b.clone()]),
                }
            }
            let done = |f: &Vec<Rc<Block>>| matches!(&*f[0], Block::Line(l) if l.style == Style::Check(true));
            families.sort_by_key(done);
            let sorted: Vec<Rc<Block>> = families.into_iter().flatten().collect();
            self.blocks.splice(start..i, sorted);
        }
        self.settle();
    }

    /// Takes the chosen lines over the one before, or under the next.
    pub fn move_lines(&mut self, down: bool) {
        let (a, b) = self.span.ends();
        let (first, last) = (a.block, b.block);
        if (down && last + 1 >= self.blocks.len()) || (!down && first == 0) {
            return;
        }
        self.note(Doing::Other);
        if down {
            self.blocks[first..=last + 1].rotate_right(1);
        } else {
            self.blocks[first - 1..=last].rotate_left(1);
        }
        let by = |p: Place| Place { block: if down { p.block + 1 } else { p.block - 1 }, ..p };
        self.span = Span { anchor: by(self.span.anchor), head: by(self.span.head) };
    }

    // Things that are not text.

    pub fn insert_block(&mut self, block: Block) {
        self.note(Doing::Other);
        self.cut();
        let head = self.span.head;
        let table = matches!(block, Block::Table(_));
        let empty = self.line(head).is_some_and(Line::is_empty) && self.table(head).is_none();
        let at = if empty {
            self.blocks.remove(head.block);
            head.block
        } else if self.line(head).is_some() && self.table(head).is_none() && head.at > 0 {
            let end = self.line(head).is_some_and(|l| head.at < l.len());
            if end {
                self.split();
            }
            head.block + 1
        } else {
            head.block + (self.table(head).is_some() || head.at > 0) as usize
        };
        self.blocks.insert(at, Rc::new(block));
        // And somewhere to go on writing.
        if !matches!(self.blocks.get(at + 1).map(|b| &**b), Some(Block::Line(_))) {
            self.blocks.insert(at + 1, Rc::new(Block::Line(Line::new(Style::Body, ""))));
        }
        self.span = Span::at(if table { Place::new(at, 0) } else { Place::new(at + 1, 0) });
    }

    /// Another row or column, before the one with a number.
    fn grow(&mut self, block: usize, at: usize, row: bool) {
        if let Some(Block::Table(t)) = self.blocks.get_mut(block).map(Rc::make_mut) {
            if row {
                let from = at * t.columns;
                t.cells.splice(from..from, (0..t.columns).map(|_| Line::new(Style::Body, "")));
            } else {
                for r in (0..t.rows()).rev() {
                    t.cells.insert(r * t.columns + at, Line::new(Style::Body, ""));
                }
                t.columns += 1;
            }
        }
    }

    pub fn add_to_table(&mut self, row: bool, after: bool) {
        let head = self.span.head;
        let Some(table) = self.table(head) else { return };
        let (r, c) = (head.cell / table.columns, head.cell % table.columns);
        let columns = table.columns;
        self.note(Doing::Other);
        let at = if row { r } else { c } + after as usize;
        self.grow(head.block, at, row);
        let columns = if row { columns } else { columns + 1 };
        let (r, c) = if row { (at, c) } else { (r, at) };
        self.span = Span::at(Place { block: head.block, cell: r * columns + c, at: 0 });
    }

    pub fn remove_from_table(&mut self, row: bool) {
        let head = self.span.head;
        let Some(table) = self.table(head) else { return };
        let (r, c, last) = (head.cell / table.columns, head.cell % table.columns, if row { table.rows() == 1 } else { table.columns == 1 });
        self.note(Doing::Other);
        if last {
            self.blocks[head.block] = Rc::new(Block::Line(Line::new(Style::Body, "")));
            self.span = Span::at(Place::new(head.block, 0));
            return;
        }
        if let Block::Table(t) = Rc::make_mut(&mut self.blocks[head.block]) {
            if row {
                t.cells.drain(r * t.columns..(r + 1) * t.columns);
            } else {
                let columns = t.columns;
                let mut i = 0;
                t.cells.retain(|_| {
                    i += 1;
                    (i - 1) % columns != c
                });
                t.columns -= 1;
            }
        }
        self.settle();
    }

    /// The table of the cursor as text, with a tab between cells.
    pub fn table_to_text(&mut self) {
        let head = self.span.head;
        let Some(table) = self.table(head) else { return };
        let lines: Vec<Rc<Block>> = table
            .cells
            .chunks(table.columns)
            .map(|row| {
                let mut line = Line::new(Style::Body, "");
                for (i, cell) in row.iter().enumerate() {
                    if i > 0 {
                        line.insert(line.len(), &[9], &[Look::default()]);
                    }
                    line.append(cell);
                }
                Rc::new(Block::Line(line))
            })
            .collect();
        self.note(Doing::Other);
        self.blocks.splice(head.block..=head.block, lines);
        self.span = Span::at(Place::new(head.block, 0));
        self.settle();
    }

    pub fn resize_picture(&mut self, block: usize, to: f32, last: bool) {
        if last {
            self.note(Doing::Other);
        }
        if let Some(Block::Picture(_, _, much)) = self.blocks.get_mut(block).map(Rc::make_mut) {
            *much = to.clamp(0.1, 1.0);
        }
    }

    // What it says.

    /// The first line that says something, and what comes after it.
    pub fn summary(&self) -> (String, String) {
        let mut lines = self.blocks.iter().flat_map(|b| match &**b {
            Block::Line(l) => vec![l.string()],
            Block::Table(t) => t.cells.iter().map(Line::string).collect(),
            _ => Vec::new(),
        });
        let mut next = || lines.find(|l| !l.trim().is_empty()).map(|l| l.trim().chars().take(200).collect::<String>()).unwrap_or_default();
        let title = next();
        let rest = [next(), next()].join(" ").trim().to_owned();
        (title, rest)
    }

    pub fn first_picture(&self) -> Option<&str> {
        self.blocks.iter().find_map(|b| match &**b {
            Block::Picture(file, ..) => Some(file.as_str()),
            _ => None,
        })
    }

    pub fn files(&self) -> Vec<String> {
        self.blocks
            .iter()
            .filter_map(|b| match &**b {
                Block::Picture(file, ..) | Block::File(file) => Some(file.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn tags(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for line in self.lines() {
            for (_, tag) in line.1.tags() {
                if !out.iter().any(|t| t.to_lowercase() == tag.to_lowercase()) {
                    out.push(tag);
                }
            }
        }
        out
    }

    /// Every line, also those in tables, with where it is.
    pub fn lines(&self) -> Vec<(Place, &Line)> {
        let mut out = Vec::new();
        for (block, b) in self.blocks.iter().enumerate() {
            match &**b {
                Block::Line(l) => out.push((Place::new(block, 0), l)),
                Block::Table(t) => out.extend(t.cells.iter().enumerate().map(|(cell, l)| (Place { block, cell, at: 0 }, l))),
                _ => {}
            }
        }
        out
    }

    /// Everywhere some words are, without minding capitals or accents.
    pub fn find(&self, words: &str) -> Vec<(Place, usize)> {
        let wanted = plain(&words.encode_utf16().collect::<Vec<_>>());
        if wanted.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (p, line) in self.lines() {
            let text = plain(&line.text);
            let mut from = 0;
            while from + wanted.len() <= text.len() {
                if text[from..].starts_with(&wanted) {
                    out.push((Place { at: from, ..p }, wanted.len()));
                    from += wanted.len();
                } else {
                    from += 1;
                }
            }
        }
        out
    }

    pub fn replace(&mut self, places: &[(Place, usize)], with: &str) {
        if places.is_empty() {
            return;
        }
        self.note(Doing::Other);
        let units: Vec<u16> = with.encode_utf16().collect();
        for (p, long) in places.iter().rev() {
            if let Some(line) = self.line_mut(*p) {
                let look = line.look(p.at);
                line.remove(p.at..p.at + long);
                line.insert(p.at, &units, &vec![look; units.len()]);
            }
        }
        self.settle();
    }

    /// The number of a line in its list.
    pub fn number(&self, block: usize) -> usize {
        let Block::Line(this) = &*self.blocks[block] else { return 1 };
        let mut n = 1;
        for b in self.blocks[..block].iter().rev() {
            match &**b {
                Block::Line(l) if l.level > this.level && l.style.is_list() => {}
                Block::Line(l) if l.level == this.level && l.style == Style::Number => n += 1,
                _ => break,
            }
        }
        n
    }

    // In and out.

    /// What is chosen, as another note.
    pub fn chosen_part(&self) -> Self {
        let (a, b) = self.span.ends();
        let mut out = Vec::new();
        if a.block == b.block && self.table(a).is_some() && a.cell == b.cell {
            if let Some(line) = self.line(a) {
                out.push(Block::Line(line.slice(a.at..b.at)));
            }
            return Self::of(out, self.links.clone());
        }
        for (i, block) in self.blocks.iter().enumerate().take(b.block + 1).skip(a.block) {
            match &**block {
                Block::Line(line) => {
                    let part = self.part_of(Place::new(i, 0));
                    let mut piece = line.slice(part.clone());
                    // A part of a title is only text.
                    if a.block == b.block && part.len() < line.len() {
                        piece.style = Style::Body;
                    }
                    out.push(Block::Line(piece));
                }
                other => {
                    if !other.is_object() || !(i == a.block && a.at == 1 || i == b.block && b.at == 0) {
                        out.push(other.clone());
                    }
                }
            }
        }
        Self::of(out, self.links.clone())
    }

    /// Puts another note where the cursor is.
    pub fn insert_part(&mut self, other: &Self) {
        self.note(Doing::Other);
        self.cut();
        let moved: Vec<u16> = other
            .links
            .iter()
            .map(|l| {
                let at = self.links.iter().position(|k| k == l).unwrap_or_else(|| {
                    self.links.push(l.clone());
                    self.links.len() - 1
                });
                at as u16 + 1
            })
            .collect();
        let fix = |line: &Line| {
            let mut line = line.slice(0..line.len());
            line.looks.iter_mut().filter(|l| l.link > 0).for_each(|l| l.link = moved.get(l.link as usize - 1).copied().unwrap_or(0));
            line
        };
        let head = self.span.head;
        if self.table(head).is_some() || (other.blocks.len() == 1 && self.line(head).is_some()) {
            // Only text, one line after another.
            for (i, (_, line)) in other.lines().into_iter().enumerate() {
                let line = fix(line);
                if i > 0 {
                    self.put(if self.table(head).is_some() { " " } else { "\n" }, Look::default());
                }
                let head = self.span.head;
                let whole = self.line(head).is_some_and(Line::is_empty) && self.table(head).is_none();
                if let Some(here) = self.line_mut(head) {
                    here.insert(head.at, &line.text, &line.looks);
                    if whole && line.style != Style::Body {
                        (here.style, here.level) = (line.style, line.level);
                    }
                    self.span = Span::at(Place { at: head.at + line.len(), ..head });
                }
            }
            return;
        }
        let empty = self.line(head).is_some_and(Line::is_empty);
        let at = if empty {
            self.blocks.remove(head.block);
            head.block
        } else if self.line(head).is_some() {
            if head.at > 0 {
                self.split();
                head.block + 1
            } else {
                head.block
            }
        } else {
            head.block + head.at
        };
        let new: Vec<Rc<Block>> = other
            .blocks
            .iter()
            .map(|b| {
                Rc::new(match &**b {
                    Block::Line(l) => Block::Line(fix(l)),
                    Block::Table(t) => Block::Table(Table { columns: t.columns, cells: t.cells.iter().map(fix).collect() }),
                    other => other.clone(),
                })
            })
            .collect();
        let last = at + new.len() - 1;
        self.blocks.splice(at..at, new);
        self.settle();
        self.span = Span::at(self.end_of(last.min(self.blocks.len() - 1)));
    }

    pub fn to_json(&self) -> Value {
        let blocks: Vec<Value> = self
            .blocks
            .iter()
            .map(|b| match &**b {
                Block::Line(line) => line.to_json(),
                Block::Table(t) => json!({ "table": t.columns, "cells": t.cells.iter().map(Line::to_json).collect::<Vec<_>>() }),
                Block::Picture(file, size, much) => json!({ "picture": file, "size": [size.0, size.1], "width": much }),
                Block::File(file) => json!({ "file": file }),
            })
            .collect();
        json!({ "blocks": blocks, "links": self.links })
    }

    pub fn from_json(v: &Value) -> Self {
        let blocks = v["blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| {
                if let Some(columns) = b["table"].as_u64() {
                    let cells: Vec<Line> = b["cells"].as_array()?.iter().map(Line::from_json).collect();
                    let columns = columns as usize;
                    return (columns > 0 && !cells.is_empty() && cells.len().is_multiple_of(columns)).then_some(Block::Table(Table { columns, cells }));
                }
                if let Some(file) = b["picture"].as_str() {
                    let side = |i: usize| b["size"][i].as_u64().unwrap_or(1).max(1) as u32;
                    return Some(Block::Picture(file.to_owned(), (side(0), side(1)), b["width"].as_f64().unwrap_or(1.0) as f32));
                }
                if let Some(file) = b["file"].as_str() {
                    return Some(Block::File(file.to_owned()));
                }
                Some(Block::Line(Line::from_json(b)))
            })
            .collect();
        let links = v["links"].as_array().into_iter().flatten().filter_map(|l| Some(l.as_str()?.to_owned())).collect();
        Self::of(blocks, links)
    }

    pub fn to_text(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        for (i, b) in self.blocks.iter().enumerate() {
            out.push(match &**b {
                Block::Line(l) => {
                    let inside = "\t".repeat(l.level as usize);
                    let sign = match l.style {
                        Style::Bullet => "• ".to_owned(),
                        Style::Dash => "– ".to_owned(),
                        Style::Number => format!("{}. ", self.number(i)),
                        Style::Check(done) => if done { "☑ " } else { "☐ " }.to_owned(),
                        _ => String::new(),
                    };
                    format!("{inside}{sign}{}", l.string())
                }
                Block::Table(t) => t.cells.chunks(t.columns).map(|r| r.iter().map(Line::string).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n"),
                Block::Picture(file, ..) | Block::File(file) => format!("[{file}]"),
            });
        }
        out.join("\n")
    }

    /// `folder` is where the pictures are, from the file that is going to be written.
    pub fn to_markdown(&self, folder: &str) -> String {
        let words = |l: &Line| {
            let mut out = String::new();
            for (r, look) in l.runs() {
                let text = String::from_utf16_lossy(&l.text[r]);
                let text = text.replace('\\', "\\\\").replace('*', "\\*").replace('_', "\\_").replace('`', "\\`").replace('\n', "  \n");
                let (before, body) = text.split_at(text.len() - text.trim_start().len());
                let (body, after) = body.split_at(body.trim_end().len());
                if body.is_empty() {
                    out.push_str(&text);
                    continue;
                }
                let mut body = body.to_owned();
                for (on, sign) in [(look.strike, "~~"), (look.mark > 0, "=="), (look.italic, "*"), (look.bold, "**")] {
                    if on {
                        body = format!("{sign}{body}{sign}");
                    }
                }
                if let Some(address) = self.link(look) {
                    body = format!("[{body}]({address})");
                }
                out.push_str(&format!("{before}{body}{after}"));
            }
            out
        };
        let mut out = String::new();
        let mut list = None;
        for (i, b) in self.blocks.iter().enumerate() {
            // Two lists of different kinds are apart, unless one is inside the other.
            let kind = match &**b {
                Block::Line(l) if l.style.is_list() && l.level > 0 => list,
                Block::Line(l) if l.style.is_list() => Some(std::mem::discriminant(&l.style)),
                _ => None,
            };
            if i > 0 && (kind.is_none() || kind != list) {
                out.push('\n');
            }
            list = kind;
            match &**b {
                Block::Line(l) => {
                    let sign = match l.style {
                        Style::Title => "# ".to_owned(),
                        Style::Heading => "## ".to_owned(),
                        Style::Subheading => "### ".to_owned(),
                        Style::Quote => "> ".to_owned(),
                        Style::Bullet | Style::Dash => "- ".to_owned(),
                        Style::Number => format!("{}. ", self.number(i)),
                        Style::Check(done) => format!("- [{}] ", if done { 'x' } else { ' ' }),
                        Style::Mono => {
                            out.push_str(&format!("    {}\n", l.string()));
                            continue;
                        }
                        Style::Body => String::new(),
                    };
                    out.push_str(&format!("{}{sign}{}\n", "    ".repeat(l.level as usize), words(l)));
                }
                Block::Table(t) => {
                    for (n, row) in t.cells.chunks(t.columns).enumerate() {
                        out.push_str(&format!("| {} |\n", row.iter().map(|c| words(c).replace('|', "\\|").replace("  \n", "<br>")).collect::<Vec<_>>().join(" | ")));
                        if n == 0 {
                            out.push_str(&format!("|{}\n", " --- |".repeat(t.columns)));
                        }
                    }
                }
                Block::Picture(file, ..) => out.push_str(&format!("![]({folder}{})\n", file.replace(' ', "%20"))),
                Block::File(file) => out.push_str(&format!("[{file}]({folder}{})\n", file.replace(' ', "%20"))),
            }
        }
        out
    }

    pub fn to_html(&self, picture: impl Fn(&str) -> String) -> String {
        let safe = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
        let words = |l: &Line| {
            let mut out = String::new();
            for (r, look) in l.runs() {
                let mut body = safe(&String::from_utf16_lossy(&l.text[r])).replace('\n', "<br>").replace('\t', "&emsp;");
                for (on, tag) in [(look.bold, "b"), (look.italic, "i"), (look.underline, "u"), (look.strike, "s"), (look.mark > 0, "mark")] {
                    if on {
                        body = format!("<{tag}>{body}</{tag}>");
                    }
                }
                if let Some(address) = self.link(look).filter(|a| a.starts_with("http") || a.starts_with("mailto:")) {
                    body = format!("<a href=\"{}\">{body}</a>", safe(address));
                }
                out.push_str(&body);
            }
            if out.is_empty() { "<br>".into() } else { out }
        };
        let mut out = String::new();
        for (i, b) in self.blocks.iter().enumerate() {
            match &**b {
                Block::Line(l) => {
                    let inside = format!(" style=\"margin-left:{}em\"", l.level as f32 * 1.6);
                    out.push_str(&match l.style {
                        Style::Title => format!("<h1>{}</h1>\n", words(l)),
                        Style::Heading => format!("<h2>{}</h2>\n", words(l)),
                        Style::Subheading => format!("<h3>{}</h3>\n", words(l)),
                        Style::Quote => format!("<blockquote>{}</blockquote>\n", words(l)),
                        Style::Mono => format!("<pre>{}</pre>\n", words(l)),
                        Style::Body => format!("<p>{}</p>\n", words(l)),
                        Style::Bullet => format!("<p class=\"l\"{inside}><span>•</span>{}</p>\n", words(l)),
                        Style::Dash => format!("<p class=\"l\"{inside}><span>–</span>{}</p>\n", words(l)),
                        Style::Number => format!("<p class=\"l\"{inside}><span>{}.</span>{}</p>\n", self.number(i), words(l)),
                        Style::Check(done) => format!("<p class=\"l{}\"{inside}><span>{}</span>{}</p>\n", if done { " d" } else { "" }, if done { "☑" } else { "☐" }, words(l)),
                    });
                }
                Block::Table(t) => {
                    out.push_str("<table>\n");
                    for row in t.cells.chunks(t.columns) {
                        out.push_str(&format!("<tr>{}</tr>\n", row.iter().map(|c| format!("<td>{}</td>", words(c))).collect::<String>()));
                    }
                    out.push_str("</table>\n");
                }
                Block::Picture(file, _, much) => out.push_str(&format!("<p><img src=\"{}\" style=\"width:{:.0}%\"></p>\n", safe(&picture(file)), much * 100.0)),
                Block::File(file) => out.push_str(&format!("<p class=\"f\">{}</p>\n", safe(file))),
            }
        }
        out
    }

    /// A text from elsewhere. What is written with the signs of Markdown gets its style.
    pub fn from_text(text: &str, markdown: bool) -> Self {
        let mut blocks: Vec<Block> = Vec::new();
        let mut table: Vec<Vec<String>> = Vec::new();
        let text = text.trim_start_matches('\u{FEFF}').replace("\r\n", "\n");
        let flush = |table: &mut Vec<Vec<String>>, blocks: &mut Vec<Block>| {
            if let Some(columns) = table.iter().map(Vec::len).max().filter(|c| *c > 0) {
                let cells = table.iter().flat_map(|r| (0..columns).map(|i| Line::new(Style::Body, r.get(i).map_or("", String::as_str)))).collect();
                blocks.push(Block::Table(Table { columns, cells }));
            }
            table.clear();
        };
        let mut code = false;
        for (i, line) in text.split('\n').enumerate() {
            if !markdown {
                blocks.push(Block::Line(Line::new(if i == 0 { Style::Title } else { Style::Body }, line)));
                continue;
            }
            if line.trim_start().starts_with("```") {
                code = !code;
                continue;
            }
            if code {
                blocks.push(Block::Line(Line::new(Style::Mono, line)));
                continue;
            }
            let trimmed = line.trim();
            if trimmed.len() > 1 && trimmed.starts_with('|') && trimmed.ends_with('|') {
                let row: Vec<String> = trimmed[1..trimmed.len() - 1].split('|').map(|c| c.trim().replace("<br>", "\n")).collect();
                if !row.iter().all(|c| !c.is_empty() && c.chars().all(|c| "-: ".contains(c))) {
                    table.push(row);
                }
                continue;
            }
            flush(&mut table, &mut blocks);
            // The empty line between two paragraphs is only a separation.
            if trimmed.is_empty() {
                continue;
            }
            let away = line.len() - line.trim_start().len();
            let level = (line[..away].replace('\t', "    ").len() / 2).min(8);
            let level = (level / 2).max((level > 0 && level < 2) as usize) as u8;
            let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
            let begins = [
                ("# ", Style::Title), ("## ", Style::Heading), ("### ", Style::Subheading), ("#### ", Style::Subheading), ("> ", Style::Quote),
                ("- [ ] ", Style::Check(false)), ("- [x] ", Style::Check(true)), ("- [X] ", Style::Check(true)), ("* [ ] ", Style::Check(false)),
                ("- ", Style::Dash), ("* ", Style::Bullet), ("+ ", Style::Bullet),
            ];
            let (style, rest) = match begins.iter().find_map(|(b, s)| Some((*s, trimmed.strip_prefix(b)?))) {
                Some(found) => found,
                None if digits > 0 && trimmed[digits..].starts_with(". ") => (Style::Number, &trimmed[digits + 2..]),
                None => (Style::Body, trimmed),
            };
            let mut new = marked(rest);
            new.style = style;
            if style.is_list() {
                new.level = level.min(MOST_LEVELS);
            }
            blocks.push(Block::Line(new));
        }
        flush(&mut table, &mut blocks);
        Self::of(blocks, Vec::new())
    }
}

/// A line with the signs of Markdown inside.
fn marked(text: &str) -> Line {
    let mut line = Line::new(Style::Body, "");
    let mut look = Look::default();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let closes = |from: usize, sign: &str| chars[from..].iter().collect::<String>().contains(sign);
    while i < chars.len() {
        let rest: String = chars[i..chars.len().min(i + 2)].iter().collect();
        let sign = ["**", "~~", "==", "__"].into_iter().find(|s| rest == **s);
        if let Some(sign) = sign {
            let on = match sign {
                "~~" => &mut look.strike,
                "==" => {
                    let on = look.mark == 0;
                    if !on || closes(i + 2, sign) {
                        look.mark = on as u8;
                        i += 2;
                        continue;
                    }
                    &mut look.strike
                }
                _ => &mut look.bold,
            };
            if *on || closes(i + 2, sign) {
                *on = !*on;
                i += 2;
                continue;
            }
        } else if matches!(chars[i], '*' | '_') {
            let sign = chars[i];
            // Inside a word it is part of it.
            let word = |j: Option<usize>| j.and_then(|j| chars.get(j)).is_some_and(|c| c.is_alphanumeric());
            let loose = sign == '*' || !(word(i.checked_sub(1)) && word(Some(i + 1)));
            if loose && (look.italic || closes(i + 1, &sign.to_string())) {
                look.italic = !look.italic;
                i += 1;
                continue;
            }
        }
        if chars[i] == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
            i += 1;
        }
        let mut units = [0u16; 2];
        let units = chars[i].encode_utf16(&mut units);
        line.insert(line.len(), units, &vec![look; units.len()]);
        i += 1;
    }
    line
}

/// Without capitals or accents, and as long as it was.
pub fn plain(text: &[u16]) -> Vec<u16> {
    text.iter()
        .map(|u| {
            let Some(c) = char::from_u32(*u as u32) else { return *u };
            let c = c.to_lowercase().next().unwrap_or(c);
            let c = match c {
                'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
                'é' | 'è' | 'ë' | 'ê' => 'e',
                'í' | 'ì' | 'ï' | 'î' => 'i',
                'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
                'ú' | 'ù' | 'ü' | 'û' => 'u',
                'ñ' => 'n',
                'ç' => 'c',
                c => c,
            };
            c as u32 as u16
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line with a letter for its style.
    fn say(d: &Document) -> String {
        let one = |b: &Rc<Block>| match &**b {
            Block::Line(l) => {
                let sign = match l.style {
                    Style::Title => "T",
                    Style::Heading => "H",
                    Style::Subheading => "S",
                    Style::Body => "",
                    Style::Mono => "M",
                    Style::Bullet => "*",
                    Style::Dash => "-",
                    Style::Number => "1",
                    Style::Check(false) => "o",
                    Style::Check(true) => "x",
                    Style::Quote => ">",
                };
                format!("{}{sign}:{}", ".".repeat(l.level as usize), l.string())
            }
            Block::Table(t) => format!("[{}]", t.cells.chunks(t.columns).map(|r| r.iter().map(Line::string).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join("/")),
            Block::Picture(f, ..) | Block::File(f) => format!("<{f}>"),
        };
        d.blocks.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    fn written(keys: &str) -> Document {
        let mut d = Document::default();
        keystrokes(&mut d, keys);
        d
    }

    fn keystrokes(d: &mut Document, keys: &str) {
        for c in keys.chars() {
            match c {
                '\n' => d.enter(),
                '←' => d.back(false),
                '\t' => drop(d.tab(false)),
                c => d.write(&c.to_string()),
            }
        }
    }

    #[test]
    fn a_title_is_followed_by_text() {
        let d = written("Shopping\nMilk\n\nBread");
        assert_eq!(say(&d), "T:Shopping :Milk : :Bread");
        assert_eq!(d.summary(), ("Shopping".into(), "Milk Bread".into()));
    }

    #[test]
    fn lists_begin_go_on_and_end_by_themselves() {
        assert_eq!(say(&written("T\n* one\ntwo\n\nafter")), "T:T *:one *:two :after");
        assert_eq!(say(&written("T\n1. a\nb\n\tc\n\n\nd")), "T:T 1:a 1:b .1:c 1: :d".replace(" 1: ", " "));
        assert_eq!(say(&written("T\n[] buy\nsell")), "T:T o:buy o:sell");
        assert_eq!(say(&written("T\n- x\n\ty\n←")), "T:T -:x .-:y -:");
        // The signs come back by undoing.
        let mut d = written("T\n* ");
        d.undo();
        assert_eq!(say(&d), "T:T :* ");
    }

    #[test]
    fn what_is_deleted_joins_what_is_left() {
        let mut d = written("One\nTwo\nThree");
        d.span = Span { anchor: Place::new(0, 1), head: Place::new(2, 3) };
        d.delete_chosen();
        assert_eq!((say(&d), d.span.head), ("T:Oee".into(), Place::new(0, 1)));
        d.undo();
        assert_eq!(say(&d), "T:One :Two :Three");
        d.go(Place::new(1, 0), false);
        d.back(false);
        assert_eq!(say(&d), "T:OneTwo :Three");
        d.forward(true);
        assert_eq!(say(&d), "T:One :Three");
        d.redo();
        assert_eq!(say(&d), "T:One :Three");
    }

    #[test]
    fn writing_is_undone_all_together() {
        let mut d = written("Hello");
        assert!(d.undo());
        assert_eq!(say(&d), "T:");
        assert!(!d.undo());
        assert!(d.redo());
        assert_eq!(say(&d), "T:Hello");
    }

    #[test]
    fn looks_go_with_the_text() {
        let mut d = written("Hello world");
        d.span = Span { anchor: Place::new(0, 0), head: Place::new(0, 5) };
        d.set_look(|l| l.bold = true);
        assert!(d.all_look(|l| l.bold));
        d.go(Place::new(0, 5), false);
        d.write("!");
        let Block::Line(line) = &*d.blocks[0] else { panic!() };
        assert_eq!(line.runs().iter().map(|(r, l)| (r.clone(), l.bold)).collect::<Vec<_>>(), [(0..6, true), (6..12, false)]);
        // Chosen without anything selected: only for what is written next.
        d.go(Place::new(0, 12), false);
        d.set_look(|l| l.italic = true);
        d.write("?");
        assert!(d.look_here().italic && !d.look_here().bold);
        let back = Document::from_json(&d.to_json());
        assert_eq!(back.blocks, d.blocks);
    }

    #[test]
    fn tables_grow_and_are_walked() {
        let mut d = written("T\n");
        d.insert_block(Block::Table(Table::new(2, 2)));
        keystrokes(&mut d, "a\tb\tc\td\te");
        assert_eq!(say(&d), "T:T [a|b/c|d/e|] :");
        d.add_to_table(false, true);
        d.write("x");
        assert_eq!(say(&d), "T:T [a||b/c||d/e|x|] :");
        d.remove_from_table(true);
        assert_eq!(say(&d), "T:T [a||b/c||d] :");
        d.enter();
        d.go(Place { block: 1, cell: 0, at: 0 }, false);
        d.span.head = Place { block: 1, cell: 2, at: 1 };
        d.delete_chosen();
        assert!(say(&d).starts_with("T:T [||/c||d"), "{}", say(&d));
        d.table_to_text();
        assert!(d.blocks.iter().all(|b| matches!(**b, Block::Line(_))));
    }

    #[test]
    fn a_table_chosen_from_outside_goes_whole() {
        let mut d = written("T\nbefore");
        d.insert_block(Block::Table(Table::new(1, 2)));
        d.go(d.end(), false);
        d.write("after");
        assert_eq!(say(&d), "T:T :before [|] :after");
        d.span = Span { anchor: Place::new(1, 3), head: Place::new(3, 2) };
        d.delete_chosen();
        assert_eq!(say(&d), "T:T :befter");
        d.undo();
        d.span = Span { anchor: Place::new(1, 3), head: Place { block: 2, cell: 1, at: 0 } };
        d.delete_chosen();
        assert_eq!(say(&d), "T:T :bef :after");
    }

    #[test]
    fn pictures_are_one_thing() {
        let mut d = written("T\nab");
        d.go(Place::new(1, 1), false);
        d.insert_block(Block::Picture("p.png".into(), (10, 10), 1.0));
        assert_eq!(say(&d), "T:T :a <p.png> :b");
        assert_eq!(d.span.head, Place::new(3, 0));
        d.back(false);
        assert_eq!(say(&d), "T:T :a :b");
        d.undo();
        // Writing beside it makes a line.
        d.go(Place::new(2, 1), false);
        d.write("x");
        assert_eq!(say(&d), "T:T :a <p.png> :x :b");
        assert_eq!(d.files(), ["p.png"]);
        d.select_all();
        d.delete_chosen();
        assert_eq!(say(&d), "T:");
    }

    #[test]
    fn checks_are_done_with_what_hangs_from_them() {
        let mut d = written("T\n[] a\n\tb\n");
        d.tab(true);
        keystrokes(&mut d, "c");
        assert_eq!(say(&d), "T:T o:a .o:b o:c");
        d.check(1);
        assert_eq!(say(&d), "T:T x:a .x:b o:c");
        d.sort_checks();
        assert_eq!(say(&d), "T:T o:c x:a .x:b");
        d.set_style(Style::Check(false));
        assert!(matches!(&*d.blocks[d.span.head.block], Block::Line(l) if l.style == Style::Body));
    }

    #[test]
    fn links_and_tags_are_seen_in_the_text() {
        let mut d = written("Go to https://velora.dev/x, or www.example.com. #Work #1 (#home-2)");
        let line = d.line(Place::default()).unwrap();
        let found: Vec<String> = line.addresses().into_iter().map(|a| a.1).collect();
        assert_eq!(found, ["https://velora.dev/x", "https://www.example.com"]);
        assert_eq!(d.tags(), ["Work", "home-2"]);
        d.span = Span { anchor: Place::new(0, 0), head: Place::new(0, 2) };
        d.set_link("https://a.b", "");
        assert_eq!(d.link_at(Place::new(0, 1)), Some((0..2, "https://a.b".into())));
        d.go(Place::new(0, 2), false);
        d.write("!");
        assert_eq!(d.link_at(Place::new(0, 2)), None);
    }

    #[test]
    fn words_are_found_without_accents() {
        let mut d = written("Canción\nUna cancion y otra CANCIÓN");
        let found = d.find("canción");
        assert_eq!(found.iter().map(|f| (f.0.block, f.0.at)).collect::<Vec<_>>(), [(0, 0), (1, 4), (1, 19)]);
        d.replace(&found, "nota");
        assert_eq!(say(&d), "T:nota :Una nota y otra nota");
    }

    #[test]
    fn copies_go_to_the_middle_of_another_note() {
        let mut d = written("Title\n* one\ntwo");
        d.span = Span { anchor: Place::new(1, 0), head: Place::new(2, 3) };
        let part = d.chosen_part();
        assert_eq!(say(&part), "*:one *:two");
        let mut other = written("Other\nabcd");
        other.go(Place::new(1, 2), false);
        other.insert_part(&part);
        assert_eq!(say(&other), "T:Other :ab *:one *:two :cd");
        d.span = Span { anchor: Place::new(0, 0), head: Place::new(0, 2) };
        let word = d.chosen_part();
        other.go(Place::new(1, 1), false);
        other.insert_part(&word);
        assert_eq!(say(&other), "T:Other :aTib *:one *:two :cd");
    }

    #[test]
    fn markdown_goes_out_and_comes_back() {
        let text = "# Trip\n\nSome **bold** and *thin* words\n\n- [ ] pack\n- [x] tickets\n    - [x] train\n\n1. first\n2. second\n\n> said\n\n| a | b |\n| --- | --- |\n| c | d |\n";
        let d = Document::from_text(text, true);
        assert_eq!(say(&d), "T:Trip :Some bold and thin words o:pack x:tickets .x:train 1:first 1:second >:said [a|b/c|d]");
        assert_eq!(d.to_markdown(""), text);
        assert_eq!(say(&Document::from_text("a_b_c", true)), ":a_b_c");
        assert!(d.to_html(|f| f.to_owned()).contains("<td>d</td>"));
        assert_eq!(say(&Document::from_text("First\n# not a title", false)), "T:First :# not a title");
    }

    #[test]
    fn pictures_of_several_characters_go_as_one() {
        let mut d = written("");
        d.write("a👨‍👩‍👧é");
        let line = d.line(Place::default()).unwrap();
        assert_eq!((line.before(line.len()), line.before(9)), (9, 1));
        assert_eq!(line.after(1), 9);
        d.back(false);
        d.back(false);
        assert_eq!(say(&d), "T:a");
    }

    #[test]
    fn lines_move_up_and_down() {
        let mut d = written("a\nb\nc");
        d.move_lines(false);
        assert_eq!((say(&d), d.span.head.block), ("T:a :c :b".into(), 1));
        d.move_lines(true);
        d.move_lines(true);
        assert_eq!(say(&d), "T:a :b :c");
    }
}
