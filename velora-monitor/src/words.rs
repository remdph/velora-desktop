//! Amounts as people read them.

use velora_core::i18n::spanish;

/// A number with its decimals, with the mark of each language.
pub fn decimal(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    if spanish() { text.replace('.', ",") } else { text }
}

/// A count, with its thousands apart.
pub fn thousands(count: u32) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(if spanish() { '.' } else { ',' });
        }
        text.push(digit);
    }
    text
}

pub fn percent(part: f32) -> String {
    format!("{:.0} %", part * 100.0)
}

/// For lists, where small differences matter.
pub fn fine_percent(part: f32) -> String {
    let value = part as f64 * 100.0;
    if value == 0.0 { "0 %".into() } else if value < 0.05 { format!("{} %", decimal(0.1, 1)) } else { format!("{} %", decimal(value, 1)) }
}

/// As Windows counts them: a kilobyte is 1024.
pub fn bytes(amount: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (amount as f64, 0);
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let digits = if unit < 2 || value >= 100.0 { 0 } else { 1 };
    format!("{} {}", decimal(value, digits), UNITS[unit])
}

pub fn per_second(amount: f64) -> String {
    format!("{}/s", bytes(amount.max(0.0) as u64))
}

pub fn gigahertz(megahertz: f32) -> String {
    format!("{} GHz", decimal(megahertz as f64 / 1000.0, 2))
}

pub fn degrees(celsius: f32, fahrenheit: bool) -> String {
    if fahrenheit { format!("{:.0} °F", celsius * 1.8 + 32.0) } else { format!("{celsius:.0} °C") }
}

/// Days, hours and minutes.
pub fn time(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    if days > 0 { format!("{days} d {hours} h") } else if hours > 0 { format!("{hours} h {minutes} min") } else { format!("{minutes} min") }
}

/// The speed a module of memory was made for, which its maker puts in the name of the model.
pub fn rated_speed(part: &str) -> Option<u32> {
    const KNOWN: [u32; 28] = [
        2400, 2666, 2800, 2933, 3000, 3200, 3333, 3466, 3600, 3733, 3800, 4000, 4133, 4266, 4400, 4600, 4800, 5200, 5600,
        6000, 6200, 6400, 6600, 6800, 7200, 7600, 8000, 8400,
    ];
    let numbers = part.split(|c: char| !c.is_ascii_digit());
    numbers.filter_map(|n| n.parse().ok()).find(|n| KNOWN.contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_short_and_exact() {
        velora_core::i18n::set("en");
        assert_eq!([0, 999, 1000, 1536, 5 << 20, 1 << 30, 25_507_659_776].map(bytes), ["0 B", "999 B", "1 KB", "2 KB", "5.0 MB", "1.0 GB", "23.8 GB"]);
        assert_eq!([0.0, 0.0001, 0.0123, 1.0].map(fine_percent), ["0 %", "0.1 %", "1.2 %", "100.0 %"]);
        assert_eq!((degrees(59.4, false), degrees(100.0, true)), ("59 °C".into(), "212 °F".into()));
        assert_eq!([59, 3700, 90_000].map(time), ["0 min", "1 h 1 min", "1 d 1 h"]);
        assert_eq!(gigahertz(4391.0), "4.39 GHz");
        assert_eq!([7, 313, 6164, 1_155_944].map(thousands), ["7", "313", "6,164", "1,155,944"]);
    }

    #[test]
    fn modules_say_their_speed_in_their_name() {
        assert_eq!(["CMW16GX4M2C3200C16", "KF3200C16D4/16GX", "F4-3600C16-8GTZN", "M471A1K43CB1"].map(rated_speed), [Some(3200), Some(3200), Some(3600), None]);
    }
}
