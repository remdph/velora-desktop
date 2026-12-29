//! What happens with each key. It knows nothing about how it looks.
//!
//! In the standard mode each operation is done as soon as there is another one. In the others products go before sums,
//! and there are parentheses.

use crate::number::{self, Angle, Answer, Num, Style, Trig, Trouble};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Standard,
    Scientific,
    Programmer,
}

/// Size of the whole numbers of the programmer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Word {
    #[default]
    Quad,
    Double,
    Single,
    Byte,
}

impl Word {
    pub const ALL: [(Self, &str); 4] = [(Self::Quad, "QWORD"), (Self::Double, "DWORD"), (Self::Single, "WORD"), (Self::Byte, "BYTE")];

    pub fn bits(self) -> u32 {
        match self {
            Self::Quad => 64,
            Self::Double => 32,
            Self::Single => 16,
            Self::Byte => 8,
        }
    }

    pub fn mask(self) -> u64 {
        u64::MAX >> (64 - self.bits())
    }

    /// The bits of a number, whatever its sign.
    pub fn take(self, n: i128) -> u64 {
        n as u64 & self.mask()
    }

    /// The number of some bits: the first one is its sign.
    pub fn signed(self, bits: u64) -> i64 {
        let away = 64 - self.bits();
        ((bits << away) as i64) >> away
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Base {
    Hex,
    #[default]
    Dec,
    Oct,
    Bin,
}

impl Base {
    pub const ALL: [(Self, &str); 4] = [(Self::Hex, "HEX"), (Self::Dec, "DEC"), (Self::Oct, "OCT"), (Self::Bin, "BIN")];

    pub fn radix(self) -> u32 {
        match self {
            Self::Hex => 16,
            Self::Dec => 10,
            Self::Oct => 8,
            Self::Bin => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shift {
    #[default]
    Arithmetic,
    Logical,
    Rotate,
    /// Through the bit that the last one left out.
    Carry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Root,
    /// The logarithm of the first, in the base of the second.
    Log,
    /// The first with the power of ten of the second.
    Exp,
    And,
    Or,
    Xor,
    Nand,
    Nor,
    Left,
    Right,
}

impl Op {
    fn sign(self, mode: Mode) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "−",
            Self::Mul => "×",
            Self::Div => "÷",
            Self::Mod if mode == Mode::Programmer => "%",
            Self::Mod => "Mod",
            Self::Pow => "^",
            Self::Root => "yroot",
            Self::Log => "log base",
            Self::Exp => "×10^",
            Self::And => "AND",
            Self::Or => "OR",
            Self::Xor => "XOR",
            Self::Nand => "NAND",
            Self::Nor => "NOR",
            Self::Left => "Lsh",
            Self::Right => "Rsh",
        }
    }

    /// The larger, the sooner it is done.
    fn weight(self, mode: Mode) -> u8 {
        match self {
            _ if mode == Mode::Standard => 0,
            Self::Or | Self::Xor | Self::Nor => 1,
            Self::And | Self::Nand => 2,
            Self::Left | Self::Right => 3,
            Self::Add | Self::Sub => 4,
            Self::Mul | Self::Div | Self::Mod => 5,
            Self::Pow | Self::Root | Self::Log | Self::Exp => 6,
        }
    }
}

/// What is done with a single number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum One {
    Inverse,
    Square,
    Cube,
    Sqrt,
    Cbrt,
    TenTo,
    TwoTo,
    Exp,
    Log,
    Ln,
    Factorial,
    Abs,
    Floor,
    Ceil,
    ToDms,
    ToDegrees,
    Trig(Trig, bool, bool),
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    /// From 0 to 15.
    Digit(u8),
    Point,
    Op(Op),
    One(One),
    Negate,
    Percent,
    Open,
    Close,
    Equals,
    Pi,
    E,
    Random,
    ClearEntry,
    Clear,
    Back,
}

#[derive(Clone, Debug)]
enum Item {
    Op(Num, Op),
    /// A parenthesis, and how many pieces of text there were before it.
    Open(usize),
}

/// Something that was worked out.
#[derive(Clone, Debug, PartialEq)]
pub struct Past {
    pub text: String,
    pub value: Num,
}

pub struct Engine {
    pub mode: Mode,
    pub style: Style,
    pub angle: Angle,
    /// Always with a power of ten.
    pub powers: bool,
    pub word: Word,
    pub base: Base,
    pub shift: Shift,
    carry: bool,
    stack: Vec<Item>,
    pieces: Vec<String>,
    /// What is being written, without separators and with a point.
    typed: String,
    /// The number there is after the last operation, and how it is written in the expression.
    operand: Option<String>,
    value: Num,
    trouble: Option<Trouble>,
    /// After an equals sign.
    done: bool,
    /// The last operation, for the next equals sign.
    last: Option<(Op, Num)>,
    pub memory: Vec<Num>,
    pub history: Vec<Past>,
}

/// Digits of the numbers of each mode.
const STANDARD: usize = 16;
const LONG: usize = 32;

impl Engine {
    pub fn new(mode: Mode, style: Style) -> Self {
        Self {
            mode,
            style,
            angle: Angle::default(),
            powers: false,
            word: Word::default(),
            base: Base::default(),
            shift: Shift::default(),
            carry: false,
            stack: Vec::new(),
            pieces: Vec::new(),
            typed: String::new(),
            operand: None,
            value: Num::default(),
            trouble: None,
            done: false,
            last: None,
            memory: Vec::new(),
            history: Vec::new(),
        }
    }

    /// Another mode with the same number.
    pub fn set_mode(&mut self, mode: Mode) {
        let value = self.value();
        self.press(Key::Clear);
        self.mode = mode;
        self.value = if mode == Mode::Programmer { self.fit(&value) } else { value };
        self.operand = (!self.value.is_zero()).then(|| self.write(&self.value));
    }

    pub fn set_word(&mut self, word: Word) {
        let bits = self.word.take(self.value().to_i128().unwrap_or(0));
        self.word = word;
        self.show(Num::from(word.signed(bits & word.mask())));
    }

    pub fn set_base(&mut self, base: Base) {
        let value = self.value();
        self.base = base;
        self.typed.clear();
        self.operand = self.operand.is_some().then(|| self.write(&value));
        self.value = value;
    }

    fn show(&mut self, value: Num) {
        self.typed.clear();
        self.operand = Some(self.write(&value));
        self.value = value;
    }

    fn digits(&self) -> usize {
        if self.mode == Mode::Standard { STANDARD } else { LONG }
    }

    fn fit(&self, n: &Num) -> Num {
        Num::from(self.word.signed(self.word.take(n.to_i128().unwrap_or(0))))
    }

    /// The number that is seen.
    pub fn value(&self) -> Num {
        if self.typed.is_empty() { self.value.clone() } else { self.read_typed() }
    }

    fn read_typed(&self) -> Num {
        if self.mode == Mode::Programmer {
            let (negative, digits) = self.typed.strip_prefix('-').map_or((false, self.typed.as_str()), |d| (true, d));
            let bits = u64::from_str_radix(digits, self.base.radix()).unwrap_or(0);
            let n = if self.base == Base::Dec { bits as i128 } else { self.word.signed(bits) as i128 };
            return Num::from(self.word.signed(self.word.take(if negative { -n } else { n })));
        }
        Num::parse(self.typed.trim_end_matches(['.', 'e', '-'])).unwrap_or_default()
    }

    pub fn write(&self, n: &Num) -> String {
        if self.mode == Mode::Programmer {
            return self.write_in(n, self.base);
        }
        self.style.write(n, self.digits(), self.powers)
    }

    /// A whole number in one of the bases, with its groups.
    pub fn write_in(&self, n: &Num, base: Base) -> String {
        let n = n.to_i128().unwrap_or(0);
        let bits = self.word.take(n);
        let every = |text: String, size: usize| {
            let digits: Vec<char> = text.chars().collect();
            let first = digits.len() % size;
            let mut out: Vec<String> = Vec::new();
            if first > 0 {
                out.push(digits[..first].iter().collect());
            }
            out.extend(digits[first..].chunks(size).map(|c| c.iter().collect()));
            out.join(" ")
        };
        match base {
            Base::Hex => every(format!("{bits:X}"), 4),
            Base::Oct => every(format!("{bits:o}"), 3),
            Base::Bin if bits == 0 => "0".into(),
            Base::Bin => {
                let text = format!("{bits:b}");
                every(format!("{}{text}", "0".repeat((4 - text.len() % 4) % 4)), 4)
            }
            Base::Dec => {
                let n = self.word.signed(bits);
                let text = self.style.grouped(&n.unsigned_abs().to_string());
                if n < 0 { format!("-{text}") } else { text }
            }
        }
    }

    /// What is seen in large.
    pub fn display(&self) -> Result<String, Trouble> {
        if let Some(trouble) = self.trouble {
            return Err(trouble);
        }
        if self.typed.is_empty() {
            return Ok(self.write(&self.value));
        }
        if self.mode != Mode::Programmer {
            return Ok(self.style.typed(&self.typed));
        }
        Ok(self.write(&self.read_typed()))
    }

    /// What was asked for until now.
    pub fn expression(&self) -> String {
        self.pieces.join(" ")
    }

    pub fn open_parentheses(&self) -> usize {
        self.stack.iter().filter(|i| matches!(i, Item::Open(_))).count()
    }

    fn fail(&mut self, trouble: Trouble) {
        self.trouble = Some(trouble);
        self.typed.clear();
        self.stack.clear();
        self.last = None;
    }

    /// How the number that is seen is written in the expression.
    fn piece(&self) -> String {
        match &self.operand {
            Some(text) if self.typed.is_empty() => text.clone(),
            _ => self.write(&self.value()),
        }
    }

    pub fn press(&mut self, key: Key) {
        if self.trouble.is_some() {
            // Only what begins again works after something impossible.
            if !matches!(key, Key::Digit(_) | Key::Point | Key::Clear | Key::ClearEntry | Key::Back | Key::Pi | Key::E) {
                return;
            }
            self.restart();
        }
        match key {
            Key::Clear => self.restart(),
            Key::ClearEntry if self.done => self.restart(),
            Key::ClearEntry => {
                self.typed.clear();
                self.operand = None;
                self.value = Num::default();
                // Something is seen, so an operation takes it.
                if !self.pieces.is_empty() {
                    self.operand = Some("0".into());
                }
            }
            Key::Back => self.back(),
            Key::Digit(d) => self.digit(d),
            Key::Point => self.point(),
            Key::Negate => self.negate(),
            Key::Percent => self.percent(),
            Key::Op(op) => self.operation(op),
            Key::One(one) => self.one(one),
            Key::Pi => self.constant(Num::pi()),
            Key::E => self.constant(Num::e()),
            Key::Random => {
                let mut bytes = [0u8; 16];
                let _ = unsafe {
                    windows::Win32::Security::Cryptography::BCryptGenRandom(None, &mut bytes, windows::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG)
                };
                let n = u128::from_le_bytes(bytes) % 10u128.pow(32);
                self.constant(Num::parse(&format!("0.{n:032}")).unwrap_or_default());
            }
            Key::Open => self.open(),
            Key::Close => self.close(),
            Key::Equals => self.equals(),
        }
    }

    fn restart(&mut self) {
        self.stack.clear();
        self.pieces.clear();
        self.typed.clear();
        self.operand = None;
        self.value = Num::default();
        self.trouble = None;
        self.done = false;
        self.last = None;
    }

    /// A number begins: what was finished goes.
    fn begin(&mut self) {
        if self.done {
            let value = std::mem::take(&mut self.value);
            self.restart();
            self.value = value;
        }
        if self.typed.is_empty() {
            self.operand = None;
        }
    }

    fn digit(&mut self, d: u8) {
        if d as u32 >= if self.mode == Mode::Programmer { self.base.radix() } else { 10 } {
            return;
        }
        self.begin();
        let next = char::from_digit(d as u32, 16).unwrap_or('0');
        if self.typed == "0" || self.typed == "-0" {
            self.typed.pop();
        }
        let before = self.typed.clone();
        self.typed.push(next);
        let fits = if self.mode == Mode::Programmer {
            let digits = self.typed.trim_start_matches('-');
            let most = match self.base {
                Base::Dec => (self.word.mask() >> 1) as u128 + self.typed.starts_with('-') as u128,
                _ => self.word.mask() as u128,
            };
            u128::from_str_radix(digits, self.base.radix()).is_ok_and(|n| n <= most)
        } else {
            let (number, power) = self.typed.split_once('e').unwrap_or((&self.typed, ""));
            number.chars().filter(char::is_ascii_digit).count() <= self.digits() + number.starts_with("0.") as usize && power.trim_start_matches('-').len() <= 4
        };
        if !fits {
            self.typed = before;
        }
        self.operand = Some(String::new());
    }

    fn point(&mut self) {
        if self.mode == Mode::Programmer {
            return;
        }
        self.begin();
        if self.typed.is_empty() {
            self.typed.push('0');
        }
        if !self.typed.contains(['.', 'e']) {
            self.typed.push('.');
        }
        self.operand = Some(String::new());
    }

    fn back(&mut self) {
        if self.done {
            // The expression goes, and what came out of it stays.
            self.pieces.clear();
            return;
        }
        if self.typed.is_empty() {
            return;
        }
        self.typed.pop();
        if self.typed.ends_with('e') {
            self.typed.pop();
        }
        if matches!(self.typed.as_str(), "" | "-") {
            self.typed = "0".into();
        }
    }

    fn negate(&mut self) {
        if !self.typed.is_empty() && self.typed != "0" {
            // In the power of ten, its own sign.
            let at = self.typed.find('e').map_or(0, |e| e + 1);
            if self.typed[at..].starts_with('-') {
                self.typed.remove(at);
            } else {
                self.typed.insert(at, '-');
            }
            return;
        }
        let text = self.piece();
        let value = self.value().negated();
        let value = if self.mode == Mode::Programmer { self.fit(&value) } else { value };
        self.finish_one(value, &text, "negate");
    }

    fn finish_one(&mut self, value: Num, text: &str, name: &str) {
        let inside = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')).filter(|t| !t.contains(['(', ')'])).unwrap_or(text);
        let text = format!("{name}({inside})");
        self.after_done();
        self.typed.clear();
        self.value = value;
        self.operand = Some(text);
    }

    fn after_done(&mut self) {
        if self.done {
            self.stack.clear();
            self.pieces.clear();
            self.done = false;
            self.last = None;
        }
    }

    fn constant(&mut self, n: Num) {
        self.begin();
        self.show(n);
    }

    /// As in every shop: with a sum or a difference, a part of the first number.
    fn percent(&mut self) {
        let value = self.value();
        let answer = match self.stack.last() {
            Some(Item::Op(left, Op::Add | Op::Sub)) => left.mul(&value).and_then(|n| n.div(&Num::from(100))),
            Some(Item::Op(..)) => value.div(&Num::from(100)),
            _ => Ok(Num::default()),
        };
        self.after_done();
        match answer {
            Ok(n) => self.show(n),
            Err(e) => self.fail(e),
        }
    }

    fn one(&mut self, one: One) {
        let n = self.value();
        let text = self.piece();
        let angle = self.angle;
        let unit = match angle {
            Angle::Degrees => "₀",
            Angle::Radians => "ᵣ",
            Angle::Gradians => "₉",
        };
        let name = match one {
            One::Inverse => "1/".into(),
            One::Square => "sqr".into(),
            One::Cube => "cube".into(),
            One::Sqrt => "√".into(),
            One::Cbrt => "∛".into(),
            One::TenTo => "10^".into(),
            One::TwoTo => "2^".into(),
            One::Exp => "e^".into(),
            One::Log => "log".into(),
            One::Ln => "ln".into(),
            One::Factorial => "fact".into(),
            One::Abs => "abs".into(),
            One::Floor => "floor".into(),
            One::Ceil => "ceil".into(),
            One::ToDms => "dms".into(),
            One::ToDegrees => "degrees".into(),
            One::Not => "NOT".into(),
            One::Trig(what, inverse, hyperbolic) => {
                let base = ["sin", "cos", "tan", "sec", "csc", "cot"][what as usize];
                format!("{base}{}{}{}", if hyperbolic { "h" } else { "" }, if inverse { "⁻¹" } else { "" }, if hyperbolic { "" } else { unit })
            }
        };
        let answer: Answer = match one {
            One::Inverse => Num::from(1).div(&n).map_err(|_| Trouble::Zero),
            One::Square => n.square(),
            One::Cube => n.square().and_then(|s| s.mul(&n)),
            One::Sqrt => n.sqrt(),
            One::Cbrt => n.cbrt(),
            One::TenTo => Num::from(10).pow(&n),
            One::TwoTo => Num::from(2).pow(&n),
            One::Exp => n.exp(),
            One::Log => n.log10(),
            One::Ln => n.ln(),
            One::Factorial => n.factorial(),
            One::Abs => Ok(n.abs()),
            One::Floor => Ok(n.floor()),
            One::Ceil => Ok(n.ceil()),
            One::ToDms => number::to_dms(&n),
            One::ToDegrees => number::from_dms(&n),
            One::Not => Ok(Num::from(self.word.signed(!self.word.take(n.to_i128().unwrap_or(0)) & self.word.mask()))),
            One::Trig(what, false, false) => number::trig(what, &n, angle),
            One::Trig(what, true, false) => number::arc(what, &n, angle),
            One::Trig(what, false, true) => number::hyperbolic(what, &n),
            One::Trig(what, true, true) => number::arc_hyperbolic(what, &n),
        };
        match answer {
            Ok(value) => self.finish_one(value, &text, &name),
            Err(trouble) => {
                self.after_done();
                self.pieces.push(format!("{name}({text})"));
                self.fail(trouble);
            }
        }
    }

    fn apply(&mut self, left: &Num, op: Op, right: &Num) -> Answer {
        if self.mode == Mode::Programmer {
            return self.apply_whole(left, op, right);
        }
        match op {
            Op::Add => left.add(right),
            Op::Sub => left.sub(right),
            Op::Mul => left.mul(right),
            Op::Div => left.div(right),
            Op::Mod => left.rem(right),
            Op::Pow => left.pow(right),
            Op::Root => left.root(right),
            Op::Log => left.log(right),
            Op::Exp => left.mul(&Num::from(10).pow(right)?),
            _ => Err(Trouble::Invalid),
        }
    }

    fn apply_whole(&mut self, left: &Num, op: Op, right: &Num) -> Answer {
        let word = self.word;
        let (a, b) = (left.to_i128().unwrap_or(0), right.to_i128().unwrap_or(0));
        let (x, y) = (word.take(a), word.take(b));
        let size = word.bits();
        let out: i128 = match op {
            Op::Add => a + b,
            Op::Sub => a - b,
            Op::Mul => a.wrapping_mul(b),
            Op::Div | Op::Mod if b == 0 => return Err(if a == 0 || op == Op::Mod { Trouble::Undefined } else { Trouble::Zero }),
            Op::Div => a / b,
            Op::Mod => a % b,
            Op::And => (x & y) as i128,
            Op::Or => (x | y) as i128,
            Op::Xor => (x ^ y) as i128,
            Op::Nand => !(x & y) as i128,
            Op::Nor => !(x | y) as i128,
            Op::Left | Op::Right => {
                let to_left = op == Op::Left;
                if b < 0 {
                    return Err(Trouble::Undefined);
                }
                match self.shift {
                    Shift::Arithmetic | Shift::Logical if b >= size as i128 => {
                        if self.shift == Shift::Arithmetic && !to_left && a < 0 { -1 } else { 0 }
                    }
                    Shift::Arithmetic | Shift::Logical if to_left => (x << b) as i128,
                    Shift::Arithmetic => (word.signed(x) >> b) as i128,
                    Shift::Logical => (x >> b) as i128,
                    Shift::Rotate => {
                        let by = (b % size as i128) as u32;
                        let by = if to_left { by } else { (size - by) % size };
                        if by == 0 { x as i128 } else { ((x << by) | (x >> (size - by))) as i128 }
                    }
                    Shift::Carry => {
                        // One bit more takes part.
                        let (mut bits, mut carry) = (x, self.carry);
                        for _ in 0..b % (size as i128 + 1) {
                            if to_left {
                                let out = bits >> (size - 1) & 1 == 1;
                                bits = (bits << 1 | carry as u64) & word.mask();
                                carry = out;
                            } else {
                                let out = bits & 1 == 1;
                                bits = bits >> 1 | (carry as u64) << (size - 1);
                                carry = out;
                            }
                        }
                        self.carry = carry;
                        bits as i128
                    }
                }
            }
            _ => return Err(Trouble::Invalid),
        };
        Ok(Num::from(word.signed(word.take(out))))
    }

    /// Does what is waiting and weighs at least as much, up to an open parenthesis.
    fn settle(&mut self, mut value: Num, weight: u8) -> Answer {
        while let Some(Item::Op(_, op)) = self.stack.last()
            && op.weight(self.mode) >= weight
        {
            let Some(Item::Op(left, op)) = self.stack.pop() else { break };
            value = self.apply(&left, op, &value)?;
        }
        Ok(value)
    }

    fn operation(&mut self, op: Op) {
        let waiting = self.operand.is_none() && self.typed.is_empty();
        if self.done {
            let (value, text) = (self.value.clone(), self.write(&self.value));
            self.restart();
            self.value = value;
            self.operand = Some(text);
        } else if waiting && matches!(self.stack.last(), Some(Item::Op(..))) {
            // Changed their mind.
            if let Some(Item::Op(left, _)) = self.stack.pop() {
                self.pieces.pop();
                return self.put(left, op);
            }
        }
        let (value, text) = (self.value(), self.piece());
        self.pieces.push(text);
        self.put(value, op);
    }

    fn put(&mut self, value: Num, op: Op) {
        match self.settle(value, op.weight(self.mode)) {
            Ok(value) => {
                self.typed.clear();
                self.operand = None;
                self.value = value.clone();
                // What is seen in the standard mode is what there is until now.
                if self.mode == Mode::Standard {
                    self.pieces = vec![self.write(&value)];
                }
                self.pieces.push(op.sign(self.mode).into());
                self.stack.push(Item::Op(value, op));
            }
            Err(trouble) => self.fail(trouble),
        }
    }

    fn open(&mut self) {
        if self.mode == Mode::Standard {
            return;
        }
        if self.done {
            self.restart();
        } else if self.operand.is_some() {
            // Without a sign in between, it is a product.
            self.operation(Op::Mul);
        }
        self.stack.push(Item::Open(self.pieces.len()));
        self.pieces.push("(".into());
        self.typed.clear();
        self.operand = None;
        self.value = Num::default();
    }

    fn close(&mut self) {
        if self.open_parentheses() == 0 || self.done {
            return;
        }
        let (value, text) = (self.value(), self.piece());
        self.pieces.push(text);
        match self.settle(value, 0) {
            Ok(value) => {
                if let Some(Item::Open(at)) = self.stack.pop() {
                    let inside = self.pieces.split_off(at);
                    self.operand = Some(format!("({})", inside[1..].join(" ")));
                }
                self.typed.clear();
                self.value = value;
            }
            Err(trouble) => self.fail(trouble),
        }
    }

    fn equals(&mut self) {
        if self.done {
            // The last operation again.
            let Some((op, right)) = self.last.clone() else { return };
            let left = self.value.clone();
            let text = format!("{} {} {} =", self.write(&left), op.sign(self.mode), self.write(&right));
            self.pieces = vec![text.clone()];
            return match self.apply(&left, op, &right) {
                Ok(value) => self.finish(value, &text),
                Err(trouble) => self.fail(trouble),
            };
        }
        let value = self.value();
        let text = self.piece();
        self.last = match self.stack.last() {
            Some(Item::Op(_, op)) => Some((*op, value.clone())),
            _ => None,
        };
        self.pieces.push(text);
        let mut answer = Ok(value);
        while answer.is_ok() && !self.stack.is_empty() {
            answer = self.settle(answer.unwrap_or_default(), 0);
            if let Some(Item::Open(_)) = self.stack.last() {
                self.stack.pop();
                self.pieces.push(")".into());
            }
        }
        let last = self.last.take();
        match answer {
            Ok(value) => {
                self.pieces.push("=".into());
                let text = self.expression();
                self.finish(value, &text);
                self.last = last;
            }
            Err(trouble) => self.fail(trouble),
        }
    }

    fn finish(&mut self, value: Num, text: &str) {
        self.typed.clear();
        self.operand = Some(self.write(&value));
        self.value = value.clone();
        self.done = true;
        const MOST: usize = 100;
        self.history.insert(0, Past { text: text.to_owned(), value });
        self.history.truncate(MOST);
    }

    /// Takes a number from elsewhere: the memory, the history or the clipboard.
    pub fn take(&mut self, n: Num) {
        if self.trouble.is_some() {
            self.restart();
        }
        let n = if self.mode == Mode::Programmer { self.fit(&n) } else { n };
        self.begin();
        self.show(n);
    }

    /// Changes one bit of the number, for the programmer.
    pub fn flip(&mut self, bit: u32) {
        if self.trouble.is_none() && bit < self.word.bits() {
            let bits = self.word.take(self.value().to_i128().unwrap_or(0)) ^ (1 << bit);
            self.begin();
            self.show(Num::from(self.word.signed(bits)));
        }
    }

    pub fn bits(&self) -> u64 {
        self.word.take(self.value().to_i128().unwrap_or(0))
    }

    // Memory.

    pub fn store(&mut self) {
        if self.trouble.is_none() {
            self.memory.insert(0, self.value());
        }
    }

    /// Adds what is seen to one of those stored, or takes it away. Without any it begins one.
    pub fn change_memory(&mut self, at: usize, add: bool) {
        if self.trouble.is_some() {
            return;
        }
        let value = self.value();
        if self.memory.is_empty() {
            self.memory.push(Num::default());
        }
        if let Some(kept) = self.memory.get_mut(at)
            && let Ok(n) = if add { kept.add(&value) } else { kept.sub(&value) }
        {
            *kept = n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Presses the keys of a text. Letters are for those that have no sign.
    fn press(e: &mut Engine, keys: &str) {
        for c in keys.chars() {
            let key = match c {
                '0'..='9' => Key::Digit(c as u8 - b'0'),
                'A'..='F' => Key::Digit(c as u8 - b'A' + 10),
                '.' => Key::Point,
                '+' => Key::Op(Op::Add),
                '-' => Key::Op(Op::Sub),
                '*' => Key::Op(Op::Mul),
                '/' => Key::Op(Op::Div),
                '^' => Key::Op(Op::Pow),
                '=' => Key::Equals,
                '(' => Key::Open,
                ')' => Key::Close,
                '%' => Key::Percent,
                'n' => Key::Negate,
                'r' => Key::One(One::Sqrt),
                'q' => Key::One(One::Square),
                'i' => Key::One(One::Inverse),
                'c' => Key::ClearEntry,
                'k' => Key::Clear,
                'b' => Key::Back,
                '&' => Key::Op(Op::And),
                '|' => Key::Op(Op::Or),
                '<' => Key::Op(Op::Left),
                '>' => Key::Op(Op::Right),
                '~' => Key::One(One::Not),
                ' ' => continue,
                _ => panic!("no key for {c}"),
            };
            e.press(key);
        }
    }

    fn after(mode: Mode, keys: &str) -> (String, String) {
        let mut e = Engine::new(mode, Style::default());
        press(&mut e, keys);
        (e.expression(), e.display().unwrap_or_else(|t| format!("{t:?}")))
    }

    fn shown(mode: Mode, keys: &str) -> String {
        after(mode, keys).1
    }

    #[test]
    fn the_standard_one_goes_in_order() {
        let s = |keys| shown(Mode::Standard, keys);
        assert_eq!(s("2+3*4="), "20");
        assert_eq!(after(Mode::Standard, "2+3*"), ("5 ×".into(), "5".into()));
        assert_eq!(after(Mode::Standard, "2+3="), ("2 + 3 =".into(), "5".into()));
        assert_eq!(s("2+3==="), "11");
        assert_eq!(s("5*="), "25");
        assert_eq!(s("8+-*2="), "16");
        assert_eq!(s("1234567"), "1,234,567");
        assert_eq!(s("0.10"), "0.10");
        assert_eq!(s(".5+.5="), "1");
        assert_eq!(s("7+3=2"), "2");
        assert_eq!(s("7+3=*2="), "20");
        assert_eq!(s("12345678901234567890"), "1,234,567,890,123,456");
    }

    #[test]
    fn percentages_are_of_the_first_number() {
        let s = |keys| shown(Mode::Standard, keys);
        assert_eq!(s("200+10%="), "220");
        assert_eq!(s("200-10%"), "20");
        assert_eq!(s("200*10%="), "20");
        assert_eq!(s("50%"), "0");
    }

    #[test]
    fn functions_are_written_in_the_expression() {
        assert_eq!(after(Mode::Standard, "9r"), ("".into(), "3".into()));
        assert_eq!(after(Mode::Standard, "9r+"), ("3 +".into(), "3".into()));
        assert_eq!(after(Mode::Scientific, "9r+1="), ("√(9) + 1 =".into(), "4".into()));
        assert_eq!(after(Mode::Scientific, "2qq="), ("sqr(sqr(2)) =".into(), "16".into()));
        assert_eq!(after(Mode::Scientific, "(1+2)q="), ("sqr(1 + 2) =".into(), "9".into()));
        assert_eq!(shown(Mode::Standard, "5n"), "-5");
        assert_eq!(shown(Mode::Standard, "5+3n="), "2");
        assert_eq!(shown(Mode::Standard, "4i"), "0.25");
    }

    #[test]
    fn the_scientific_one_knows_what_goes_first() {
        let s = |keys| shown(Mode::Scientific, keys);
        assert_eq!(after(Mode::Scientific, "2+3*4="), ("2 + 3 × 4 =".into(), "14".into()));
        assert_eq!(s("(2+3)*4="), "20");
        assert_eq!(s("2*3^2="), "18");
        assert_eq!(s("2^3^2="), "64");
        assert_eq!(after(Mode::Scientific, "2*(3+4="), ("2 × ( 3 + 4 ) =".into(), "14".into()));
        assert_eq!(s("2(3+4)="), "14");
        assert_eq!(after(Mode::Scientific, "(1+2)*("), ("(1 + 2) × (".into(), "0".into()));
        assert_eq!(s("10-2-3="), "5");
    }

    #[test]
    fn what_cannot_be_done_is_said_and_forgotten() {
        assert_eq!(shown(Mode::Standard, "5/0="), "Zero");
        assert_eq!(shown(Mode::Standard, "0/0="), "Undefined");
        assert_eq!(shown(Mode::Standard, "5/0=+"), "Zero");
        assert_eq!(shown(Mode::Standard, "5/0=7"), "7");
        assert_eq!(shown(Mode::Standard, "5nr"), "Invalid");
        assert_eq!(shown(Mode::Standard, "5/0=k"), "0");
    }

    #[test]
    fn what_is_written_can_be_corrected() {
        let s = |keys| shown(Mode::Standard, keys);
        assert_eq!(s("123bb"), "1");
        assert_eq!(s("1b"), "0");
        assert_eq!(s("5+3c4="), "9");
        assert_eq!(s("5+3k"), "0");
        assert_eq!(s("5+3c="), "5");
        assert_eq!(after(Mode::Standard, "5+3=b"), ("".into(), "8".into()));
    }

    #[test]
    fn the_programmer_works_with_bits() {
        let mut e = Engine::new(Mode::Programmer, Style::default());
        press(&mut e, "255");
        assert_eq!(e.write_in(&e.value(), Base::Hex), "FF");
        assert_eq!(e.write_in(&e.value(), Base::Bin), "1111 1111");
        assert_eq!(e.write_in(&e.value(), Base::Oct), "377");
        e.set_word(Word::Byte);
        assert_eq!(e.display().unwrap(), "-1");
        e.press(Key::Clear);
        press(&mut e, "127+1=");
        assert_eq!(e.display().unwrap(), "-128");
        e.set_word(Word::Quad);
        e.press(Key::Clear);
        press(&mut e, "~");
        assert_eq!(e.write_in(&e.value(), Base::Hex), "FFFF FFFF FFFF FFFF");
        e.press(Key::Clear);
        press(&mut e, "1|6&3=");
        assert_eq!(e.display().unwrap(), "3");
        e.press(Key::Clear);
        press(&mut e, "7/2=");
        assert_eq!(e.display().unwrap(), "3");
        e.press(Key::Clear);
        e.flip(3);
        assert_eq!((e.display().unwrap(), e.bits()), ("8".into(), 8));
        e.set_base(Base::Hex);
        e.press(Key::Clear);
        press(&mut e, "A+F=");
        assert_eq!(e.display().unwrap(), "19");
    }

    #[test]
    fn bits_move_in_four_ways() {
        let go = |shift, word, start: i64, keys: &str| {
            let mut e = Engine::new(Mode::Programmer, Style::default());
            (e.word, e.shift) = (word, shift);
            e.take(Num::from(start));
            press(&mut e, keys);
            e.value().to_i128().unwrap()
        };
        assert_eq!(go(Shift::Arithmetic, Word::Byte, -8, ">1="), -4);
        assert_eq!(go(Shift::Logical, Word::Byte, -8, ">1="), 124);
        assert_eq!(go(Shift::Rotate, Word::Byte, -127, "<1="), 3);
        assert_eq!(go(Shift::Rotate, Word::Quad, 1, ">1="), i64::MIN as i128);
        assert_eq!(go(Shift::Carry, Word::Byte, -128, "<1="), 0);
        assert_eq!(go(Shift::Carry, Word::Byte, -128, "<2="), 1);
        assert_eq!(go(Shift::Logical, Word::Byte, 1, "<9="), 0);
    }

    #[test]
    fn memory_and_history_remember() {
        let mut e = Engine::new(Mode::Standard, Style::default());
        press(&mut e, "5");
        e.store();
        e.change_memory(0, true);
        assert_eq!(e.memory, [Num::from(10)]);
        press(&mut e, "+1=");
        e.take(e.memory[0].clone());
        press(&mut e, "*2=");
        assert_eq!(e.display().unwrap(), "20");
        let past: Vec<&str> = e.history.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(past, ["10 × 2 =", "5 + 1 ="]);
        // Another mode begins with the same number.
        e.set_mode(Mode::Scientific);
        press(&mut e, "+1=");
        assert_eq!(e.display().unwrap(), "21");
    }
}
