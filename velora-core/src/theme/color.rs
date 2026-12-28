//! Colours, and how themes write them.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: a as f32 / 255.0 }
    }
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }
    pub const fn alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
    pub const fn faded(self, by: f32) -> Self {
        Self { a: self.a * by, ..self }
    }
    pub fn from_abgr(v: u32) -> Self {
        Self::rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8)
    }

    /// `#RRGGBB` or `#RRGGBBAA`.
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#').filter(|h| h.is_ascii())?;
        let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
        match hex.len() {
            6 => Some(Self::rgb(byte(0)?, byte(2)?, byte(4)?)),
            8 => Some(Self::rgba(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
            _ => None,
        }
    }

    pub fn hex(&self) -> String {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let (r, g, b, a) = (byte(self.r), byte(self.g), byte(self.b), byte(self.a));
        if a == 255 { format!("#{r:02X}{g:02X}{b:02X}") } else { format!("#{r:02X}{g:02X}{b:02X}{a:02X}") }
    }

    /// Hue in degrees, saturation and value from 0 to 1.
    pub fn hsv(&self) -> (f32, f32, f32) {
        let (max, min) = (self.r.max(self.g).max(self.b), self.r.min(self.g).min(self.b));
        let d = max - min;
        let hue = if d == 0.0 {
            0.0
        } else if max == self.r {
            60.0 * ((self.g - self.b) / d).rem_euclid(6.0)
        } else if max == self.g {
            60.0 * ((self.b - self.r) / d + 2.0)
        } else {
            60.0 * ((self.r - self.g) / d + 4.0)
        };
        (hue, if max == 0.0 { 0.0 } else { d / max }, max)
    }

    pub fn from_hsv(h: f32, s: f32, v: f32, a: f32) -> Self {
        let f = |n: f32| {
            let k = (n + h / 60.0).rem_euclid(6.0);
            v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
        };
        Self { r: f(5.0), g: f(3.0), b: f(1.0), a }
    }

    pub fn luminance(&self) -> f32 {
        0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b
    }
}

impl From<Color> for D2D1_COLOR_F {
    fn from(c: Color) -> Self {
        D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom(format!("bad colour {text}")))
    }
}

/// A colour as written in a theme, before the accent is known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    Fixed(Color),
    /// `accent`, or `accent/60` for 60 % opacity.
    Accent(f32),
    /// `system`: the accent chosen in Windows. Only meaningful for the accent itself.
    System,
}

pub fn parse_paint(text: &str) -> Option<Paint> {
    match text {
        "system" => Some(Paint::System),
        "accent" => Some(Paint::Accent(1.0)),
        _ => match text.strip_prefix("accent/") {
            Some(percent) => percent.parse::<f32>().ok().filter(|p| (0.0..=100.0).contains(p)).map(|p| Paint::Accent(p / 100.0)),
            None => Color::parse(text).map(Paint::Fixed),
        },
    }
}

pub const WHITE: Color = Color::rgb(255, 255, 255);
pub const BLACK: Color = Color::rgb(0, 0, 0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_hex() {
        for text in ["#4CC2FF", "#00000014", "#FFFFFFC5"] {
            assert_eq!(Color::parse(text).unwrap().hex(), text);
        }
        for bad in ["4CC2FF", "#12345", "#GGGGGG", "", "#ñññ"] {
            assert_eq!(Color::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn hsv_round_trips() {
        for text in ["#4CC2FF", "#E83B3B", "#10893E", "#FFFFFF", "#000000", "#7F7F7F", "#F0C010"] {
            let c = Color::parse(text).unwrap();
            let (h, s, v) = c.hsv();
            assert_eq!(Color::from_hsv(h, s, v, 1.0).hex(), text);
        }
    }

    #[test]
    fn accent_can_be_translucent() {
        assert_eq!(parse_paint("accent/24"), Some(Paint::Accent(0.24)));
        assert_eq!(parse_paint("accent/240"), None);
        assert_eq!(parse_paint("blue"), None);
    }
}
