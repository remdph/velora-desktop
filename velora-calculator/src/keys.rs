//! Which keys there are in each mode, and where.

use crate::engine::{Key, Mode, One, Op};
use crate::number::Trig;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    Digit,
    Other,
    Equals,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Key(Key),
    /// Shows the other half of the functions.
    Second,
}

#[derive(Clone, Copy, Debug)]
pub struct Cap {
    pub label: &'static str,
    pub press: Press,
    pub look: Look,
    /// The label is a symbol of the icon font.
    pub glyph: bool,
}

const fn key(label: &'static str, key: Key) -> Cap {
    Cap { label, press: Press::Key(key), look: Look::Other, glyph: false }
}
const fn op(label: &'static str, op: Op) -> Cap {
    key(label, Key::Op(op))
}
const fn one(label: &'static str, one: One) -> Cap {
    key(label, Key::One(one))
}
const fn digit(label: &'static str, d: u8) -> Cap {
    Cap { look: Look::Digit, ..key(label, Key::Digit(d)) }
}
const fn sign(glyph: &'static str, k: Key) -> Cap {
    Cap { glyph: true, ..key(glyph, k) }
}

const BACK: Cap = sign("\u{E94F}", Key::Back);
const DIVIDE: Cap = sign("\u{E94A}", Key::Op(Op::Div));
const TIMES: Cap = sign("\u{E947}", Key::Op(Op::Mul));
const MINUS: Cap = sign("\u{E949}", Key::Op(Op::Sub));
const PLUS: Cap = sign("\u{E948}", Key::Op(Op::Add));
const EQUALS: Cap = Cap { look: Look::Equals, glyph: true, ..key("\u{E94E}", Key::Equals) };
const NEGATE: Cap = Cap { look: Look::Digit, ..key("+/−", Key::Negate) };
const POINT: Cap = Cap { look: Look::Digit, ..key(".", Key::Point) };

const NUMBERS: [[Cap; 3]; 4] = [
    [digit("7", 7), digit("8", 8), digit("9", 9)],
    [digit("4", 4), digit("5", 5), digit("6", 6)],
    [digit("1", 1), digit("2", 2), digit("3", 3)],
    [NEGATE, digit("0", 0), POINT],
];

/// The rows, from the top. They are all as long.
pub fn rows(mode: Mode, second: bool) -> Vec<Vec<Cap>> {
    let with = |before: Option<Cap>, i: usize, after: Cap| -> Vec<Cap> { before.into_iter().chain(NUMBERS[i]).chain([after]).collect() };
    let signs = [TIMES, MINUS, PLUS, EQUALS];
    match mode {
        Mode::Standard => {
            let mut rows = vec![
                vec![key("%", Key::Percent), key("CE", Key::ClearEntry), key("C", Key::Clear), BACK],
                vec![one("¹∕x", One::Inverse), one("x²", One::Square), one("²√x", One::Sqrt), DIVIDE],
            ];
            rows.extend((0..4).map(|i| with(None, i, signs[i])));
            rows
        }
        Mode::Scientific => {
            let half = Cap { press: Press::Second, ..key("2ⁿᵈ", Key::Clear) };
            let pick = |a: Cap, b: Cap| if second { b } else { a };
            let first = [
                pick(op("xʸ", Op::Pow), op("ʸ√x", Op::Root)),
                pick(one("10ˣ", One::TenTo), one("2ˣ", One::TwoTo)),
                pick(one("log", One::Log), op("logᵧx", Op::Log)),
                pick(one("ln", One::Ln), one("eˣ", One::Exp)),
            ];
            let mut rows = vec![
                vec![half, key("π", Key::Pi), key("e", Key::E), key("C", Key::Clear), BACK],
                vec![pick(one("x²", One::Square), one("x³", One::Cube)), one("¹∕x", One::Inverse), one("|x|", One::Abs), op("exp", Op::Exp), op("mod", Op::Mod)],
                vec![pick(one("²√x", One::Sqrt), one("³√x", One::Cbrt)), key("(", Key::Open), key(")", Key::Close), one("n!", One::Factorial), DIVIDE],
            ];
            rows.extend((0..4).map(|i| with(Some(first[i]), i, signs[i])));
            rows
        }
        Mode::Programmer => {
            let letters = [digit("C", 12), digit("D", 13), digit("E", 14), digit("F", 15)];
            let mut rows = vec![
                vec![digit("A", 10), op("<<", Op::Left), op(">>", Op::Right), key("C", Key::Clear), BACK],
                vec![digit("B", 11), key("(", Key::Open), key(")", Key::Close), op("%", Op::Mod), DIVIDE],
            ];
            rows.extend((0..4).map(|i| with(Some(letters[i]), i, signs[i])));
            rows
        }
    }
}

/// For the conversions: only what writes a number.
pub fn plain(below: bool) -> Vec<Vec<Cap>> {
    let mut rows = vec![vec![Cap { label: "", ..key("", Key::Clear) }, key("CE", Key::ClearEntry), BACK]];
    rows.extend(NUMBERS.iter().map(|r| r.to_vec()));
    if !below {
        rows[4][0] = Cap { label: "", ..key("", Key::Clear) };
    }
    rows
}

/// The functions of angles, with their other halves.
pub fn trig(inverse: bool, hyperbolic: bool) -> [(String, One); 6] {
    [Trig::Sin, Trig::Cos, Trig::Tan, Trig::Sec, Trig::Csc, Trig::Cot].map(|t| {
        let name = ["sin", "cos", "tan", "sec", "csc", "cot"][t as usize];
        (format!("{name}{}{}", if hyperbolic { "h" } else { "" }, if inverse { "⁻¹" } else { "" }), One::Trig(t, inverse, hyperbolic))
    })
}

pub const FUNCTIONS: [(&str, Key); 6] = [
    ("|x|", Key::One(One::Abs)),
    ("⌊x⌋", Key::One(One::Floor)),
    ("⌈x⌉", Key::One(One::Ceil)),
    ("rand", Key::Random),
    ("→dms", Key::One(One::ToDms)),
    ("→deg", Key::One(One::ToDegrees)),
];

pub const BITWISE: [(&str, Key); 6] = [
    ("AND", Key::Op(Op::And)),
    ("OR", Key::Op(Op::Or)),
    ("NOT", Key::One(One::Not)),
    ("NAND", Key::Op(Op::Nand)),
    ("NOR", Key::Op(Op::Nor)),
    ("XOR", Key::Op(Op::Xor)),
];

/// The key for something written, in a mode.
pub fn written(c: char, mode: Mode) -> Option<Key> {
    let science = mode == Mode::Scientific;
    Some(match c {
        '0'..='9' => Key::Digit(c as u8 - b'0'),
        'a'..='f' | 'A'..='F' if mode == Mode::Programmer => Key::Digit(c.to_ascii_lowercase() as u8 - b'a' + 10),
        '.' | ',' => Key::Point,
        '+' => Key::Op(Op::Add),
        '-' => Key::Op(Op::Sub),
        '*' => Key::Op(Op::Mul),
        '/' => Key::Op(Op::Div),
        '=' | '\r' => Key::Equals,
        '\u{8}' => Key::Back,
        '\u{1B}' => Key::Clear,
        '%' if mode == Mode::Standard => Key::Percent,
        '%' => Key::Op(Op::Mod),
        '(' if mode != Mode::Standard => Key::Open,
        ')' if mode != Mode::Standard => Key::Close,
        '^' if mode == Mode::Programmer => Key::Op(Op::Xor),
        '&' if mode == Mode::Programmer => Key::Op(Op::And),
        '|' if mode == Mode::Programmer => Key::Op(Op::Or),
        '~' if mode == Mode::Programmer => Key::One(One::Not),
        '<' if mode == Mode::Programmer => Key::Op(Op::Left),
        '>' if mode == Mode::Programmer => Key::Op(Op::Right),
        'r' | 'R' if mode != Mode::Programmer => Key::One(One::Inverse),
        'q' | 'Q' if mode != Mode::Programmer => Key::One(One::Square),
        '@' if mode != Mode::Programmer => Key::One(One::Sqrt),
        '^' | 'y' | 'Y' if science => Key::Op(Op::Pow),
        '!' if science => Key::One(One::Factorial),
        '#' if science => Key::One(One::Cube),
        'p' | 'P' if science => Key::Pi,
        'e' | 'E' if science => Key::Op(Op::Exp),
        'n' | 'N' if science => Key::One(One::Ln),
        'l' | 'L' if science => Key::One(One::Log),
        'g' | 'G' if science => Key::One(One::TenTo),
        'd' | 'D' if science => Key::Op(Op::Mod),
        's' if science => Key::One(One::Trig(Trig::Sin, false, false)),
        'S' if science => Key::One(One::Trig(Trig::Sin, true, false)),
        'o' if science => Key::One(One::Trig(Trig::Cos, false, false)),
        'O' if science => Key::One(One::Trig(Trig::Cos, true, false)),
        't' if science => Key::One(One::Trig(Trig::Tan, false, false)),
        'T' if science => Key::One(One::Trig(Trig::Tan, true, false)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_all_as_long_and_every_digit_is_there() {
        for mode in [Mode::Standard, Mode::Scientific, Mode::Programmer] {
            for second in [false, true] {
                let rows = rows(mode, second);
                assert!(rows.iter().all(|r| r.len() == rows[0].len()), "{mode:?}");
                let digits = rows.iter().flatten().filter(|c| matches!(c.press, Press::Key(Key::Digit(_)))).count();
                assert_eq!(digits, if mode == Mode::Programmer { 16 } else { 10 });
            }
        }
        assert!(plain(false).iter().all(|r| r.len() == 3));
    }

    #[test]
    fn the_keyboard_writes_what_it_says() {
        assert_eq!(written('7', Mode::Standard), Some(Key::Digit(7)));
        assert_eq!(written('b', Mode::Programmer), Some(Key::Digit(11)));
        assert_eq!(written('b', Mode::Standard), None);
        assert_eq!(written('%', Mode::Standard), Some(Key::Percent));
        assert_eq!(written('%', Mode::Programmer), Some(Key::Op(Op::Mod)));
        assert_eq!(written('(', Mode::Standard), None);
    }
}
