//! What can be turned into something else, and by how much.

use crate::number::Num;
use velora_core::i18n::tr;

pub type Text = (&'static str, &'static str);

/// One of the things a quantity can be measured in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    pub name: Text,
    pub short: &'static str,
    /// How many of the first unit of its kind it is worth.
    pub worth: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Kind {
    pub name: Text,
    pub glyph: char,
    pub units: &'static [Unit],
    /// The two that are chosen at first.
    pub first: (usize, usize),
    /// Things everybody has seen, to have an idea: what one is worth.
    pub like: &'static [(Text, f64)],
    /// Whether it can be less than nothing.
    pub below: bool,
}

const fn u(en: &'static str, es: &'static str, short: &'static str, worth: &'static str) -> Unit {
    Unit { name: (en, es), short, worth }
}

/// Their numbers do not come from a proportion.
pub const TEMPERATURE: usize = 3;

pub const KINDS: &[Kind] = &[
    Kind {
        name: ("Volume", "Volumen"),
        glyph: '\u{EB42}',
        units: &[
            u("Millilitres", "Mililitros", "ml", "0.001"),
            u("Cubic centimetres", "Centímetros cúbicos", "cm³", "0.001"),
            u("Litres", "Litros", "l", "1"),
            u("Cubic metres", "Metros cúbicos", "m³", "1000"),
            u("Teaspoons (US)", "Cucharaditas (EE. UU.)", "tsp", "0.00492892159375"),
            u("Tablespoons (US)", "Cucharadas (EE. UU.)", "tbsp", "0.01478676478125"),
            u("Fluid ounces (US)", "Onzas líquidas (EE. UU.)", "fl oz", "0.0295735295625"),
            u("Cups (US)", "Tazas (EE. UU.)", "cup", "0.2365882365"),
            u("Pints (US)", "Pintas (EE. UU.)", "pt", "0.473176473"),
            u("Quarts (US)", "Cuartos (EE. UU.)", "qt", "0.946352946"),
            u("Gallons (US)", "Galones (EE. UU.)", "gal", "3.785411784"),
            u("Cubic inches", "Pulgadas cúbicas", "in³", "0.016387064"),
            u("Cubic feet", "Pies cúbicos", "ft³", "28.316846592"),
            u("Cubic yards", "Yardas cúbicas", "yd³", "764.554857984"),
            u("Teaspoons (UK)", "Cucharaditas (R. U.)", "tsp UK", "0.00591938802083333333333333"),
            u("Tablespoons (UK)", "Cucharadas (R. U.)", "tbsp UK", "0.0177581640625"),
            u("Fluid ounces (UK)", "Onzas líquidas (R. U.)", "fl oz UK", "0.0284130625"),
            u("Pints (UK)", "Pintas (R. U.)", "pt UK", "0.56826125"),
            u("Quarts (UK)", "Cuartos (R. U.)", "qt UK", "1.1365225"),
            u("Gallons (UK)", "Galones (R. U.)", "gal UK", "4.54609"),
        ],
        first: (0, 4),
        like: &[(("coffee cups", "tazas de café"), 0.2365882), (("bathtubs", "bañeras"), 378.5412), (("swimming pools", "piscinas"), 3_750_000.0)],
        below: false,
    },
    Kind {
        name: ("Length", "Longitud"),
        glyph: '\u{ECC6}',
        units: &[
            u("Nanometres", "Nanómetros", "nm", "1e-9"),
            u("Microns", "Micras", "µm", "1e-6"),
            u("Millimetres", "Milímetros", "mm", "0.001"),
            u("Centimetres", "Centímetros", "cm", "0.01"),
            u("Metres", "Metros", "m", "1"),
            u("Kilometres", "Kilómetros", "km", "1000"),
            u("Inches", "Pulgadas", "in", "0.0254"),
            u("Feet", "Pies", "ft", "0.3048"),
            u("Yards", "Yardas", "yd", "0.9144"),
            u("Miles", "Millas", "mi", "1609.344"),
            u("Nautical miles", "Millas náuticas", "nmi", "1852"),
        ],
        first: (3, 6),
        like: &[(("paperclips", "clips"), 0.035052), (("hands", "manos"), 0.18669), (("jumbo jets", "aviones jumbo"), 76.0)],
        below: false,
    },
    Kind {
        name: ("Weight and mass", "Peso y masa"),
        glyph: '\u{E7B8}',
        units: &[
            u("Carats", "Quilates", "ct", "0.0002"),
            u("Milligrams", "Miligramos", "mg", "1e-6"),
            u("Centigrams", "Centigramos", "cg", "1e-5"),
            u("Decigrams", "Decigramos", "dg", "0.0001"),
            u("Grams", "Gramos", "g", "0.001"),
            u("Decagrams", "Decagramos", "dag", "0.01"),
            u("Hectograms", "Hectogramos", "hg", "0.1"),
            u("Kilograms", "Kilogramos", "kg", "1"),
            u("Metric tonnes", "Toneladas métricas", "t", "1000"),
            u("Ounces", "Onzas", "oz", "0.028349523125"),
            u("Pounds", "Libras", "lb", "0.45359237"),
            u("Stone", "Stones", "st", "6.35029318"),
            u("Short tons (US)", "Toneladas cortas (EE. UU.)", "ton", "907.18474"),
            u("Long tons (UK)", "Toneladas largas (R. U.)", "ton UK", "1016.0469088"),
        ],
        first: (7, 10),
        like: &[(("snowflakes", "copos de nieve"), 0.000002), (("soccer balls", "balones de fútbol"), 0.4325), (("elephants", "elefantes"), 4000.0), (("whales", "ballenas"), 90_000.0)],
        below: false,
    },
    Kind {
        name: ("Temperature", "Temperatura"),
        glyph: '\u{E9CA}',
        units: &[u("Celsius", "Celsius", "°C", "1"), u("Fahrenheit", "Fahrenheit", "°F", "1"), u("Kelvin", "Kelvin", "K", "1")],
        first: (0, 1),
        like: &[],
        below: true,
    },
    Kind {
        name: ("Energy", "Energía"),
        glyph: '\u{ECAD}',
        units: &[
            u("Electron volts", "Electronvoltios", "eV", "1.602176634e-19"),
            u("Joules", "Julios", "J", "1"),
            u("Kilojoules", "Kilojulios", "kJ", "1000"),
            u("Thermal calories", "Calorías", "cal", "4.184"),
            u("Food calories", "Kilocalorías", "kcal", "4184"),
            u("Foot-pounds", "Pies-libra", "ft·lb", "1.3558179483314004"),
            u("British thermal units", "Unidades térmicas británicas", "BTU", "1055.05585262"),
            u("Kilowatt hours", "Kilovatios hora", "kWh", "3600000"),
        ],
        first: (1, 4),
        like: &[(("batteries", "pilas"), 9000.0), (("bananas", "plátanos"), 439_614.0), (("slices of cake", "porciones de tarta"), 1_046_700.0)],
        below: true,
    },
    Kind {
        name: ("Area", "Área"),
        glyph: '\u{E809}',
        units: &[
            u("Square millimetres", "Milímetros cuadrados", "mm²", "1e-6"),
            u("Square centimetres", "Centímetros cuadrados", "cm²", "0.0001"),
            u("Square metres", "Metros cuadrados", "m²", "1"),
            u("Hectares", "Hectáreas", "ha", "10000"),
            u("Square kilometres", "Kilómetros cuadrados", "km²", "1000000"),
            u("Square inches", "Pulgadas cuadradas", "in²", "0.00064516"),
            u("Square feet", "Pies cuadrados", "ft²", "0.09290304"),
            u("Square yards", "Yardas cuadradas", "yd²", "0.83612736"),
            u("Acres", "Acres", "ac", "4046.8564224"),
            u("Square miles", "Millas cuadradas", "mi²", "2589988.110336"),
            u("Manzanas (Central America)", "Manzanas (Centroamérica)", "mz", "6972.249"),
        ],
        first: (2, 6),
        like: &[(("hands", "manos"), 0.012516104), (("sheets of paper", "hojas de papel"), 0.06032246), (("soccer fields", "campos de fútbol"), 10_869.66), (("castles", "castillos"), 100_000.0)],
        below: false,
    },
    Kind {
        name: ("Speed", "Velocidad"),
        glyph: '\u{EC4A}',
        units: &[
            u("Centimetres per second", "Centímetros por segundo", "cm/s", "0.01"),
            u("Metres per second", "Metros por segundo", "m/s", "1"),
            u("Kilometres per hour", "Kilómetros por hora", "km/h", "0.27777777777777777777777777777777777777777778"),
            u("Feet per second", "Pies por segundo", "ft/s", "0.3048"),
            u("Miles per hour", "Millas por hora", "mph", "0.44704"),
            u("Knots", "Nudos", "kn", "0.51444444444444444444444444444444444444444444"),
            u("Mach", "Mach", "M", "340.3"),
        ],
        first: (2, 4),
        like: &[(("turtles", "tortugas"), 0.0894), (("horses", "caballos"), 20.115), (("jets", "aviones"), 245.85)],
        below: false,
    },
    Kind {
        name: ("Time", "Tiempo"),
        glyph: '\u{E823}',
        units: &[
            u("Microseconds", "Microsegundos", "µs", "1e-6"),
            u("Milliseconds", "Milisegundos", "ms", "0.001"),
            u("Seconds", "Segundos", "s", "1"),
            u("Minutes", "Minutos", "min", "60"),
            u("Hours", "Horas", "h", "3600"),
            u("Days", "Días", "d", "86400"),
            u("Weeks", "Semanas", "wk", "604800"),
            u("Years", "Años", "yr", "31557600"),
        ],
        first: (4, 3),
        like: &[],
        below: false,
    },
    Kind {
        name: ("Power", "Potencia"),
        glyph: '\u{E945}',
        units: &[
            u("Watts", "Vatios", "W", "1"),
            u("Kilowatts", "Kilovatios", "kW", "1000"),
            u("Horsepower (US)", "Caballos de fuerza (EE. UU.)", "hp", "745.69987158227022"),
            u("Metric horsepower", "Caballos de vapor", "CV", "735.49875"),
            u("Foot-pounds/minute", "Pies-libra por minuto", "ft·lb/min", "0.0225969658055233"),
            u("BTUs/minute", "BTU por minuto", "BTU/min", "17.584264210333333333"),
        ],
        first: (0, 2),
        like: &[(("light bulbs", "bombillas"), 60.0), (("horses", "caballos"), 745.7), (("train engines", "locomotoras"), 2_982_799.486)],
        below: true,
    },
    Kind {
        name: ("Data", "Datos"),
        glyph: '\u{EDA2}',
        units: &[
            u("Bits", "Bits", "b", "0.125"),
            u("Bytes", "Bytes", "B", "1"),
            u("Kilobits", "Kilobits", "Kb", "125"),
            u("Kibibits", "Kibibits", "Kib", "128"),
            u("Kilobytes", "Kilobytes", "KB", "1000"),
            u("Kibibytes", "Kibibytes", "KiB", "1024"),
            u("Megabits", "Megabits", "Mb", "125000"),
            u("Mebibits", "Mebibits", "Mib", "131072"),
            u("Megabytes", "Megabytes", "MB", "1000000"),
            u("Mebibytes", "Mebibytes", "MiB", "1048576"),
            u("Gigabits", "Gigabits", "Gb", "125000000"),
            u("Gibibits", "Gibibits", "Gib", "134217728"),
            u("Gigabytes", "Gigabytes", "GB", "1000000000"),
            u("Gibibytes", "Gibibytes", "GiB", "1073741824"),
            u("Terabits", "Terabits", "Tb", "125000000000"),
            u("Tebibits", "Tebibits", "Tib", "137438953472"),
            u("Terabytes", "Terabytes", "TB", "1000000000000"),
            u("Tebibytes", "Tebibytes", "TiB", "1099511627776"),
            u("Petabytes", "Petabytes", "PB", "1000000000000000"),
            u("Pebibytes", "Pebibytes", "PiB", "1125899906842624"),
        ],
        first: (12, 8),
        like: &[(("floppy disks", "disquetes"), 1_474_560.0), (("CDs", "CD"), 734_003_200.0), (("DVDs", "DVD"), 5_046_586_572.8)],
        below: false,
    },
    Kind {
        name: ("Pressure", "Presión"),
        glyph: '\u{E9D9}',
        units: &[
            u("Atmospheres", "Atmósferas", "atm", "101325"),
            u("Bars", "Bares", "bar", "100000"),
            u("Kilopascals", "Kilopascales", "kPa", "1000"),
            u("Millimetres of mercury", "Milímetros de mercurio", "mmHg", "133.322387415"),
            u("Pascals", "Pascales", "Pa", "1"),
            u("Pounds per square inch", "Libras por pulgada cuadrada", "psi", "6894.757293168361"),
        ],
        first: (1, 5),
        like: &[],
        below: true,
    },
    Kind {
        name: ("Angle", "Ángulo"),
        glyph: '\u{E7AD}',
        units: &[
            u("Degrees", "Grados", "°", "1"),
            u("Radians", "Radianes", "rad", "57.295779513082320876798154814105170332405472466564"),
            u("Gradians", "Gradianes", "grad", "0.9"),
        ],
        first: (0, 1),
        like: &[],
        below: true,
    },
];

fn kelvin(n: &Num, unit: usize) -> Option<Num> {
    let zero = Num::parse("273.15")?;
    match unit {
        0 => n.add(&zero).ok(),
        1 => n.sub(&Num::from(32)).ok()?.mul(&Num::from(5)).ok()?.div(&Num::from(9)).ok()?.add(&zero).ok(),
        _ => Some(n.clone()),
    }
}

fn from_kelvin(n: &Num, unit: usize) -> Option<Num> {
    let zero = Num::parse("273.15")?;
    match unit {
        0 => n.sub(&zero).ok(),
        1 => n.sub(&zero).ok()?.mul(&Num::from(9)).ok()?.div(&Num::from(5)).ok()?.add(&Num::from(32)).ok(),
        _ => Some(n.clone()),
    }
}

/// So many of a unit, in another one of the same kind.
pub fn convert(kind: usize, n: &Num, from: usize, to: usize) -> Option<Num> {
    if from == to {
        return Some(n.clone());
    }
    if kind == TEMPERATURE {
        return from_kelvin(&kelvin(n, from)?, to);
    }
    let units = KINDS.get(kind)?.units;
    let worth = |i: usize| Num::parse(units.get(i)?.worth);
    n.mul(&worth(from)?).ok()?.div(&worth(to)?).ok()
}

/// Other ways to say the same that give a number easy to read, and something everybody has seen.
pub fn about(kind: usize, n: &Num, from: usize, to: usize) -> Vec<String> {
    let what = &KINDS[kind];
    if n.is_zero() {
        return Vec::new();
    }
    let short = |v: f64| {
        let digits = if v.abs() >= 100.0 { 0 } else if v.abs() >= 10.0 { 1 } else { 2 };
        let n = Num::from_f64(format!("{v:.digits$}").parse().unwrap_or(v));
        crate::STYLE.with(|s| s.write(&n, 12, false))
    };
    let mut good: Vec<(f64, String)> = Vec::new();
    for (i, unit) in what.units.iter().enumerate().filter(|(i, _)| *i != from && *i != to) {
        let Some(v) = convert(kind, n, from, i).map(|v| v.to_f64()) else { continue };
        if (0.1..100_000.0).contains(&v.abs()) {
            // The nearest to a number of one or two digits.
            good.push(((v.abs().log10() - 0.8).abs(), format!("{} {}", short(v), unit.short)));
        }
    }
    good.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<String> = good.into_iter().take(2).map(|g| g.1).collect();
    let base = convert(kind, n, from, from).and_then(|n| Some(n.to_f64() * what.units[from].worth.parse::<f64>().ok()?));
    if let Some(base) = base {
        let like = what.like.iter().map(|(name, worth)| (name, base / worth)).filter(|(_, v)| *v >= 0.1).min_by(|a, b| (a.1.log10() - 0.5).abs().total_cmp(&(b.1.log10() - 0.5).abs()));
        if let Some((name, v)) = like.filter(|(_, v)| *v < 1e7) {
            out.push(format!("{} {}", short(v), tr(name.0, name.1)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::number::Style;

    fn turn(kind: &str, n: &str, from: &str, to: &str) -> String {
        let k = KINDS.iter().position(|k| k.name.0 == kind).unwrap();
        let at = |short: &str| KINDS[k].units.iter().position(|u| u.short == short).unwrap();
        Style::default().write(&convert(k, &Num::parse(n).unwrap(), at(from), at(to)).unwrap(), 12, false)
    }

    #[test]
    fn well_known_quantities() {
        assert_eq!(turn("Length", "1", "mi", "km"), "1.609344");
        assert_eq!(turn("Length", "30.48", "cm", "ft"), "1");
        assert_eq!(turn("Temperature", "100", "°C", "°F"), "212");
        assert_eq!(turn("Temperature", "-40", "°F", "°C"), "-40");
        assert_eq!(turn("Temperature", "0", "K", "°C"), "-273.15");
        assert_eq!(turn("Weight and mass", "1", "kg", "lb"), "2.20462262185");
        assert_eq!(turn("Data", "1", "GiB", "MB"), "1,073.741824");
        assert_eq!(turn("Speed", "100", "km/h", "mph"), "62.1371192237");
        assert_eq!(turn("Angle", "180", "°", "rad"), "3.14159265359");
        assert_eq!(turn("Volume", "1", "gal", "l"), "3.785411784");
        assert_eq!(turn("Area", "1", "mz", "m²"), "6,972.249");
        assert_eq!(turn("Pressure", "1", "atm", "mmHg"), "759.999891726");
    }

    #[test]
    fn the_list_is_sound() {
        assert_eq!(KINDS[TEMPERATURE].name.0, "Temperature");
        for kind in KINDS {
            assert!(kind.first.0 != kind.first.1 && kind.first.0.max(kind.first.1) < kind.units.len(), "{}", kind.name.0);
            for unit in kind.units {
                assert!(Num::parse(unit.worth).is_some_and(|n| !n.is_zero()), "{}", unit.name.0);
            }
            let mut names: Vec<_> = kind.units.iter().map(|u| u.short).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), kind.units.len(), "{}", kind.name.0);
        }
    }

    #[test]
    fn there_is_always_something_to_compare_with() {
        let all = about(1, &Num::from(100), 3, 6);
        assert_eq!(all.len(), 3, "{all:?}");
        assert!(about(1, &Num::from(0), 3, 6).is_empty());
    }
}
