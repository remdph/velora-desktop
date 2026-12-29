//! What the money of each country is worth. The rates come once a day from the exchange-api project, which gives them
//! to everybody without conditions (CC0), and the last ones are kept for when there is no connection.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use velora_core::{log, net};

/// The same list in two places, in case one does not answer.
const SOURCES: [&str; 2] = [
    "https://cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@latest/v1/currencies/usd.min.json",
    "https://latest.currency-api.pages.dev/v1/currencies/usd.min.json",
];

/// Code, sign, and name in English and Spanish.
pub type Coin = (&'static str, &'static str, (&'static str, &'static str));

pub const COINS: &[Coin] = &[
    ("AED", "د.إ", ("United Arab Emirates - Dirham", "Emiratos Árabes Unidos - Dírham")),
    ("ARS", "$", ("Argentina - Peso", "Argentina - Peso")),
    ("AUD", "$", ("Australia - Dollar", "Australia - Dólar")),
    ("BGN", "лв", ("Bulgaria - Lev", "Bulgaria - Lev")),
    ("BOB", "Bs", ("Bolivia - Boliviano", "Bolivia - Boliviano")),
    ("BRL", "R$", ("Brazil - Real", "Brasil - Real")),
    ("BZD", "$", ("Belize - Dollar", "Belice - Dólar")),
    ("CAD", "$", ("Canada - Dollar", "Canadá - Dólar")),
    ("CHF", "Fr", ("Switzerland - Franc", "Suiza - Franco")),
    ("CLP", "$", ("Chile - Peso", "Chile - Peso")),
    ("CNY", "¥", ("China - Yuan", "China - Yuan")),
    ("COP", "$", ("Colombia - Peso", "Colombia - Peso")),
    ("CRC", "₡", ("Costa Rica - Colón", "Costa Rica - Colón")),
    ("CUP", "$", ("Cuba - Peso", "Cuba - Peso")),
    ("CZK", "Kč", ("Czech Republic - Koruna", "República Checa - Corona")),
    ("DKK", "kr", ("Denmark - Krone", "Dinamarca - Corona")),
    ("DOP", "$", ("Dominican Republic - Peso", "República Dominicana - Peso")),
    ("EGP", "£", ("Egypt - Pound", "Egipto - Libra")),
    ("EUR", "€", ("Europe - Euro", "Europa - Euro")),
    ("GBP", "£", ("United Kingdom - Pound", "Reino Unido - Libra")),
    ("GTQ", "Q", ("Guatemala - Quetzal", "Guatemala - Quetzal")),
    ("HKD", "$", ("Hong Kong - Dollar", "Hong Kong - Dólar")),
    ("HNL", "L", ("Honduras - Lempira", "Honduras - Lempira")),
    ("HTG", "G", ("Haiti - Gourde", "Haití - Gourde")),
    ("HUF", "Ft", ("Hungary - Forint", "Hungría - Forinto")),
    ("IDR", "Rp", ("Indonesia - Rupiah", "Indonesia - Rupia")),
    ("ILS", "₪", ("Israel - Shekel", "Israel - Séquel")),
    ("INR", "₹", ("India - Rupee", "India - Rupia")),
    ("ISK", "kr", ("Iceland - Króna", "Islandia - Corona")),
    ("JMD", "$", ("Jamaica - Dollar", "Jamaica - Dólar")),
    ("JPY", "¥", ("Japan - Yen", "Japón - Yen")),
    ("KRW", "₩", ("South Korea - Won", "Corea del Sur - Won")),
    ("MAD", "د.م.", ("Morocco - Dirham", "Marruecos - Dírham")),
    ("MXN", "$", ("Mexico - Peso", "México - Peso")),
    ("MYR", "RM", ("Malaysia - Ringgit", "Malasia - Ringgit")),
    ("NGN", "₦", ("Nigeria - Naira", "Nigeria - Naira")),
    ("NIO", "C$", ("Nicaragua - Córdoba", "Nicaragua - Córdoba")),
    ("NOK", "kr", ("Norway - Krone", "Noruega - Corona")),
    ("NZD", "$", ("New Zealand - Dollar", "Nueva Zelanda - Dólar")),
    ("PAB", "B/.", ("Panama - Balboa", "Panamá - Balboa")),
    ("PEN", "S/", ("Peru - Sol", "Perú - Sol")),
    ("PHP", "₱", ("Philippines - Peso", "Filipinas - Peso")),
    ("PKR", "Rs", ("Pakistan - Rupee", "Pakistán - Rupia")),
    ("PLN", "zł", ("Poland - Złoty", "Polonia - Esloti")),
    ("PYG", "₲", ("Paraguay - Guaraní", "Paraguay - Guaraní")),
    ("RON", "lei", ("Romania - Leu", "Rumanía - Leu")),
    ("RSD", "дин.", ("Serbia - Dinar", "Serbia - Dinar")),
    ("RUB", "₽", ("Russia - Ruble", "Rusia - Rublo")),
    ("SAR", "﷼", ("Saudi Arabia - Riyal", "Arabia Saudí - Riyal")),
    ("SEK", "kr", ("Sweden - Krona", "Suecia - Corona")),
    ("SGD", "$", ("Singapore - Dollar", "Singapur - Dólar")),
    ("THB", "฿", ("Thailand - Baht", "Tailandia - Baht")),
    ("TRY", "₺", ("Turkey - Lira", "Turquía - Lira")),
    ("TTD", "$", ("Trinidad and Tobago - Dollar", "Trinidad y Tobago - Dólar")),
    ("TWD", "$", ("Taiwan - Dollar", "Taiwán - Dólar")),
    ("UAH", "₴", ("Ukraine - Hryvnia", "Ucrania - Grivna")),
    ("USD", "$", ("United States - Dollar", "Estados Unidos - Dólar")),
    ("UYU", "$", ("Uruguay - Peso", "Uruguay - Peso")),
    ("VES", "Bs.", ("Venezuela - Bolívar", "Venezuela - Bolívar")),
    ("VND", "₫", ("Vietnam - Dong", "Vietnam - Dong")),
    ("ZAR", "R", ("South Africa - Rand", "Sudáfrica - Rand")),
];

/// How many of each one a dollar is worth, and the day of that.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rates {
    pub day: String,
    pub each: HashMap<String, f64>,
}

fn file() -> PathBuf {
    log::data_dir().join("rates.json")
}

fn read(text: &str) -> Option<Rates> {
    let all: Value = serde_json::from_str(text).ok()?;
    let given = all["usd"].as_object()?;
    let each: HashMap<String, f64> = COINS
        .iter()
        .filter_map(|(code, ..)| Some((code.to_string(), given.get(&code.to_lowercase())?.as_f64().filter(|r| *r > 0.0 && r.is_finite())?)))
        .collect();
    (each.len() > COINS.len() / 2).then(|| Rates { day: all["date"].as_str().unwrap_or_default().to_owned(), each })
}

/// The last ones there were.
pub fn kept() -> Option<Rates> {
    read(&std::fs::read_to_string(file()).ok()?)
}

/// Brings those of today. It takes a moment.
pub fn bring() -> Option<Rates> {
    for source in SOURCES {
        match net::get(source, 1 << 20, |_| {}) {
            Ok(data) => {
                let Some(rates) = read(&String::from_utf8_lossy(&data)) else { continue };
                let usd: serde_json::Map<String, Value> = rates.each.iter().map(|(k, v)| (k.to_lowercase(), json!(v))).collect();
                if let Err(e) = velora_core::config::write_json(&file(), &json!({ "date": rates.day, "usd": usd })) {
                    log!("rates: {e}");
                }
                return Some(rates);
            }
            Err(e) => log!("rates: {e:?}"),
        }
    }
    None
}

impl Rates {
    /// How many of `to` one of `from` is worth.
    pub fn between(&self, from: &str, to: &str) -> Option<f64> {
        Some(self.each.get(to)? / self.each.get(from)?)
    }
}

pub fn position(code: &str) -> Option<usize> {
    COINS.iter().position(|c| c.0 == code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_are_read_and_compared() {
        let mut usd = serde_json::Map::new();
        for (i, (code, ..)) in COINS.iter().enumerate() {
            usd.insert(code.to_lowercase(), json!(if *code == "USD" { 1.0 } else { 2.0 + i as f64 }));
        }
        usd.insert("hnl".into(), json!(26.0));
        usd.insert("eur".into(), json!(0.5));
        let rates = read(&json!({ "date": "2026-12-28", "usd": usd }).to_string()).unwrap();
        assert_eq!((rates.day.as_str(), rates.between("USD", "HNL"), rates.between("EUR", "HNL")), ("2026-12-28", Some(26.0), Some(52.0)));
        assert_eq!(rates.between("USD", "XXX"), None);
        assert_eq!(read("{}"), None);
        assert_eq!(read("not found"), None);
    }

    #[test]
    fn there_is_no_coin_twice_and_they_are_in_order() {
        let codes: Vec<_> = COINS.iter().map(|c| c.0).collect();
        let mut sorted = codes.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(codes, sorted);
    }

    /// Goes to the Internet.
    #[test]
    #[ignore]
    fn the_source_answers() {
        let rates = read(&String::from_utf8_lossy(&net::get(SOURCES[0], 1 << 20, |_| {}).unwrap())).unwrap();
        assert_eq!(rates.each.len(), COINS.len(), "{:?}", COINS.iter().filter(|c| !rates.each.contains_key(c.0)).map(|c| c.0).collect::<Vec<_>>());
    }
}
