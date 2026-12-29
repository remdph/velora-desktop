//! Following the line of a function on a paper.

pub use velora_core::formula::{Line, Tree, read};

/// Follows a line from side to side: pieces of points in the window, broken where the function is.
pub fn follow(tree: &Tree, letters: &[f64; 26], (x0, x1): (f64, f64), (y0, y1): (f64, f64), (width, height): (f32, f32)) -> Vec<Vec<(f32, f32)>> {
    let steps = (width as usize * 2).clamp(2, 8000);
    let to_y = |y: f64| height - ((y - y0) / (y1 - y0)) as f32 * height;
    let tall = y1 - y0;
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut piece: Vec<(f32, f32)> = Vec::new();
    let mut before: Option<(f64, f64)> = None;
    for i in 0..=steps {
        let x = x0 + (x1 - x0) * i as f64 / steps as f64;
        let y = tree.at(x, letters);
        let breaks = match before {
            // A jump from one side to the other that gets steeper the closer it is looked at is not a line.
            Some((px, py)) if y.is_finite() && (y - py).abs() > tall * 0.5 => {
                let middle = tree.at((px + x) / 2.0, letters);
                !middle.is_finite() || middle < y.min(py) - tall * 0.01 || middle > y.max(py) + tall * 0.01 || (y > 0.0) != (py > 0.0) && (y - py).abs() > tall * 2.0
            }
            _ => false,
        };
        if (!y.is_finite() || breaks) && !piece.is_empty() {
            out.push(std::mem::take(&mut piece));
        }
        if y.is_finite() {
            // Far out of sight it is all the same how far.
            let y = y.clamp(y0 - tall * 4.0, y1 + tall * 4.0);
            piece.push(((i as f32 / steps as f32) * width, to_y(y)));
            before = Some((x, y));
        } else {
            before = None;
        }
    }
    out.push(piece);
    out.retain(|p| p.len() > 1 && p.iter().any(|(_, y)| (-height..2.0 * height).contains(y)));
    out
}

/// Something worth being pointed at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Zero,
    Start,
    High,
    Low,
}

/// Where the line crosses the axes and where it turns, between two `x`.
pub fn marks(tree: &Tree, letters: &[f64; 26], (x0, x1): (f64, f64)) -> Vec<(Mark, f64, f64)> {
    const STEPS: usize = 1200;
    let f = |x: f64| tree.at(x, letters);
    let step = (x1 - x0) / STEPS as f64;
    let mut out = Vec::new();
    if x0 <= 0.0 && x1 >= 0.0 && f(0.0).is_finite() {
        out.push((Mark::Start, 0.0, f(0.0)));
    }
    // One that is flat has all of them everywhere.
    let flat = (0..40).all(|i| f(x0 + (x1 - x0) * i as f64 / 39.0) == f(x0));
    if flat {
        return out;
    }
    let near = |x: f64| if (x / step).abs() < 1e-6 { 0.0 } else { x };
    for i in 1..STEPS {
        let (a, b, c) = (x0 + (i - 1) as f64 * step, x0 + i as f64 * step, x0 + (i + 1) as f64 * step);
        let (fa, fb, fc) = (f(a), f(b), f(c));
        if !(fa.is_finite() && fb.is_finite() && fc.is_finite()) {
            continue;
        }
        if fb == 0.0 && fa != 0.0 {
            out.push((Mark::Zero, near(b), 0.0));
        } else if fa * fb < 0.0 {
            let (mut low, mut high) = (a, b);
            for _ in 0..60 {
                let middle = (low + high) / 2.0;
                if f(low) * f(middle) <= 0.0 { high = middle } else { low = middle }
            }
            // At a jump the sign changes too, without going through zero.
            if f(low).abs() < (fa.abs() + fb.abs()) * 1e-3 {
                out.push((Mark::Zero, near(low), 0.0));
            }
        }
        let turns = if fb > fa && fb >= fc { Some(Mark::High) } else if fb < fa && fb <= fc { Some(Mark::Low) } else { None };
        if let Some(mark) = turns {
            let better = |p: f64, q: f64| if mark == Mark::High { p > q } else { p < q };
            let (mut low, mut high) = (a, c);
            for _ in 0..80 {
                let (p, q) = (low + (high - low) / 3.0, high - (high - low) / 3.0);
                if better(f(p), f(q)) { high = q } else { low = p }
            }
            let x = (low + high) / 2.0;
            // Not at the edge of a break.
            if (f(x) - fb).abs() <= (fa - fb).abs().max((fc - fb).abs()) * 1.5 + 1e-9 && f(x + step * 0.01).is_finite() && f(x - step * 0.01).is_finite() {
                out.push((mark, near(x), f(x)));
            }
        }
        if out.len() > 40 {
            break;
        }
    }
    out
}

/// The distance between the lines of the paper: 1, 2 or 5 times a power of ten.
pub fn step(span: f64, most: f64) -> f64 {
    let rough = span / most.max(1.0);
    let power = 10f64.powf(rough.log10().floor());
    let times = rough / power;
    power * if times <= 1.0 { 1.0 } else if times <= 2.0 { 2.0 } else if times <= 5.0 { 5.0 } else { 10.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_break_where_the_function_does() {
        let pieces = |text: &str| {
            let Some(Line::Height(tree)) = read(text) else { panic!() };
            follow(&tree, &[1.0; 26], (-10.0, 10.0), (-10.0, 10.0), (400.0, 400.0)).len()
        };
        assert_eq!(pieces("x^2"), 1);
        assert_eq!(pieces("1/x"), 2);
        assert_eq!(pieces("sqrt(x)"), 1);
        assert_eq!(pieces("100"), 0);
        assert!((6..=8).contains(&pieces("tan(x)")), "{}", pieces("tan(x)"));
        assert_eq!(pieces("20 sin(5x)"), 1);
    }

    #[test]
    fn the_places_that_matter_are_found() {
        let find = |text: &str| {
            let Some(Line::Height(tree)) = read(text) else { panic!() };
            marks(&tree, &[1.0; 26], (-10.0, 10.0))
        };
        let all = find("x^2 - 4");
        let near = |mark: Mark, x: f64, y: f64| all.iter().any(|(m, a, b)| *m == mark && (a - x).abs() < 1e-3 && (b - y).abs() < 1e-3);
        assert!(near(Mark::Zero, 2.0, 0.0) && near(Mark::Zero, -2.0, 0.0) && near(Mark::Low, 0.0, -4.0) && near(Mark::Start, 0.0, -4.0));
        assert_eq!(all.len(), 4, "{all:?}");
        assert!(find("1/x").is_empty(), "{:?}", find("1/x"));
        assert_eq!(find("3").len(), 1);
    }

    #[test]
    fn the_paper_has_round_numbers() {
        assert_eq!((step(20.0, 10.0), step(17.0, 10.0), step(0.3, 10.0)), (2.0, 2.0, 0.05));
    }
}
