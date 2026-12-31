//! The categories of the store, which it only gives in English, and how some things are said.

use crate::service::Failure;
use velora_core::i18n::{current, tr};

/// As the store calls each one, and as it is read.
pub type Category = (&'static str, (&'static str, &'static str));

pub const APPS: &[Category] = &[
    ("Books & reference", ("Books", "Libros y consulta")),
    ("Business", ("Business", "Negocios")),
    ("Developer tools", ("Developer tools", "Desarrollo")),
    ("Education", ("Education", "Educación")),
    ("Entertainment", ("Entertainment", "Entretenimiento")),
    ("Food & dining", ("Food", "Cocina")),
    ("Health & fitness", ("Health and fitness", "Salud y ejercicio")),
    ("Kids & family", ("Kids and family", "Niños y familia")),
    ("Lifestyle", ("Lifestyle", "Estilo de vida")),
    ("Multimedia design", ("Design", "Diseño")),
    ("Music", ("Music", "Música")),
    ("Navigation & maps", ("Maps", "Mapas")),
    ("News & weather", ("News and weather", "Noticias y tiempo")),
    ("Personal Finance", ("Finance", "Finanzas")),
    ("Personalization", ("Personalization", "Personalización")),
    ("Photo & video", ("Photo and video", "Foto y vídeo")),
    ("Productivity", ("Productivity", "Productividad")),
    ("Security", ("Security", "Seguridad")),
    ("Shopping", ("Shopping", "Compras")),
    ("Social", ("Social", "Redes sociales")),
    ("Sports", ("Sports", "Deportes")),
    ("Travel", ("Travel", "Viajes")),
    ("Utilities & tools", ("Utilities", "Utilidades")),
];

pub const GAMES: &[Category] = &[
    ("Action & adventure", ("Action and adventure", "Acción y aventura")),
    ("Card & board", ("Cards and boards", "Cartas y tablero")),
    ("Classics", ("Classics", "Clásicos")),
    ("Family & kids", ("Family and kids", "Familia y niños")),
    ("Fighting", ("Fighting", "Lucha")),
    ("Platformer", ("Platforms", "Plataformas")),
    ("Puzzle & trivia", ("Puzzles", "Puzles y preguntas")),
    ("Racing & flying", ("Racing and flying", "Carreras y vuelo")),
    ("Role playing", ("Role playing", "Rol")),
    ("Shooter", ("Shooters", "Disparos")),
    ("Simulation", ("Simulation", "Simulación")),
    ("Sports", ("Sports", "Deportes")),
    ("Strategy", ("Strategy", "Estrategia")),
    ("Word", ("Words", "Palabras")),
];

pub fn trouble(failure: &Failure) -> String {
    match failure {
        Failure::Missing => tr("The store of this Windows has no way to be used from outside.", "La tienda de este Windows no se puede usar desde fuera.").into(),
        Failure::Old => tr("The Microsoft Store of this Windows has to be updated first.", "Antes hay que actualizar la Microsoft Store de este Windows.").into(),
        Failure::Late => tr("The store took too long to answer.", "La tienda tardó demasiado en contestar.").into(),
        Failure::Said(text) if text.contains("name_not_resolved") || text.contains("0x80072ee7") => {
            tr("There is no connection to the store.", "No hay conexión con la tienda.").into()
        }
        Failure::Said(text) if text.is_empty() => tr("The store did not say why.", "La tienda no dijo por qué.").into(),
        Failure::Said(text) => format!("{} {}", tr("The store said:", "La tienda dijo:"), text.chars().take(160).collect::<String>()),
    }
}

/// Such as `12 400`, for as many people.
pub fn people(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        // Spanish does not separate numbers of four digits.
        if i > 0 && (digits.len() - i).is_multiple_of(3) && !(current().code == "es" && digits.len() == 4) {
            out.push('\u{202F}');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_numbers_are_readable() {
        assert_eq!(people(950), "950");
        assert_eq!(people(1234567).chars().filter(|c| *c == '\u{202F}').count(), 2);
    }

    #[test]
    fn there_is_no_category_twice() {
        for list in [APPS, GAMES] {
            let mut names: Vec<_> = list.iter().map(|c| c.0).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), list.len());
        }
    }
}
