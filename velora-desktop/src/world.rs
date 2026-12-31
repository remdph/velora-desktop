//! What time it is in other places.

use velora_core::i18n::tr;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetSystemTime;
use windows::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, EnumDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx};

pub struct City {
    /// In English, and what the configuration keeps.
    pub id: &'static str,
    es: &'static str,
    /// The name Windows gives to its time zone.
    zone: &'static str,
}

impl City {
    pub fn name(&self) -> &'static str {
        tr(self.id, if self.es.is_empty() { self.id } else { self.es })
    }

    fn matches(&self, text: &str) -> bool {
        let plain = |t: &str| t.to_lowercase().chars().map(without_accent).collect::<String>();
        let text = plain(text.trim());
        [self.id, self.es, self.name()].iter().any(|name| plain(name).split([' ', '-']).any(|w| w.starts_with(&text)) || plain(name).starts_with(&text))
    }
}

fn without_accent(c: char) -> char {
    match c {
        'á' | 'à' | 'ã' | 'â' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'õ' | 'ô' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        _ => c,
    }
}

const fn city(id: &'static str, es: &'static str, zone: &'static str) -> City {
    City { id, es, zone }
}

pub static CITIES: &[City] = &[
    city("Abu Dhabi", "Abu Dabi", "Arabian Standard Time"),
    city("Accra", "Acra", "Greenwich Standard Time"),
    city("Addis Ababa", "Adís Abeba", "E. Africa Standard Time"),
    city("Algiers", "Argel", "W. Central Africa Standard Time"),
    city("Amsterdam", "Ámsterdam", "W. Europe Standard Time"),
    city("Anchorage", "", "Alaskan Standard Time"),
    city("Ankara", "", "Turkey Standard Time"),
    city("Asunción", "", "Paraguay Standard Time"),
    city("Athens", "Atenas", "GTB Standard Time"),
    city("Atlanta", "", "Eastern Standard Time"),
    city("Auckland", "", "New Zealand Standard Time"),
    city("Baghdad", "Bagdad", "Arabic Standard Time"),
    city("Bangkok", "", "SE Asia Standard Time"),
    city("Barcelona", "", "Romance Standard Time"),
    city("Beijing", "Pekín", "China Standard Time"),
    city("Beirut", "", "Middle East Standard Time"),
    city("Belgrade", "Belgrado", "Central Europe Standard Time"),
    city("Berlin", "Berlín", "W. Europe Standard Time"),
    city("Bogotá", "", "SA Pacific Standard Time"),
    city("Boston", "", "Eastern Standard Time"),
    city("Brasília", "Brasilia", "E. South America Standard Time"),
    city("Brisbane", "", "E. Australia Standard Time"),
    city("Brussels", "Bruselas", "Romance Standard Time"),
    city("Bucharest", "Bucarest", "GTB Standard Time"),
    city("Budapest", "", "Central Europe Standard Time"),
    city("Buenos Aires", "", "Argentina Standard Time"),
    city("Cairo", "El Cairo", "Egypt Standard Time"),
    city("Calgary", "", "Mountain Standard Time"),
    city("Cancún", "", "Eastern Standard Time (Mexico)"),
    city("Cape Town", "Ciudad del Cabo", "South Africa Standard Time"),
    city("Caracas", "", "Venezuela Standard Time"),
    city("Casablanca", "", "Morocco Standard Time"),
    city("Chicago", "", "Central Standard Time"),
    city("Copenhagen", "Copenhague", "Romance Standard Time"),
    city("Dallas", "", "Central Standard Time"),
    city("Delhi", "", "India Standard Time"),
    city("Denver", "", "Mountain Standard Time"),
    city("Dhaka", "Daca", "Bangladesh Standard Time"),
    city("Doha", "", "Arab Standard Time"),
    city("Dubai", "Dubái", "Arabian Standard Time"),
    city("Dublin", "Dublín", "GMT Standard Time"),
    city("Edinburgh", "Edimburgo", "GMT Standard Time"),
    city("Frankfurt", "Fráncfort", "W. Europe Standard Time"),
    city("Geneva", "Ginebra", "W. Europe Standard Time"),
    city("Guadalajara", "", "Central Standard Time (Mexico)"),
    city("Guatemala City", "Ciudad de Guatemala", "Central America Standard Time"),
    city("Guayaquil", "", "SA Pacific Standard Time"),
    city("Halifax", "", "Atlantic Standard Time"),
    city("Hanoi", "Hanói", "SE Asia Standard Time"),
    city("Havana", "La Habana", "Cuba Standard Time"),
    city("Helsinki", "", "FLE Standard Time"),
    city("Hong Kong", "", "China Standard Time"),
    city("Honolulu", "Honolulú", "Hawaiian Standard Time"),
    city("Houston", "", "Central Standard Time"),
    city("Istanbul", "Estambul", "Turkey Standard Time"),
    city("Jakarta", "Yakarta", "SE Asia Standard Time"),
    city("Jerusalem", "Jerusalén", "Israel Standard Time"),
    city("Johannesburg", "Johannesburgo", "South Africa Standard Time"),
    city("Karachi", "", "Pakistan Standard Time"),
    city("Kathmandu", "Katmandú", "Nepal Standard Time"),
    city("Kinshasa", "", "W. Central Africa Standard Time"),
    city("Kuala Lumpur", "", "Singapore Standard Time"),
    city("Kyiv", "Kiev", "FLE Standard Time"),
    city("La Paz", "", "SA Western Standard Time"),
    city("Lagos", "", "W. Central Africa Standard Time"),
    city("Las Palmas", "Las Palmas de Gran Canaria", "GMT Standard Time"),
    city("Las Vegas", "", "Pacific Standard Time"),
    city("Lima", "", "SA Pacific Standard Time"),
    city("Lisbon", "Lisboa", "GMT Standard Time"),
    city("London", "Londres", "GMT Standard Time"),
    city("Los Angeles", "Los Ángeles", "Pacific Standard Time"),
    city("Madrid", "", "Romance Standard Time"),
    city("Managua", "", "Central America Standard Time"),
    city("Manila", "", "Singapore Standard Time"),
    city("Marrakesh", "Marrakech", "Morocco Standard Time"),
    city("Medellín", "", "SA Pacific Standard Time"),
    city("Melbourne", "", "AUS Eastern Standard Time"),
    city("Mexico City", "Ciudad de México", "Central Standard Time (Mexico)"),
    city("Miami", "", "Eastern Standard Time"),
    city("Milan", "Milán", "W. Europe Standard Time"),
    city("Monterrey", "", "Central Standard Time (Mexico)"),
    city("Montevideo", "", "Montevideo Standard Time"),
    city("Montreal", "", "Eastern Standard Time"),
    city("Moscow", "Moscú", "Russian Standard Time"),
    city("Mumbai", "Bombay", "India Standard Time"),
    city("Munich", "Múnich", "W. Europe Standard Time"),
    city("Nairobi", "", "E. Africa Standard Time"),
    city("New York", "Nueva York", "Eastern Standard Time"),
    city("Oslo", "", "W. Europe Standard Time"),
    city("Panama City", "Ciudad de Panamá", "SA Pacific Standard Time"),
    city("Paris", "París", "Romance Standard Time"),
    city("Perth", "", "W. Australia Standard Time"),
    city("Philadelphia", "Filadelfia", "Eastern Standard Time"),
    city("Phoenix", "", "US Mountain Standard Time"),
    city("Prague", "Praga", "Central Europe Standard Time"),
    city("Quito", "", "SA Pacific Standard Time"),
    city("Reykjavik", "Reikiavik", "Greenwich Standard Time"),
    city("Riyadh", "Riad", "Arab Standard Time"),
    city("Rio de Janeiro", "Río de Janeiro", "E. South America Standard Time"),
    city("Rome", "Roma", "W. Europe Standard Time"),
    city("San Francisco", "", "Pacific Standard Time"),
    city("San José", "", "Central America Standard Time"),
    city("San Juan", "", "SA Western Standard Time"),
    city("San Pedro Sula", "", "Central America Standard Time"),
    city("San Salvador", "", "Central America Standard Time"),
    city("Santiago", "Santiago de Chile", "Pacific SA Standard Time"),
    city("Santo Domingo", "", "SA Western Standard Time"),
    city("São Paulo", "", "E. South America Standard Time"),
    city("Seattle", "", "Pacific Standard Time"),
    city("Seoul", "Seúl", "Korea Standard Time"),
    city("Seville", "Sevilla", "Romance Standard Time"),
    city("Shanghai", "Shanghái", "China Standard Time"),
    city("Singapore", "Singapur", "Singapore Standard Time"),
    city("Sofia", "Sofía", "FLE Standard Time"),
    city("Stockholm", "Estocolmo", "W. Europe Standard Time"),
    city("Sydney", "Sídney", "AUS Eastern Standard Time"),
    city("Taipei", "Taipéi", "Taipei Standard Time"),
    city("Tegucigalpa", "", "Central America Standard Time"),
    city("Tehran", "Teherán", "Iran Standard Time"),
    city("Tel Aviv", "", "Israel Standard Time"),
    city("Tijuana", "", "Pacific Standard Time (Mexico)"),
    city("Tokyo", "Tokio", "Tokyo Standard Time"),
    city("Toronto", "", "Eastern Standard Time"),
    city("Tunis", "Túnez", "W. Central Africa Standard Time"),
    city("UTC", "", "UTC"),
    city("Valencia", "", "Romance Standard Time"),
    city("Vancouver", "", "Pacific Standard Time"),
    city("Vienna", "Viena", "W. Europe Standard Time"),
    city("Warsaw", "Varsovia", "Central European Standard Time"),
    city("Washington", "", "Eastern Standard Time"),
    city("Zurich", "Zúrich", "W. Europe Standard Time"),
];

pub fn find(id: &str) -> Option<&'static City> {
    CITIES.iter().find(|c| c.id.eq_ignore_ascii_case(id.trim()) || c.es.eq_ignore_ascii_case(id.trim()) && !c.es.is_empty())
}

/// Those whose name begins like that.
pub fn search(text: &str) -> impl Iterator<Item = &'static City> {
    CITIES.iter().filter(move |c| c.matches(text))
}

/// The rules of a time zone, by the name Windows gives it.
fn zone(name: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
    let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
    let mut found = None;
    for i in 0.. {
        if unsafe { EnumDynamicTimeZoneInformation(i, &mut zone) } != 0 {
            break;
        }
        if velora_core::win::from_wide(&zone.TimeZoneKeyName) == name {
            found = Some(zone);
            break;
        }
    }
    found
}

/// A city on the panel, with the rules of its time zone at hand.
pub struct Place {
    pub city: &'static City,
    zone: DYNAMIC_TIME_ZONE_INFORMATION,
}

impl Place {
    pub fn new(city: &'static City) -> Option<Self> {
        Some(Self { city, zone: zone(city.zone)? })
    }

    pub fn now(&self) -> SYSTEMTIME {
        let mut local = SYSTEMTIME::default();
        unsafe {
            let utc = GetSystemTime();
            let _ = SystemTimeToTzSpecificLocalTimeEx(Some(&self.zone), &utc, &mut local);
        }
        local
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_knows_every_time_zone() {
        for city in CITIES {
            assert!(Place::new(city).is_some(), "{}: {}", city.id, city.zone);
        }
    }

    #[test]
    fn cities_are_found_as_people_write_them() {
        let first = |text: &str| search(text).next().map(|c| c.id);
        assert_eq!((first("tokio"), first("mexico"), first("bogota"), first("york")), (Some("Tokyo"), Some("Mexico City"), Some("Bogotá"), Some("New York")));
        assert!(find("madrid").is_some() && find("Londres").is_some() && find("Nowhere").is_none());
    }
}
