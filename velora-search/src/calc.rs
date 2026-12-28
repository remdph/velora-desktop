//! Sums and unit conversions typed into the search box.

/// The answer, when the text is something to work out.
pub fn answer(text: &str) -> Option<String> {
    convert(text).or_else(|| {
        let text = text.trim().trim_end_matches('=').to_lowercase();
        // A number alone, or a word, is more likely a search.
        let sum = text.contains(['+', '*', '/', '^', '%', '×', '÷', '√', '(']) || text.chars().skip(1).any(|c| c == '-');
        if !sum || !text.contains(|c: char| c.is_ascii_digit() || c == 'π') {
            return None;
        }
        let mut parser = Parser { chars: text.chars().filter(|c| !c.is_whitespace()).collect(), at: 0, operations: 0 };
        let value = parser.sum()?;
        (parser.at == parser.chars.len() && parser.operations > 0 && value.is_finite()).then(|| format(value))
    })
}

/// Up to ten significant digits, without padding.
fn format(value: f64) -> String {
    if value != 0.0 && !(1e-6..1e15).contains(&value.abs()) {
        return format!("{value:.6e}");
    }
    let whole = value.abs().max(1.0).log10().floor() as usize;
    let decimals = if value.abs() < 1.0 { 10 } else { 10usize.saturating_sub(whole + 1).max(2) };
    let text = format!("{value:.decimals$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    if text == "-0" { "0".into() } else { text.into() }
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    operations: u32,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn take(&mut self, options: &[char]) -> Option<char> {
        let c = self.peek().filter(|c| options.contains(c))?;
        self.at += 1;
        Some(c)
    }

    fn word(&mut self, word: &str) -> bool {
        let word: Vec<char> = word.chars().collect();
        let found = self.chars[self.at..].starts_with(&word);
        if found {
            self.at += word.len();
        }
        found
    }

    fn sum(&mut self) -> Option<f64> {
        let mut left = self.product()?.0;
        while let Some(sign) = self.take(&['+', '-', '−']) {
            self.operations += 1;
            let (mut right, percent) = self.product()?;
            // "200 + 10%" means ten percent of those 200.
            if percent {
                right *= left;
            }
            left = if sign == '+' { left + right } else { left - right };
        }
        Some(left)
    }

    /// The value, and whether it was a percentage on its own.
    fn product(&mut self) -> Option<(f64, bool)> {
        let (mut left, mut percent) = self.power()?;
        loop {
            let of = percent && (self.word("of") || self.word("de"));
            let operator = if of { '*' } else { self.take(&['*', '×', '/', '÷']).unwrap_or(' ') };
            if operator == ' ' {
                return Some((left, percent));
            }
            self.operations += 1;
            percent = false;
            let right = self.power()?.0;
            left = if matches!(operator, '*' | '×') { left * right } else { left / right };
        }
    }

    fn power(&mut self) -> Option<(f64, bool)> {
        let negative = self.take(&['-', '−']).is_some();
        let mut value = self.atom()?;
        if self.take(&['^']).is_some() {
            self.operations += 1;
            value = value.powf(self.power()?.0);
        }
        let percent = self.take(&['%']).is_some();
        if percent {
            self.operations += 1;
            value /= 100.0;
        }
        Some((if negative { -value } else { value }, percent))
    }

    fn atom(&mut self) -> Option<f64> {
        if self.take(&['(']).is_some() {
            let value = self.sum()?;
            // The last one may be missing while it is being typed.
            return (self.take(&[')']).is_some() || self.at == self.chars.len()).then_some(value);
        }
        if self.take(&['√']).is_some() {
            self.operations += 1;
            return Some(self.atom()?.sqrt());
        }
        type Function = fn(f64) -> f64;
        const FUNCTIONS: [(&str, Function); 8] = [
            ("sqrt", f64::sqrt),
            ("raiz", f64::sqrt),
            ("sin", |v| v.to_radians().sin()),
            ("cos", |v| v.to_radians().cos()),
            ("tan", |v| v.to_radians().tan()),
            ("log", f64::log10),
            ("ln", f64::ln),
            ("abs", f64::abs),
        ];
        for (name, function) in FUNCTIONS {
            if self.word(name) {
                self.operations += 1;
                return Some(function(self.atom()?));
            }
        }
        if self.word("pi") || self.take(&['π']).is_some() {
            return Some(std::f64::consts::PI);
        }
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.' || c == ',') {
            self.at += 1;
        }
        number(&self.chars[start..self.at].iter().collect::<String>())
    }
}

/// Reads "1.5", "1,5" and "1,234.5".
fn number(text: &str) -> Option<f64> {
    let groups: Vec<&str> = text.split(',').collect();
    let thousands = groups.len() > 1
        && (1..=3).contains(&groups[0].len())
        && groups[1..].iter().all(|g| g.split('.').next().is_some_and(|g| g.len() == 3));
    let text = if thousands { text.replace(',', "") } else { text.replace(',', ".") };
    text.parse().ok()
}

/// Name of what is measured, size of the unit in it, symbol, and other ways to write it.
const UNITS: &[(&str, f64, &str, &[&str])] = &[
    ("length", 1.0, "m", &["meter", "meters", "metre", "metres", "metro", "metros"]),
    ("length", 1000.0, "km", &["kilometer", "kilometers", "kilometre", "kilometres", "kilometro", "kilometros"]),
    ("length", 0.01, "cm", &["centimeter", "centimeters", "centimetro", "centimetros"]),
    ("length", 0.001, "mm", &["millimeter", "millimeters", "milimetro", "milimetros"]),
    ("length", 1609.344, "mi", &["mile", "miles", "milla", "millas"]),
    ("length", 0.9144, "yd", &["yard", "yards", "yarda", "yardas"]),
    ("length", 0.3048, "ft", &["foot", "feet", "pie", "pies"]),
    ("length", 0.0254, "in", &["inch", "inches", "pulgada", "pulgadas", "\""]),
    ("mass", 1.0, "kg", &["kilo", "kilos", "kilogram", "kilograms", "kilogramo", "kilogramos"]),
    ("mass", 0.001, "g", &["gram", "grams", "gramo", "gramos"]),
    ("mass", 1000.0, "t", &["ton", "tons", "tonne", "tonnes", "tonelada", "toneladas"]),
    ("mass", 0.45359237, "lb", &["lbs", "pound", "pounds", "libra", "libras"]),
    ("mass", 0.028349523125, "oz", &["ounce", "ounces", "onza", "onzas"]),
    ("volume", 1.0, "l", &["liter", "liters", "litre", "litres", "litro", "litros"]),
    ("volume", 0.001, "ml", &["milliliter", "milliliters", "mililitro", "mililitros"]),
    ("volume", 3.785411784, "gal", &["gallon", "gallons", "galon", "galones"]),
    ("speed", 1.0, "km/h", &["kmh", "kph"]),
    ("speed", 1.609344, "mph", &["mi/h"]),
    ("speed", 3.6, "m/s", &[]),
    ("time", 1.0, "s", &["sec", "second", "seconds", "segundo", "segundos"]),
    ("time", 60.0, "min", &["minute", "minutes", "minuto", "minutos"]),
    ("time", 3600.0, "h", &["hour", "hours", "hora", "horas"]),
    ("time", 86400.0, "d", &["day", "days", "dia", "dias"]),
    ("data", 1.0, "KB", &["kilobyte", "kilobytes"]),
    ("data", 1024.0, "MB", &["megabyte", "megabytes", "mega", "megas"]),
    ("data", 1048576.0, "GB", &["gigabyte", "gigabytes", "giga", "gigas"]),
    ("data", 1073741824.0, "TB", &["terabyte", "terabytes", "tera", "teras"]),
    ("temperature", 1.0, "°C", &["c", "celsius", "centigrados"]),
    ("temperature", 2.0, "°F", &["f", "fahrenheit"]),
    ("temperature", 3.0, "K", &["kelvin"]),
];

/// "5 miles in km", "32 °F a °C".
fn convert(text: &str) -> Option<String> {
    let text = crate::rank::fold(text);
    let split = text.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | ' ')))?;
    let value = number(text[..split].trim().strip_prefix('-').unwrap_or(text[..split].trim()))?;
    let value = if text.trim_start().starts_with('-') { -value } else { value };
    let rest = &text[split..];
    let (from, to) = [" in ", " to ", " en ", " a ", "->"].iter().find_map(|word| rest.split_once(word))?;
    let unit = |name: &str| {
        let name = name.trim();
        UNITS.iter().find(|(_, _, symbol, names)| symbol.to_lowercase() == name || names.contains(&name))
    };
    let (from, to) = (unit(from)?, unit(to)?);
    if from.0 != to.0 {
        return None;
    }
    let result = if from.0 == "temperature" {
        let celsius = match from.1 {
            2.0 => (value - 32.0) / 1.8,
            3.0 => value - 273.15,
            _ => value,
        };
        match to.1 {
            2.0 => celsius * 1.8 + 32.0,
            3.0 => celsius + 273.15,
            _ => celsius,
        }
    } else {
        value * from.1 / to.1
    };
    Some(format!("{} {}", format((result * 1e6).round() / 1e6), to.2))
}

#[cfg(test)]
mod tests {
    use super::answer;

    fn is(text: &str, expected: &str) {
        assert_eq!(answer(text).as_deref(), Some(expected), "{text}");
    }

    #[test]
    fn works_out_sums() {
        is("2+2*3", "8");
        is("(2+2)*3 =", "12");
        is("2^3^2", "512");
        is("-3 + 5", "2");
        is("10/4", "2.5");
        is("√144", "12");
        is("sqrt(2)", "1.414213562");
        is("1/3", "0.3333333333");
        is("120 × 1.08", "129.6");
        is("1,234.5 * 2", "2469");
        is("3,5*2", "7");
        is("0.1+0.2", "0.3");
        is("(4+4", "8");
        is("sin(30)", "0.5");
    }

    #[test]
    fn understands_percentages() {
        is("15% of 85", "12.75");
        is("15% de 85", "12.75");
        is("200 + 10%", "220");
        is("200 - 10%", "180");
        is("50%*8", "4");
    }

    #[test]
    fn converts_units() {
        is("5 miles in km", "8.04672 km");
        is("32°f in °c", "0 °C");
        is("100 c a f", "212 °F");
        is("2 horas en minutos", "120 min");
        is("1 GB to MB", "1024 MB");
        is("180 cm in ft", "5.905512 ft");
        assert_eq!(answer("5 km in kg"), None);
    }

    #[test]
    fn leaves_searches_alone() {
        for text in ["", "2026", "factura", "velora-desktop", "c++", "/pdf", "a/b", "1/0", "2+", "report (1)", "-", "é-", "3 cosas en casa"] {
            assert_eq!(answer(text), None, "{text}");
        }
    }
}
