//! Reading what someone writes as a sum or as a function of `x`.

/// What there is to work out. Kept as a tree, because it is worked out thousands of times.
#[derive(Clone, Debug, PartialEq)]
pub enum Tree {
    Number(f64),
    /// `x`, or one of the letters that can be moved.
    Letter(char),
    Minus(Box<Tree>),
    Two(char, Box<Tree>, Box<Tree>),
    Call(&'static str, Box<Tree>),
}

/// A line to draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// The height for each `x`.
    Height(Tree),
    /// Straight up, at an `x`.
    Upright(Tree),
}

const CALLS: [&str; 22] = [
    "asinh", "acosh", "atanh", "sinh", "cosh", "tanh", "asin", "acos", "atan", "sin", "cos", "tan", "sqrt", "cbrt", "log", "ln", "exp", "abs", "floor",
    "ceil", "sign", "round",
];

struct Reader {
    text: Vec<char>,
    at: usize,
}

impl Reader {
    fn new(text: &str) -> Self {
        // The same things are written in several ways.
        let text = text.to_lowercase().replace(['×', '·'], "*").replace('÷', "/").replace('−', "-").replace('π', "pi").replace('√', "sqrt").replace('²', "^2").replace('³', "^3");
        Self { text: text.chars().filter(|c| !c.is_whitespace()).collect(), at: 0 }
    }

    fn next(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let there = self.next() == Some(c);
        self.at += there as usize;
        there
    }

    fn sum(&mut self) -> Option<Tree> {
        let mut left = self.product()?;
        while let Some(op @ ('+' | '-')) = self.next() {
            self.at += 1;
            left = Tree::Two(op, left.into(), self.product()?.into());
        }
        Some(left)
    }

    fn product(&mut self) -> Option<Tree> {
        let mut left = self.sign()?;
        loop {
            match self.next() {
                Some(op @ ('*' | '/' | '%')) => {
                    self.at += 1;
                    left = Tree::Two(op, left.into(), self.sign()?.into());
                }
                // Together, as in 2x or 3(x + 1).
                Some(c) if c.is_alphanumeric() || c == '(' => left = Tree::Two('*', left.into(), self.power()?.into()),
                _ => return Some(left),
            }
        }
    }

    fn sign(&mut self) -> Option<Tree> {
        if self.eat('-') {
            return Some(Tree::Minus(self.sign()?.into()));
        }
        self.eat('+');
        self.power()
    }

    fn power(&mut self) -> Option<Tree> {
        let base = self.one()?;
        // From right to left, as it is written by hand.
        if self.eat('^') { Some(Tree::Two('^', base.into(), self.sign()?.into())) } else { Some(base) }
    }

    fn one(&mut self) -> Option<Tree> {
        let c = self.next()?;
        if c.is_ascii_digit() || c == '.' || c == ',' {
            let start = self.at;
            while self.next().is_some_and(|c| c.is_ascii_digit() || c == '.' || c == ',') {
                self.at += 1;
            }
            let text: String = self.text[start..self.at].iter().collect();
            return text.replace(',', ".").parse().ok().map(Tree::Number);
        }
        if self.eat('(') {
            let inside = self.sum()?;
            // The last one may be missing while it is being written.
            return (self.eat(')') || self.next().is_none()).then_some(inside);
        }
        let rest: String = self.text[self.at..].iter().collect();
        if let Some(call) = CALLS.into_iter().find(|name| rest.starts_with(name)) {
            self.at += call.len();
            // Without parentheses it takes what comes next: sin 2x.
            let inside = if self.next() == Some('(') { self.one()? } else { self.power()? };
            return Some(Tree::Call(call, inside.into()));
        }
        if rest.starts_with("pi") {
            self.at += 2;
            return Some(Tree::Number(std::f64::consts::PI));
        }
        self.at += 1;
        match c {
            'e' => Some(Tree::Number(std::f64::consts::E)),
            'a'..='z' if c != 'y' => Some(Tree::Letter(c)),
            _ => None,
        }
    }
}

impl Tree {
    pub fn at(&self, x: f64, letters: &[f64; 26]) -> f64 {
        match self {
            Self::Number(n) => *n,
            Self::Letter('x') => x,
            Self::Letter(c) => letters[(*c as usize - 'a' as usize).min(25)],
            Self::Minus(a) => -a.at(x, letters),
            Self::Two(op, a, b) => {
                let (a, b) = (a.at(x, letters), b.at(x, letters));
                match op {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    '/' => a / b,
                    '%' => a % b,
                    // An odd root of a negative number has an answer.
                    _ if a < 0.0 && b.fract() != 0.0 && ((1.0 / b).round() - 1.0 / b).abs() < 1e-9 && (1.0 / b).round() % 2.0 != 0.0 => -(-a).powf(b),
                    _ => a.powf(b),
                }
            }
            Self::Call(name, a) => {
                let a = a.at(x, letters);
                match *name {
                    "sin" => a.sin(),
                    "cos" => a.cos(),
                    "tan" => a.tan(),
                    "asin" => a.asin(),
                    "acos" => a.acos(),
                    "atan" => a.atan(),
                    "sinh" => a.sinh(),
                    "cosh" => a.cosh(),
                    "tanh" => a.tanh(),
                    "asinh" => a.asinh(),
                    "acosh" => a.acosh(),
                    "atanh" => a.atanh(),
                    "sqrt" => a.sqrt(),
                    "cbrt" => a.cbrt(),
                    "log" => a.log10(),
                    "ln" => a.ln(),
                    "exp" => a.exp(),
                    "abs" => a.abs(),
                    "floor" => a.floor(),
                    "ceil" => a.ceil(),
                    "round" => a.round(),
                    _ => if a == 0.0 { 0.0 } else { a.signum() },
                }
            }
        }
    }

    fn letters(&self, into: &mut Vec<char>) {
        match self {
            Self::Letter(c) if *c != 'x' && !into.contains(c) => into.push(*c),
            Self::Minus(a) | Self::Call(_, a) => a.letters(into),
            Self::Two(_, a, b) => {
                a.letters(into);
                b.letters(into);
            }
            _ => {}
        }
    }
}

impl Line {
    /// The letters besides `x`, which the user can move.
    pub fn letters(&self) -> Vec<char> {
        let mut found = Vec::new();
        match self {
            Self::Height(t) | Self::Upright(t) => t.letters(&mut found),
        }
        found.sort();
        found
    }
}

/// `y = x^2`, `f(x) = x^2`, `x^2` or `x = 3`. `None` while it does not mean anything.
pub fn read(text: &str) -> Option<Line> {
    let whole = |text: &str| {
        let mut reader = Reader::new(text);
        let tree = reader.sum()?;
        reader.next().is_none().then_some(tree)
    };
    let Some((left, right)) = text.split_once('=') else { return whole(text).map(Line::Height) };
    let left: String = left.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    match left.as_str() {
        "y" | "f(x)" | "g(x)" | "h(x)" => whole(right).map(Line::Height),
        "x" => {
            let tree = whole(right)?;
            let mut all = Vec::new();
            tree.letters(&mut all);
            Some(Line::Upright(tree))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, x: f64) -> f64 {
        let Some(Line::Height(tree)) = read(text) else { panic!("{text} does not mean anything") };
        let mut letters = [1.0; 26];
        letters[0] = 3.0;
        tree.at(x, &letters)
    }

    #[test]
    fn functions_are_read_as_they_are_written() {
        assert_eq!(at("y = x^2", 3.0), 9.0);
        assert_eq!(at("2x + 1", 3.0), 7.0);
        assert_eq!(at("-x²", 3.0), -9.0);
        assert_eq!(at("f(x)=3(x+1)(x-1)", 2.0), 9.0);
        assert_eq!(at("2^3^2", 0.0), 512.0);
        assert_eq!(at("a x", 2.0), 6.0);
        assert_eq!(at("x^-1", 4.0), 0.25);
        assert_eq!(at("√x + 1,5", 4.0), 3.5);
        assert!((at("sin(pi x)", 0.5) - 1.0).abs() < 1e-12);
        assert!((at("ln e", 0.0) - 1.0).abs() < 1e-12);
        assert_eq!(at("x^(1/3)", -8.0), -2.0);
        assert_eq!(at("6/2x", 3.0), 9.0);
        assert_eq!(at("(x+1", 1.0), 2.0);
    }

    #[test]
    fn what_means_nothing_is_not_drawn() {
        for text in ["", "=", "y =", "x +", "2..3", "sin", "y = y", "z(x) = 2", "x)"] {
            assert_eq!(read(text), None, "{text}");
        }
        assert_eq!(read("x = 3"), Some(Line::Upright(Tree::Number(3.0))));
        assert_eq!(read("y = a x + b").unwrap().letters(), ['a', 'b']);
    }
}
