//! A conversation with an agent, shown under the search box.

use crate::markdown::{self, Block, Span};
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use velora_core::agents::{Action, Conversation, Item, State, Step, Task};
use velora_core::gfx::{self, Canvas, Font, Gfx, RectF, TextLayout, contains, measure, rect};
use velora_core::i18n::{spanish, tr};
use velora_core::theme::{Color, Theme};
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{HSTRING, Result};

/// Something in the conversation that can be clicked.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// Shows or hides the steps of an item.
    Steps(usize),
    Decide { ask: String, allow: bool, always: bool },
    Copy(Rc<str>),
    Link(Rc<str>),
}

/// Code fonts are drawn heavier than the rest, so theirs is a little less than normal.
const LIGHT: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT(330);

/// Fonts and sizes, in pixels.
pub struct Look {
    pub text: Font,
    pub bold: Font,
    pub small: Font,
    pub code: Font,
    pub glyph: Font,
    code_family: HSTRING,
    size: f32,
    s: f32,
}

impl Look {
    pub fn new(gfx: &Gfx, theme: &Theme, s: f32) -> Result<Self> {
        let (family, size) = (&theme.fonts.text, theme.talk.text_size);
        Ok(Self {
            text: gfx.reading_font(family, size * s, gfx::REGULAR, 1.5)?,
            bold: gfx.font(family, (size - 1.0) * s, gfx::SEMIBOLD)?,
            small: gfx.font(family, (size - 1.0) * s, gfx::REGULAR)?,
            code: gfx.reading_font(&theme.talk.code_font, (size - 1.0) * s, LIGHT, 1.45)?,
            glyph: gfx.font(&theme.fonts.icons, (size - 1.0) * s, gfx::REGULAR)?,
            code_family: HSTRING::from(theme.talk.code_font.as_str()),
            size,
            s,
        })
    }
}

/// Colours taken from the theme when painting, so that a theme change does not lay everything out again.
#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Text,
    Faint,
    Accent,
    Attention,
    Danger,
}

enum Part {
    /// Text and its links, as positions in the text.
    Text(TextLayout, f32, f32, Tone, Vec<(Range<u32>, Rc<str>)>),
    /// A filled shape with its corners.
    Bubble(RectF),
    Code(RectF),
    Card(RectF),
    Line(RectF),
    Glyph(char, RectF, Tone),
    /// A label that does something, and whether it is the main one.
    Button(TextLayout, RectF, bool),
    Spinner(f32, f32),
    Hot(RectF, Hit),
}

/// One item, laid out from its own top.
struct Laid {
    item: Item,
    open: bool,
    last: bool,
    ends: bool,
    held: bool,
    parts: Vec<Part>,
    height: f32,
}

pub struct Talk {
    pub id: u64,
    conversation: Conversation,
    /// Said and not in the conversation yet.
    pending: Vec<String>,
    /// Items whose steps are all shown.
    open: HashSet<usize>,
    laid: Vec<Laid>,
    /// What goes after the items: what was said and waits its turn, and the sign of life.
    tail: Vec<Part>,
    width: f32,
    pub height: f32,
}

/// What a step is about, in words. `done`: whether it is over.
/// A step that ended, well or not.
fn describe_end(step: &Step, ok: Option<bool>) -> String {
    if ok == Some(false) { format!("{} {}", tr("Could not:", "No pudo:"), step.detail) } else { describe(step, true) }
}

pub fn describe(step: &Step, done: bool) -> String {
    let d = &step.detail;
    let (now, past) = match (step.action, spanish()) {
        (Action::Read, true) => ("Leyendo", "Leyó"),
        (Action::Edit, true) => ("Modificando", "Modificó"),
        (Action::Run, true) => ("Ejecutando:", "Ejecutó:"),
        (Action::Find, true) => ("Buscando", "Buscó"),
        (Action::Web, true) => ("Consultando en la web:", "Consultó en la web:"),
        (Action::Delegate, true) => ("Con otro agente:", "Con otro agente:"),
        (Action::Other, true) => ("Usando", "Usó"),
        (Action::Read, false) => ("Reading", "Read"),
        (Action::Edit, false) => ("Editing", "Edited"),
        (Action::Run, false) => ("Running:", "Ran:"),
        (Action::Find, false) => ("Looking for", "Looked for"),
        (Action::Web, false) => ("Looking up:", "Looked up:"),
        (Action::Delegate, false) => ("With another agent:", "With another agent:"),
        (Action::Other, false) => ("Using", "Used"),
    };
    format!("{} {d}", if done { past } else { now })
}

fn wants(step: &Step, agent: &str) -> String {
    let what = match step.action {
        Action::Read => tr("wants to read", "quiere leer"),
        Action::Edit => tr("wants to change a file", "quiere modificar un archivo"),
        Action::Run => tr("wants to run a command", "quiere ejecutar un comando"),
        Action::Find => tr("wants to search", "quiere buscar"),
        Action::Web => tr("wants to look something up on the web", "quiere consultar la web"),
        Action::Delegate => tr("wants help from another agent", "quiere ayuda de otro agente"),
        Action::Other => tr("wants to use a tool", "quiere usar una herramienta"),
    };
    format!("{agent} {what}")
}

/// Everything an item needs to be laid out.
struct Maker<'a> {
    gfx: &'a Gfx,
    look: &'a Look,
    width: f32,
    parts: Vec<Part>,
    y: f32,
}

impl Maker<'_> {
    fn s(&self) -> f32 {
        self.look.s
    }

    /// Adds formatted text and returns its height.
    fn spans(&mut self, spans: &[Span], font: &Font, x: f32, width: f32, tone: Tone, scale: f32) -> Result<f32> {
        let text: String = spans.iter().map(|s| s.text.as_str()).collect();
        let layout = self.gfx.layout(&text, font, width, 1e6)?;
        let (mut at, mut links) = (0, Vec::new());
        for span in spans {
            let length = span.text.encode_utf16().count() as u32;
            let range = DWRITE_TEXT_RANGE { startPosition: at, length };
            unsafe {
                if span.bold {
                    layout.SetFontWeight(gfx::SEMIBOLD, range)?;
                }
                if span.italic {
                    layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
                }
                if span.code {
                    layout.SetFontFamilyName(&self.look.code_family, range)?;
                    layout.SetFontWeight(LIGHT, range)?;
                    layout.SetFontSize((self.look.size - 1.0) * self.s(), range)?;
                }
                if scale != 1.0 {
                    layout.SetFontSize(self.look.size * scale * self.s(), range)?;
                }
            }
            if let Some(address) = &span.link {
                links.push((at..at + length, Rc::from(address.as_str())));
            }
            at += length;
        }
        // Behind the words that are code.
        let mut at = 0;
        for span in spans {
            let length = span.text.encode_utf16().count() as u32;
            if span.code {
                for r in rows_of(&layout, at, length) {
                    let i = 2.0 * self.s();
                    self.parts.push(Part::Code(RectF { left: x + r.left - i, top: self.y + r.top + i, right: x + r.right + i, bottom: self.y + r.bottom - i }));
                }
            }
            at += length;
        }
        let height = measure(&layout).1;
        self.parts.push(Part::Text(layout, x, self.y, tone, links));
        Ok(height)
    }

    /// A button that is as wide as its text. Returns its right edge.
    fn button(&mut self, x: f32, text: &str, main: bool, hit: Hit) -> Result<f32> {
        let s = self.s();
        let h = (32.0 * s).round();
        let label = self.gfx.layout(text, &self.look.small, self.width, h)?;
        let r = rect(x.round(), self.y.round(), (measure(&label).0 + 28.0 * s).round(), h);
        self.parts.push(Part::Button(label, r, main));
        self.parts.push(Part::Hot(r, hit));
        Ok(r.right)
    }

    /// One line of small text after a sign.
    fn note(&mut self, sign: Option<char>, text: &str, tone: Tone, x: f32) -> Result<()> {
        let s = self.s();
        let h = (26.0 * s).round();
        match sign {
            Some(glyph) => self.parts.push(Part::Glyph(glyph, rect(x, self.y, 20.0 * s, h), tone)),
            None => self.parts.push(Part::Spinner(x + 10.0 * s, self.y + h / 2.0)),
        }
        let layout = self.gfx.layout(text, &self.look.small, self.width - x - 28.0 * s, h)?;
        self.parts.push(Part::Text(layout, x + 28.0 * s, self.y, if tone == Tone::Danger { tone } else { Tone::Faint }, Vec::new()));
        self.y += h;
        Ok(())
    }

    fn code(&mut self, text: &str, x: f32, copy: bool) -> Result<()> {
        let s = self.s();
        let pad = (12.0 * s).round();
        let layout = self.gfx.layout(text, &self.look.code, self.width - x - 2.0 * pad, 1e6)?;
        let h = measure(&layout).1;
        let r = rect(x, self.y, self.width - x, h + 2.0 * pad);
        self.parts.push(Part::Code(r));
        self.parts.push(Part::Text(layout, x + pad, self.y + pad, Tone::Text, Vec::new()));
        if copy {
            let side = 28.0 * s;
            let b = rect(r.right - side - 4.0 * s, r.top + 4.0 * s, side, side);
            self.parts.push(Part::Glyph('\u{E8C8}', b, Tone::Faint));
            self.parts.push(Part::Hot(b, Hit::Copy(Rc::from(text))));
        }
        self.y += h + 2.0 * pad;
        Ok(())
    }

    fn answer(&mut self, text: &str, whole: bool) -> Result<()> {
        let s = self.s();
        let gap = (9.0 * s).round();
        let mut before: Option<&'static str> = None;
        for block in markdown::parse(text) {
            let kind = if matches!(block, Block::Item(..)) { "item" } else { "other" };
            if let Some(last) = before.replace(kind) {
                self.y += if last == "item" && kind == "item" { (3.0 * s).round() } else { gap };
            }
            match block {
                Block::Paragraph(spans) => self.y += self.spans(&spans, &self.look.text, 0.0, self.width, Tone::Text, 1.0)?,
                Block::Heading(level, spans) => {
                    let bold: Vec<Span> = spans.into_iter().map(|s| Span { bold: true, ..s }).collect();
                    let scale = [1.35, 1.2, 1.1][(level as usize - 1).min(2)];
                    self.y += self.spans(&bold, &self.look.text, 0.0, self.width, Tone::Text, scale)?;
                }
                Block::Item(depth, marker, spans) => {
                    let x = (6.0 + 20.0 * depth.min(5) as f32) * s;
                    let sign = self.gfx.layout(&marker, &self.look.text, 40.0 * s, 1e6)?;
                    let room = (measure(&sign).0 + 8.0 * s).max(18.0 * s);
                    self.parts.push(Part::Text(sign, x, self.y, Tone::Faint, Vec::new()));
                    self.y += self.spans(&spans, &self.look.text, x + room, self.width - x - room, Tone::Text, 1.0)?;
                }
                Block::Quote(spans) => {
                    let top = self.y;
                    self.y += self.spans(&spans, &self.look.text, 14.0 * s, self.width - 14.0 * s, Tone::Faint, 1.0)?;
                    self.parts.push(Part::Line(rect(0.0, top, 3.0 * s, self.y - top)));
                }
                Block::Code(text) => self.code(&text, 0.0, true)?,
                Block::Rule => {
                    self.parts.push(Part::Line(rect(0.0, self.y, self.width, s.round().max(1.0))));
                    self.y += s;
                }
                Block::Table(rows) => self.table(&rows)?,
            }
        }
        if whole {
            // The signs of a finished answer.
            self.y += (4.0 * s).round();
            let side = (26.0 * s).round();
            let r = rect(-4.0 * s, self.y, side, side);
            self.parts.push(Part::Glyph('\u{E8C8}', r, Tone::Faint));
            self.parts.push(Part::Hot(r, Hit::Copy(Rc::from(text.trim()))));
            self.y += side;
        }
        Ok(())
    }

    fn table(&mut self, rows: &[Vec<Vec<Span>>]) -> Result<()> {
        let s = self.s();
        let count = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        // Each column as wide as what it says, all of them scaled when they do not fit.
        let mut wide = vec![40.0 * s; count];
        for row in rows {
            for (i, cell) in row.iter().enumerate() {
                let text: String = cell.iter().map(|c| c.text.as_str()).collect();
                wide[i] = f32::max(wide[i], measure(&self.gfx.layout(&text, &self.look.text, 1e5, 1e6)?).0 * 1.06 + 20.0 * s);
            }
        }
        let total: f32 = wide.iter().sum();
        let fit = (self.width / total).min(1.0);
        for (n, row) in rows.iter().enumerate() {
            let (mut x, mut tall, top) = (0.0, 0.0f32, self.y);
            self.y += 5.0 * s;
            for (cell, w) in row.iter().zip(&wide) {
                let cell: Vec<Span> = cell.iter().map(|c| Span { bold: c.bold || n == 0, ..c.clone() }).collect();
                tall = tall.max(self.spans(&cell, &self.look.text, x + 4.0 * s, w * fit - 12.0 * s, Tone::Text, 1.0)?);
                x += w * fit;
            }
            self.y = (top + tall + 10.0 * s).round();
            self.parts.push(Part::Line(rect(0.0, self.y, total * fit, s.round().max(1.0))));
        }
        Ok(())
    }

    fn bubble(&mut self, text: &str) -> Result<()> {
        let s = self.s();
        let (across, down) = ((14.0 * s).round(), (8.0 * s).round());
        let layout = self.gfx.layout(text, &self.look.text, self.width * 0.82 - 2.0 * across, 1e6)?;
        let (w, h) = measure(&layout);
        let left = (self.width - w - 2.0 * across).round();
        self.parts.push(Part::Bubble(RectF { left, top: self.y, right: self.width, bottom: self.y + h + 2.0 * down }));
        self.parts.push(Part::Text(layout, left + across, self.y + down, Tone::Text, Vec::new()));
        self.y += h + 2.0 * down;
        Ok(())
    }
}

/// The rectangles a stretch of text takes, one per line.
fn rows_of(layout: &TextLayout, start: u32, length: u32) -> Vec<RectF> {
    let mut found = vec![DWRITE_HIT_TEST_METRICS::default(); 16];
    let mut count = 0;
    let ask = |found: &mut [DWRITE_HIT_TEST_METRICS], count: &mut u32| unsafe {
        layout.HitTestTextRange(start, length, 0.0, 0.0, Some(found), count)
    };
    if ask(&mut found, &mut count).is_err() && count as usize > found.len() {
        found.resize(count as usize, Default::default());
        let _ = ask(&mut found, &mut count);
    }
    found.truncate(count as usize);
    found.iter().map(|m| rect(m.left, m.top, m.width, m.height)).collect()
}

impl Talk {
    pub fn new(id: u64) -> Self {
        let mut talk = Self {
            id,
            conversation: Conversation::default(),
            pending: Vec::new(),
            open: HashSet::new(),
            laid: Vec::new(),
            tail: Vec::new(),
            width: 0.0,
            height: 0.0,
        };
        talk.conversation.follow(id);
        talk
    }

    /// Shows at once what the user says, before it comes back in the conversation.
    pub fn say(&mut self, text: &str) {
        self.pending.push(text.to_owned());
    }

    /// Reads what is new. Returns whether there was anything.
    pub fn follow(&mut self) -> bool {
        let known = self.conversation.items.len();
        if !self.conversation.follow(self.id) {
            return false;
        }
        for item in &self.conversation.items[known.min(self.conversation.items.len())..] {
            if let Item::User(text) = item {
                // Several things said while it was busy arrive together.
                self.pending.retain(|p| !text.contains(p.as_str()));
            }
        }
        true
    }

    pub fn toggle(&mut self, item: usize) {
        if !self.open.remove(&item) {
            self.open.insert(item);
        }
    }

    /// The permission that waits for the user.
    pub fn question(&self) -> Option<String> {
        self.conversation.items.iter().find_map(|i| match i {
            Item::Ask { id, allowed: None, .. } => Some(id.clone()),
            _ => None,
        })
    }

    /// The last answer, as it was written.
    pub fn answer(&self) -> Option<&str> {
        self.conversation.items.iter().rev().find_map(|i| if let Item::Agent(t) = i { Some(t.as_str()) } else { None })
    }

    /// Places everything in the given width. Items that did not change keep their place.
    pub fn arrange(&mut self, gfx: &Gfx, look: &Look, width: f32, task: Option<&Task>, agent: &str) -> Result<()> {
        if self.width != width {
            self.width = width;
            self.laid.clear();
        }
        let working = task.is_none_or(|t| t.state == State::Working);
        let items = &self.conversation.items;
        let count = items.len();
        // Permissions already given say nothing new: what they were for is among the steps.
        let given = |i: &Item| matches!(i, Item::Ask { allowed: Some(true), .. });
        let newest = items.iter().rposition(|i| !given(i));
        self.laid.truncate(count);
        for i in 0..count {
            let item = &items[i];
            // Only the last one can still be growing.
            let (open, last) = (self.open.contains(&i), newest == Some(i) && working);
            let next = items[i + 1..].iter().find(|i| !given(i));
            // Nothing follows it but what the user said later.
            let ends = !last && matches!(next, None | Some(Item::User(_)));
            let held = matches!(next, Some(Item::Ask { allowed: None, .. }));
            if self.laid.get(i).is_some_and(|l| l.item == *item && l.open == open && (l.last, l.ends, l.held) == (last, ends, held)) {
                continue;
            }
            let mut m = Maker { gfx, look, width, parts: Vec::new(), y: 0.0 };
            let s = look.s;
            match item {
                Item::User(text) => m.bubble(text)?,
                Item::Agent(text) => {
                    // Who speaks is said once per turn.
                    let first = !items[..i].iter().rev().take_while(|p| !matches!(p, Item::User(_))).any(|p| matches!(p, Item::Agent(_)));
                    if first {
                        let h = (24.0 * s).round();
                        m.parts.push(Part::Glyph('\u{F4A5}', rect(-2.0 * s, 0.0, 20.0 * s, h), Tone::Accent));
                        m.parts.push(Part::Text(gfx.layout(agent, &look.bold, width, h)?, 24.0 * s, 0.0, Tone::Text, Vec::new()));
                        m.y = h + (2.0 * s).round();
                    }
                    m.answer(text, ends)?;
                }
                // The question right below says what it is about to do.
                Item::Steps(steps) if held && steps.len() == 1 => {}
                Item::Steps(steps) => {
                    let steps = &steps[..steps.len() - held as usize];
                    let going = steps.iter().rev().find(|d| d.ok.is_none()).filter(|_| last);
                    if let Some(doing) = going {
                        m.note(None, &describe(&doing.step, false), Tone::Faint, 0.0)?;
                    } else if let [one] = steps {
                        let sign = if one.ok == Some(false) { '\u{E711}' } else { '\u{E73E}' };
                        m.note(Some(sign), &describe_end(&one.step, one.ok), Tone::Faint, 0.0)?;
                    } else {
                        let top = m.y;
                        let text = if spanish() { format!("{} pasos", steps.len()) } else { format!("{} steps", steps.len()) };
                        m.note(Some(if open { '\u{E70D}' } else { '\u{E76C}' }), &text, Tone::Faint, 0.0)?;
                        m.parts.push(Part::Hot(rect(0.0, top, 160.0 * s, m.y - top), Hit::Steps(i)));
                        if open {
                            for doing in steps {
                                let sign = if doing.ok == Some(false) { '\u{E711}' } else { '\u{E73E}' };
                                m.note(Some(sign), &describe_end(&doing.step, doing.ok), Tone::Faint, 22.0 * s)?;
                            }
                        }
                    }
                }
                Item::Ask { id, step, lasting, allowed: None } => {
                    let pad = (14.0 * s).round();
                    m.parts.push(Part::Card(RectF::default()));
                    m.y = pad;
                    let h = (24.0 * s).round();
                    m.parts.push(Part::Glyph('\u{E7BA}', rect(pad, m.y, 20.0 * s, h), Tone::Attention));
                    let title = gfx.layout(&wants(step, agent), &look.bold, width - 60.0 * s, h)?;
                    m.parts.push(Part::Text(title, pad + 28.0 * s, m.y, Tone::Text, Vec::new()));
                    m.y += h + 8.0 * s;
                    m.width = width - pad;
                    m.code(&step.detail, pad, false)?;
                    m.y += (12.0 * s).round();
                    let decide = |allow, always| Hit::Decide { ask: id.clone(), allow, always };
                    let mut x = m.button(pad, tr("Allow", "Permitir"), true, decide(true, false))? + 8.0 * s;
                    if *lasting {
                        let text = tr("Allow in this conversation", "Permitir en esta conversación");
                        x = m.button(x, text, false, decide(true, true))? + 8.0 * s;
                    }
                    m.button(x, tr("Do not allow", "No permitir"), false, decide(false, false))?;
                    m.y += (32.0 * s).round() + pad;
                    m.parts[0] = Part::Card(rect(0.0, 0.0, width, m.y));
                }
                Item::Ask { allowed: Some(true), .. } => {}
                Item::Ask { step, .. } => {
                    let detail = step.detail.lines().next().unwrap_or_default();
                    let text = format!("{} {detail}", tr("Not allowed:", "No permitido:"));
                    m.note(Some('\u{E711}'), &text, Tone::Faint, 0.0)?;
                }
                Item::Error(text) => {
                    let text = if text.trim().is_empty() { tr("It could not finish.", "No pudo terminar.") } else { text.trim() };
                    m.parts.push(Part::Glyph('\u{E783}', rect(0.0, 0.0, 20.0 * s, 24.0 * s), Tone::Danger));
                    let layout = gfx.layout(text, &look.text, width - 28.0 * s, 1e6)?;
                    m.y = measure(&layout).1;
                    m.parts.push(Part::Text(layout, 28.0 * s, 0.0, Tone::Danger, Vec::new()));
                }
                Item::Stopped => m.note(Some('\u{E71A}'), tr("Stopped", "Detenido"), Tone::Faint, 0.0)?,
            }
            let laid = Laid { item: item.clone(), open, last, ends, held, parts: m.parts, height: m.y.round() };
            if i < self.laid.len() { self.laid[i] = laid } else { self.laid.push(laid) }
        }

        let mut m = Maker { gfx, look, width, parts: Vec::new(), y: 0.0 };
        let gap = (14.0 * look.s).round();
        for text in &self.pending {
            m.bubble(text)?;
            m.y += gap;
        }
        // While nothing else moves, something has to say that it is alive.
        let quiet = match newest.map(|i| &self.conversation.items[i]) {
            Some(Item::Agent(text)) => text.is_empty(),
            Some(Item::Steps(steps)) => steps.iter().all(|d| d.ok.is_some()),
            Some(Item::Ask { allowed, .. }) => allowed.is_some(),
            _ => true,
        };
        if working && quiet {
            m.note(None, tr("Thinking…", "Pensando…"), Tone::Faint, 0.0)?;
        }
        self.tail = m.parts;
        let items: f32 = self.laid.iter().filter(|l| l.height > 0.0).map(|l| l.height + gap).sum();
        self.height = items + m.y + gap;
        Ok(())
    }

    /// Everything with its distance from the top.
    fn placed(&self, s: f32) -> impl Iterator<Item = (f32, f32, &[Part])> {
        let gap = (14.0 * s).round();
        let mut y = gap / 2.0;
        let items = self.laid.iter().map(|l| (l.height, &l.parts[..]));
        items.chain([(f32::MAX, &self.tail[..])]).map(move |(height, parts)| {
            let top = y;
            y += if height > 0.0 { height + gap } else { 0.0 };
            (top, height, parts)
        })
    }

    /// `at`: the top left corner. `turn`: how far the signs of activity have gone round.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, c: &Canvas, gfx: &Gfx, look: &Look, t: &Theme, at: (f32, f32), clip: RectF, over: Option<&Hit>, turn: f32) -> Result<()> {
        let s = look.s;
        let tone = |tone: Tone| match tone {
            Tone::Text => t.colors.text,
            Tone::Faint => t.colors.text_secondary,
            Tone::Accent => t.colors.accent,
            Tone::Attention => t.colors.attention,
            Tone::Danger => t.colors.danger,
        };
        let link: windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush =
            unsafe { c.dc.CreateSolidColorBrush(&t.colors.accent.into(), None)? };
        let round = t.shape.radius * s;
        for (top, height, parts) in self.placed(s) {
            let y = (at.1 + top).round();
            if y > clip.bottom || y + height.min(1e6) < clip.top {
                continue;
            }
            let moved = |r: &RectF| RectF { left: at.0 + r.left, top: y + r.top, right: at.0 + r.right, bottom: y + r.bottom };
            for (i, part) in parts.iter().enumerate() {
                // What can be clicked follows what it looks like.
                let hot = matches!((parts.get(i + 1), over), (Some(Part::Hot(_, hit)), Some(over)) if hit == over);
                match part {
                    Part::Text(layout, x, dy, color, links) => {
                        for (range, address) in links {
                            let range = DWRITE_TEXT_RANGE { startPosition: range.start, length: range.end - range.start };
                            let under = matches!(over, Some(Hit::Link(a)) if a == address);
                            unsafe {
                                layout.SetDrawingEffect(&link, range)?;
                                layout.SetUnderline(under, range)?;
                            }
                        }
                        c.text(layout, at.0 + x, y + dy, tone(*color));
                    }
                    Part::Bubble(r) => c.fill_round(moved(r), 10.0 * s, t.talk.bubble),
                    Part::Code(r) => c.fill_round(moved(r), if r.bottom - r.top > 40.0 * s { round.max(6.0 * s) } else { 3.0 * s }, t.talk.code),
                    Part::Card(r) => {
                        c.fill_round(moved(r), 8.0 * s, t.colors.pressed);
                        c.stroke_round(moved(r), 8.0 * s, s.round().max(1.0), t.colors.attention);
                    }
                    Part::Line(r) => c.fill(moved(r), t.colors.stroke),
                    Part::Glyph(glyph, r, color) => {
                        let r = moved(r);
                        if hot {
                            c.fill_round(RectF { right: r.right.max(r.left + 20.0 * s), ..r }, round, t.colors.hover);
                        }
                        let text = gfx.layout(&glyph.to_string(), &look.glyph, r.right - r.left, r.bottom - r.top)?;
                        c.text(&text, ((r.left + r.right - measure(&text).0) / 2.0).round(), r.top, tone(*color));
                    }
                    Part::Button(label, r, main) => {
                        let r = moved(r);
                        let fill = match (main, hot) {
                            (true, false) => t.colors.accent,
                            (true, true) => t.colors.accent.alpha(0.85),
                            (false, false) => t.colors.hover,
                            (false, true) => t.colors.selection,
                        };
                        c.fill_round(r, round, fill);
                        c.stroke_round(r, round, s.floor().max(1.0), t.colors.stroke);
                        let color = if *main { on_accent(t.colors.accent) } else { t.colors.text };
                        c.text(label, r.left + 14.0 * s, r.top, color);
                    }
                    Part::Spinner(x, dy) => spinner(c, at.0 + x, y + dy, s, t.colors.accent, turn),
                    Part::Hot(..) => {}
                }
            }
        }
        Ok(())
    }

    /// What is at a point, measured from the top left corner.
    pub fn hit(&self, s: f32, x: f32, y: f32) -> Option<Hit> {
        for (top, _, parts) in self.placed(s) {
            for part in parts {
                match part {
                    Part::Hot(r, hit) if contains(r, x, y - top) => return Some(hit.clone()),
                    Part::Text(layout, left, dy, _, links) => {
                        for (range, address) in links {
                            let rows = rows_of(layout, range.start, range.end - range.start);
                            if rows.iter().any(|r| contains(r, x - left, y - top - dy)) {
                                return Some(Hit::Link(address.clone()));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        None
    }
}

/// Black or white, whichever can be read over the accent.
fn on_accent(accent: Color) -> Color {
    let light = accent.r * 0.299 + accent.g * 0.587 + accent.b * 0.114;
    if light > 0.55 { Color::rgb(0, 0, 0) } else { Color::rgb(255, 255, 255) }
}

/// Eight dots going round.
pub fn spinner(c: &Canvas, x: f32, y: f32, s: f32, color: Color, turn: f32) {
    for i in 0..8 {
        let angle = i as f32 / 8.0 * std::f32::consts::TAU;
        let faded = (turn - i as f32 / 8.0).rem_euclid(1.0);
        let (dx, dy, dot) = (angle.cos() * 5.5 * s, angle.sin() * 5.5 * s, 1.4 * s);
        c.fill_round(rect(x + dx - dot, y + dy - dot, dot * 2.0, dot * 2.0), dot, color.alpha(1.0 - faded * 0.85));
    }
}
