//! Themes: how everything looks, described by JSON files.
//!
//! A theme only needs to contain what it changes; the rest comes from the built-in theme named by its
//! `base`. Mistakes in a file never stop anything: the affected options keep their base value and are
//! reported in [`Theme::problems`].

pub mod color;
pub mod schema;
pub mod simple;

use crate::config::{self, Config};
use crate::reg::{self, HKCU};
pub use color::{BLACK, Color, WHITE};
use color::{Paint, parse_paint};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::path::PathBuf;

const DARK: &str = include_str!("../../themes/dark.json");
const LIGHT: &str = include_str!("../../themes/light.json");

/// The other themes Velora comes with. They only say what they change of the two above. The colon cannot be in the
/// name of a file, so none of them can be taken for one of the user's.
const INCLUDED: [(&str, &str); 10] = [
    ("velora:northern-tide", include_str!("../../themes/northern-tide.json")),
    ("velora:reef", include_str!("../../themes/reef.json")),
    ("velora:sunset", include_str!("../../themes/sunset.json")),
    ("velora:graphite", include_str!("../../themes/graphite.json")),
    ("velora:cocoa", include_str!("../../themes/cocoa.json")),
    ("velora:caribbean", include_str!("../../themes/caribbean.json")),
    ("velora:sand", include_str!("../../themes/sand.json")),
    ("velora:coral", include_str!("../../themes/coral.json")),
    ("velora:lavender", include_str!("../../themes/lavender.json")),
    ("velora:mint", include_str!("../../themes/mint.json")),
];
/// Follows the light or dark mode of Windows.
pub const AUTO: &str = "auto";

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Colors {
    pub accent: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_disabled: Color,
    pub hover: Color,
    pub pressed: Color,
    pub stroke: Color,
    pub selection: Color,
    pub selection_hover: Color,
    pub attention: Color,
    pub danger: Color,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Fonts {
    pub text: String,
    pub desktop: String,
    pub icons: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Shape {
    pub radius: f32,
    pub line: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum MaterialKind {
    Acrylic,
    Transparent,
    Solid,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MaterialStyle {
    pub kind: MaterialKind,
    pub tint: Color,
    /// Percentages, like every other strength in a theme.
    pub tint_opacity: f32,
    pub luminosity: f32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Logo {
    pub visible: bool,
    pub color: Color,
    pub size: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum IconStyle {
    Tint,
    Gray,
    Original,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct BarIcons {
    pub style: IconStyle,
    pub color: Color,
    pub opacity: f32,
    pub contrast: f32,
    pub same_size: bool,
    pub tray_size: f32,
    pub tray_spacing: f32,
    pub status_size: f32,
    pub status_spacing: f32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct BarStyle {
    pub height: f32,
    pub padding: f32,
    pub font_size: f32,
    pub bold_app_name: bool,
    pub text: Color,
    pub button_padding: f32,
    pub button_inset: f32,
    pub bottom_line: bool,
    pub logo: Logo,
    pub icons: BarIcons,
    pub material: MaterialStyle,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Indicator {
    pub height: f32,
    pub active_width: f32,
    pub running_width: f32,
    pub active: Color,
    pub running: Color,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DockStyle {
    pub height: f32,
    pub icon_size: f32,
    pub button_width: f32,
    pub button_inset: f32,
    pub padding: f32,
    pub separator: f32,
    pub margin: f32,
    pub radius: f32,
    pub indicator: Indicator,
    pub material: MaterialStyle,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MenuStyle {
    pub row_height: f32,
    pub font_size: f32,
    pub icon_size: f32,
    pub icons: bool,
    pub min_width: f32,
    pub padding: f32,
    pub radius: f32,
    pub highlight: Color,
    pub material: MaterialStyle,
}

/// The panel of Alt+Tab.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SwitcherStyle {
    pub icon_size: f32,
    pub spacing: f32,
    pub padding: f32,
    pub radius: f32,
    pub font_size: f32,
    /// Height of the picture of each window.
    pub window_height: f32,
    pub highlight: Color,
    pub border: Color,
    pub material: MaterialStyle,
}

/// The search box and its results.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SearchStyle {
    pub width: f32,
    pub bar_height: f32,
    pub font_size: f32,
    pub row_height: f32,
    pub icon_size: f32,
    pub text_size: f32,
    pub radius: f32,
    pub highlight: Color,
    pub material: MaterialStyle,
}

/// The view with every application.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct LauncherStyle {
    pub width: f32,
    pub height: f32,
    pub icon_size: f32,
    pub cell_width: f32,
    pub text_size: f32,
}

/// The conversation with an agent.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct TalkStyle {
    pub height: f32,
    pub text_size: f32,
    pub bubble: Color,
    pub code_font: String,
    pub code: Color,
}

/// Colours of the terminal. How it behaves is in [`crate::config::TerminalOptions`].
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct TerminalStyle {
    pub background: Color,
    pub text: Color,
    pub cursor: Color,
    pub selection: Color,
    pub black: Color,
    pub red: Color,
    pub green: Color,
    pub yellow: Color,
    pub blue: Color,
    pub purple: Color,
    pub cyan: Color,
    pub white: Color,
    pub bright_black: Color,
    pub bright_red: Color,
    pub bright_green: Color,
    pub bright_yellow: Color,
    pub bright_blue: Color,
    pub bright_purple: Color,
    pub bright_cyan: Color,
    pub bright_white: Color,
}

impl TerminalStyle {
    /// The sixteen colours, in the order programs ask for them.
    pub fn colors(&self) -> [Color; 16] {
        [
            self.black, self.red, self.green, self.yellow, self.blue, self.purple, self.cyan, self.white,
            self.bright_black, self.bright_red, self.bright_green, self.bright_yellow, self.bright_blue,
            self.bright_purple, self.bright_cyan, self.bright_white,
        ]
    }
}

/// Colour of each resource in the monitor, and of what is too hot.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MonitorStyle {
    pub cpu: Color,
    pub gpu: Color,
    pub memory: Color,
    pub disk: Color,
    pub network: Color,
    pub warm: Color,
    pub hot: Color,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct StackStyle {
    pub columns: f32,
    pub rows: f32,
    pub icon_size: f32,
    pub cell_width: f32,
    pub font_size: f32,
    pub radius: f32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DesktopStyle {
    pub icon_size: f32,
    pub spacing_x: f32,
    pub spacing_y: f32,
    pub margin: f32,
    pub font_size: f32,
    pub text: Color,
    pub shadow: f32,
    pub hover: Color,
    pub selected: Color,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum WindowMaterial {
    Mica,
    MicaAlt,
    Acrylic,
    Solid,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WindowStyle {
    pub material: WindowMaterial,
    /// Over the material, to give it the colour of the theme.
    pub tint: Color,
    pub body: Color,
    pub layer: Color,
    pub control: Color,
    pub item_hover: Color,
    pub font_size: f32,
    pub sidebar_row: f32,
    pub sidebar_icon: f32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct FilesStyle {
    pub row_height: f32,
    pub row_icon: f32,
    pub tile_width: f32,
    pub tile_height: f32,
    pub tile_icon: f32,
    pub icon_spacing: f32,
}

/// A theme ready to use: complete, checked, and with every colour known.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Theme {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub colors: Colors,
    pub fonts: Fonts,
    pub shape: Shape,
    pub bar: BarStyle,
    pub dock: DockStyle,
    pub menu: MenuStyle,
    pub switcher: SwitcherStyle,
    pub search: SearchStyle,
    pub launcher: LauncherStyle,
    pub talk: TalkStyle,
    pub terminal: TerminalStyle,
    pub monitor: MonitorStyle,
    pub stack: StackStyle,
    pub desktop: DesktopStyle,
    pub window: WindowStyle,
    pub files: FilesStyle,
    /// Native menus and title bars follow this.
    #[serde(skip)]
    pub dark: bool,
    /// "Transparency effects" in Windows.
    #[serde(skip)]
    pub transparency: bool,
    #[serde(skip)]
    pub problems: Vec<String>,
}

/// Which of the two Windows switches applies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    /// Bar and dock, like the taskbar.
    System,
    /// Application windows.
    App,
}

/// Where Windows keeps whether it and its applications are light or dark.
pub const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

fn windows_flag(name: &str, default: u32) -> bool {
    reg::dword(HKCU, PERSONALIZE, name).unwrap_or(default) != 0
}

/// Whether Windows is in dark mode for a kind of surface.
pub fn windows_is_dark(surface: Surface) -> bool {
    // `--theme=light` and `--theme=dark` show the other mode without changing Windows settings.
    match argument().as_deref() {
        Some("light") => false,
        Some("dark") => true,
        _ => !windows_flag(if surface == Surface::App { "AppsUseLightTheme" } else { "SystemUsesLightTheme" }, 1),
    }
}

fn argument() -> Option<String> {
    std::env::args().find_map(|a| a.strip_prefix("--theme=").map(str::to_owned))
}

/// The accent chosen in Windows, in the shade it uses on dark or light surfaces.
pub fn windows_accent(dark: bool) -> Color {
    let palette = reg::binary(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", "AccentPalette");
    // Eight RGBA entries: light 3..1, base, dark 1..3, complement.
    let shade = palette.as_ref().and_then(|p| p.get(if dark { 4..7 } else { 16..19 }));
    let base = || reg::dword(HKCU, r"Software\Microsoft\Windows\DWM", "AccentColor").map(Color::from_abgr);
    shade.map(|c| Color::rgb(c[0], c[1], c[2])).or_else(base).unwrap_or(Color::rgb(0, 120, 212))
}

/// Folder with the user's themes.
pub fn folder() -> PathBuf {
    let dir = crate::log::data_dir().join("themes");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn file(id: &str) -> PathBuf {
    folder().join(format!("{id}.json"))
}

/// Comes with Velora, and so cannot be changed: what the user changes is kept apart.
pub fn is_built_in(id: &str) -> bool {
    is_base(id) || INCLUDED.iter().any(|(i, _)| *i == id)
}

/// Has every option, and others are made from it.
fn is_base(id: &str) -> bool {
    matches!(id, "dark" | "light")
}

/// A name for the file of a theme outside of Velora's folder.
pub fn file_name(id: &str) -> String {
    format!("{}.json", id.rsplit(':').next().unwrap_or(id))
}

/// Ids and names of every theme, built-in ones first.
pub fn list() -> Vec<(String, String)> {
    let mut own: Vec<(String, String)> = std::fs::read_dir(folder())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))
        .filter_map(|p| Some(p.file_stem()?.to_str()?.to_owned()))
        .filter(|id| !is_built_in(id) && id != AUTO)
        .map(|id| {
            let name = source(&id).ok().and_then(|v| v["name"].as_str().map(str::to_owned));
            (id.clone(), name.unwrap_or(id))
        })
        .collect();
    own.sort_by_key(|(_, name)| name.to_lowercase());
    let built_in = ["dark", "light"].into_iter().chain(INCLUDED.map(|(id, _)| id));
    // Those of Velora are in every language.
    let named = |id: &str| {
        let whole = source(id).unwrap();
        let name = whole["name"].as_str().unwrap();
        let spanish = whole["_name_es"].as_str().unwrap_or(name);
        if crate::i18n::current().code == "es" { spanish.to_owned() } else { crate::i18n::find(name, spanish).unwrap_or(name).to_owned() }
    };
    built_in.map(|id| (id.to_owned(), named(id))).chain(own).collect()
}

/// The JSON of a theme as written, without anything inherited.
pub fn source(id: &str) -> Result<Value, String> {
    let text = match id {
        "dark" => DARK.to_owned(),
        "light" => LIGHT.to_owned(),
        _ => match INCLUDED.iter().find(|(i, _)| *i == id) {
            Some((_, text)) => (*text).to_owned(),
            None => std::fs::read_to_string(file(id)).map_err(|e| format!("{id}.json: {e}"))?,
        },
    };
    // Editors on Windows like to add a byte order mark.
    serde_json::from_str(text.trim_start_matches('\u{FEFF}')).map_err(|e| format!("{id}.json: {e}"))
}

/// The built-in theme that completes another one.
pub fn base_of(source: &Value) -> &'static str {
    if source["base"] == "light" { "light" } else { "dark" }
}

/// Copies the valid options of `from` over `into`, and describes the ones that are not.
pub fn merge(into: &mut Value, from: &Value, pages: &[&[schema::Section]], problems: &mut Vec<String>) {
    fn walk(into: &mut Value, from: &Value, path: &str, pages: &[&[schema::Section]], problems: &mut Vec<String>) {
        let Some(from) = from.as_object() else {
            return problems.push(format!("{path}: expected {{ ... }}"));
        };
        for (key, value) in from {
            // Everything starting with "_" is a comment.
            let about = path.is_empty() && matches!(key.as_str(), "name" | "author" | "base" | "custom" | "$schema");
            if about || key.starts_with('_') {
                if key == "name" && value.is_string() {
                    into["name"] = value.clone();
                }
                continue;
            }
            let full = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
            match schema::find(pages, &full) {
                Some(item) => match item.kind.check(value) {
                    Ok(value) => into[key.as_str()] = value,
                    Err(why) => problems.push(format!("{full}: {why}")),
                },
                None => match into.get_mut(key).filter(|v| v.is_object()) {
                    Some(inner) => walk(inner, value, &full, pages, problems),
                    None => problems.push(format!("{full}: unknown option")),
                },
            }
        }
    }
    walk(into, from, "", pages, problems);
}

/// A theme with everything it inherits, as JSON.
pub fn complete(id: &str, problems: &mut Vec<String>) -> Value {
    let own = source(id).unwrap_or_else(|e| {
        problems.push(e);
        Value::Object(Map::new())
    });
    let mut whole = source(base_of(&own)).expect("built-in themes are valid");
    if !is_base(id) {
        merge(&mut whole, &own, schema::THEME, problems);
        whole["base"] = Value::from(base_of(&own));
    }
    whole
}

/// Replaces `accent` and `system` with actual colours.
fn resolve(value: &mut Value, accent: Color) {
    match value {
        Value::Object(map) => map.values_mut().for_each(|v| resolve(v, accent)),
        Value::String(text) => match parse_paint(text) {
            Some(Paint::Accent(alpha)) => *text = accent.alpha(alpha).hex(),
            Some(Paint::System) => *text = accent.hex(),
            _ => {}
        },
        _ => {}
    }
}

/// Saves a change to a theme and tells every component. `None` goes back to the inherited value.
///
/// Built-in themes cannot be modified, so changes to them are kept apart: colours for that theme only,
/// sizes and the rest for all of them.
pub fn edit(id: &str, path: &str, value: Option<Value>) {
    if !is_built_in(id) {
        let Ok(mut own) = source(id) else { return };
        config::put(&mut own, path, value);
        match config::write_json(&file(id), &own) {
            Ok(()) => crate::ipc::announce_config(),
            Err(e) => crate::log!("save theme {id}: {e}"),
        }
        return;
    }
    config::set_custom(layer(id, path), path, value);
}

/// Where a change to a built-in theme is kept.
pub fn layer<'a>(id: &'a str, path: &str) -> &'a str {
    let is_color = schema::find(schema::THEME, path).is_some_and(|i| i.kind == schema::Kind::Color);
    if is_color { id } else { "all" }
}

/// Creates a theme from another one, with the user's changes included. Returns its id.
pub fn duplicate(id: &str, name: &str) -> Result<String, String> {
    let mut whole = complete(id, &mut Vec::new());
    if is_built_in(id) {
        let custom = config::custom();
        for layer in ["all", id] {
            if custom[layer].is_object() {
                merge(&mut whole, &custom[layer], schema::THEME, &mut Vec::new());
            }
        }
    }
    whole["name"] = Value::from(name);
    whole["author"] = Value::from(std::env::var("USERNAME").unwrap_or_default());
    save_new(&whole, name)
}

/// Writes a theme under a file name derived from its own. Returns its id.
pub fn save_new(whole: &Value, name: &str) -> Result<String, String> {
    let clean: String = name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    let stem = clean.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    let stem = if stem.is_empty() { "theme".to_owned() } else { stem };
    let id = (1..)
        .map(|n| if n == 1 { stem.clone() } else { format!("{stem}-{n}") })
        .find(|id| !is_built_in(id) && id != AUTO && !file(id).exists())
        .unwrap();
    config::write_json(&file(&id), whole).map_err(|e| e.to_string())?;
    Ok(id)
}

impl WindowStyle {
    /// What a window paints under everything else, on its material when it has one.
    pub fn backdrop(&self, translucent: bool) -> Option<Color> {
        if translucent { Some(self.tint).filter(|t| t.a > 0.0) } else { Some(self.control) }
    }

    /// For what floats over the rest: nothing is seen through it.
    pub fn solid(&self) -> Color {
        self.body.alpha(1.0)
    }
}

impl Theme {
    /// The theme in use, with the user's adjustments.
    pub fn load(surface: Surface) -> Self {
        let config = Config::load();
        let dark = windows_is_dark(surface);
        let chosen = argument().unwrap_or(config.appearance.theme);
        let id = match chosen.as_str() {
            AUTO => if dark { config.appearance.dark } else { config.appearance.light },
            _ => chosen,
        };
        Self::prepare(&id, true)
    }

    /// A given theme. `adjusted` applies the user's changes to the built-in ones.
    pub fn prepare(id: &str, adjusted: bool) -> Self {
        let mut problems = Vec::new();
        let mut whole = complete(id, &mut problems);
        let base = base_of(&whole);
        let dark = base == "dark";
        // "Show accent colour on Start and taskbar", which Windows only offers in dark mode.
        if id == "dark" && windows_flag("ColorPrevalence", 0) {
            for part in ["bar", "dock"] {
                whole[part]["material"]["tint"] = Value::from(windows_accent(false).hex());
                whole[part]["material"]["tint_opacity"] = Value::from(80);
                whole[part]["material"]["luminosity"] = Value::from(80);
            }
        }
        if adjusted && is_built_in(id) {
            let custom = config::custom();
            for layer in ["all", id] {
                if custom[layer].is_object() {
                    merge(&mut whole, &custom[layer], schema::THEME, &mut problems);
                }
            }
        }
        let accent = whole["colors"]["accent"].as_str().and_then(parse_paint);
        let accent = match accent {
            Some(Paint::Fixed(color)) => color,
            _ => windows_accent(dark),
        };
        resolve(&mut whole, accent);
        let mut theme: Self = serde_json::from_value(whole).unwrap_or_else(|e| {
            // Cannot happen with checked values; a broken theme must still never take the desktop down.
            problems.push(e.to_string());
            let mut safe = source(base).unwrap();
            resolve(&mut safe, windows_accent(dark));
            serde_json::from_value(safe).expect("built-in themes are valid")
        });
        for problem in &problems {
            crate::log!("theme {id}: {problem}");
        }
        theme.id = id.to_owned();
        theme.dark = dark;
        theme.transparency = windows_flag("EnableTransparency", 1);
        theme.problems = problems;
        theme
    }

    /// Visual style class for native tooltips.
    pub fn tooltip_class(&self) -> windows::core::PCWSTR {
        if self.dark { windows::core::w!("DarkMode_Explorer") } else { windows::core::w!("Explorer") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Paths of every option in a document.
    fn leaves(value: &Value, path: &str, out: &mut Vec<String>) {
        match value.as_object() {
            Some(map) if !map.is_empty() => {
                for (key, value) in map {
                    leaves(value, &if path.is_empty() { key.clone() } else { format!("{path}.{key}") }, out);
                }
            }
            _ => out.push(path.to_owned()),
        }
    }

    fn described(pages: &[&[schema::Section]]) -> Vec<String> {
        pages.iter().flat_map(|p| p.iter()).flat_map(|s| s.items).map(|i| i.path.to_owned()).collect()
    }

    #[test]
    fn schema_and_built_in_files_describe_the_same_options() {
        for (text, pages, about) in [
            (DARK, schema::THEME, &["name", "author", "base"][..]),
            (LIGHT, schema::THEME, &["name", "author", "base"][..]),
            (config::DEFAULT, schema::CONFIG, &[][..]),
        ] {
            let value: Value = serde_json::from_str(text).unwrap();
            let mut found = Vec::new();
            leaves(&value, "", &mut found);
            found.retain(|p| !about.contains(&p.as_str()));
            let mut wanted = described(pages);
            found.sort();
            wanted.sort();
            assert_eq!(found, wanted);
            for path in found {
                let leaf = path.split('.').fold(&value, |v, key| &v[key]);
                let checked = schema::find(pages, &path).unwrap().kind.check(leaf).unwrap();
                assert_eq!(checked.as_f64().map(Value::from).unwrap_or(checked.clone()), leaf.as_f64().map(Value::from).unwrap_or(leaf.clone()), "{path} is outside its own limits");
            }
        }
    }

    #[test]
    fn a_theme_only_needs_what_it_changes() {
        let mut whole = source("light").unwrap();
        let mut problems = Vec::new();
        merge(&mut whole, &json!({"base": "light", "dock": {"icon_size": 40}}), schema::THEME, &mut problems);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(whole["dock"]["icon_size"], json!(40.0));
        assert_eq!(whole["dock"]["height"], source("light").unwrap()["dock"]["height"]);
    }

    #[test]
    fn mistakes_are_reported_and_ignored() {
        let mut whole = source("dark").unwrap();
        let mut problems = Vec::new();
        let broken = json!({
            "_note": "comments are fine",
            "colors": {"text": "blue", "nope": "#000000"},
            "dock": {"height": 9000, "icon_size": "big", "material": 3},
            "bar": {"icons": {"style": "rainbow"}}
        });
        merge(&mut whole, &broken, schema::THEME, &mut problems);
        assert_eq!(problems.len(), 5, "{problems:?}");
        assert_eq!(whole["colors"]["text"], "#FFFFFF");
        assert_eq!(whole["dock"]["height"], json!(140.0)); // Brought back within limits.
        assert_eq!(whole["bar"]["icons"]["style"], "tint");
    }

    #[test]
    fn built_in_themes_are_complete() {
        for (id, dark) in [("dark", true), ("light", false)] {
            let theme = Theme::prepare(id, false);
            assert_eq!((theme.dark, theme.problems.len()), (dark, 0));
            assert_eq!(theme.colors.selection.a, (0.24f32 * 255.0).round() / 255.0);
        }
    }

    #[test]
    fn included_themes_can_be_read_well() {
        let list = list();
        let mut sides = [0, 0];
        for (id, text) in INCLUDED {
            let theme = Theme::prepare(id, false);
            assert_eq!(theme.problems, Vec::<String>::new(), "{id}");
            assert!(serde_json::from_str::<Value>(text).unwrap()["base"].is_string(), "{id} does not say its side");
            assert!(list.iter().any(|(i, name)| i == id && !name.is_empty()), "{id} is not in the list");
            sides[theme.dark as usize] += 1;
            let light = |c: Color| {
                let [r, g, b] = [c.r, c.g, c.b].map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
                0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
            };
            let contrast = |a: Color, b: Color| (light(a) / light(b)).max(light(b) / light(a));
            assert!(contrast(theme.colors.text, theme.window.body) > 7.0, "{id}: text");
            assert!(contrast(theme.colors.accent, theme.window.body) > 4.5, "{id}: accent");
            assert!(contrast(theme.bar.icons.color, theme.bar.material.tint) > 4.5, "{id}: icons");
            assert!(contrast(theme.terminal.text, theme.terminal.background) > 7.0, "{id}: terminal");
            assert_eq!(theme.dark, theme.window.body.luminance() < 0.2, "{id}: side");
        }
        assert_eq!(sides, [5, 5]);
    }

    #[test]
    fn names_of_included_themes_fit_in_a_file() {
        assert_eq!((file_name("velora:reef"), file_name("mine")), ("reef.json".into(), "mine.json".into()));
    }

    /// The option tables of `docs/themes.md`.
    fn reference() -> String {
        use schema::Kind;
        let mut out = String::new();
        // One for each page: a missing title does not compile, instead of leaving its options out.
        const TITLES: [&str; schema::THEME.len()] = [
            "Colours and fonts",
            "Status bar",
            "Dock",
            "Desktop",
            "Files and windows",
            "Search and applications",
            "Intelligence",
            "Terminal",
            "Monitor",
        ];
        let (dark, light) = (source("dark").unwrap(), source("light").unwrap());
        for (page, title) in schema::THEME.iter().zip(TITLES) {
            out += &format!("\n### {title}\n");
            for section in page.iter() {
                out += &format!("\n**{}**\n\n| Option | What it is | Values | Dark | Light |\n| --- | --- | --- | --- | --- |\n", section.title.0);
                for item in section.items {
                    let values = match item.kind {
                        Kind::Number { min, max, unit, .. } => format!("{min} to {max} {unit}").trim().to_owned(),
                        Kind::Color => "colour".into(),
                        Kind::Switch => "`true`, `false`".into(),
                        Kind::Choice(options) => {
                            options.iter().map(|(id, _)| format!("`{id}`")).collect::<Vec<_>>().join(", ")
                        }
                        Kind::Font => "name of a font".into(),
                        Kind::Keyboards => "`{\"046d:c548\": {\"type\", \"modifiers\", \"layout\", \"iso\"}}`".into(),
                        Kind::Keys => "keys".into(),
                        Kind::Text | Kind::Theme | Kind::Model(_) | Kind::Wallpaper => "text".into(),
                    };
                    let (d, l) = (config::at(&dark, item.path), config::at(&light, item.path));
                    out += &format!("| `{}` | {} | {values} | `{d}` | `{l}` |\n", item.path, item.label.0);
                }
            }
        }
        out.replace("`\"", "`").replace("\"`", "`")
    }

    const MARK: &str = "<!-- options: generated by `cargo test -p velora-core -- --ignored` -->\n";

    #[test]
    fn the_guide_describes_the_current_options() {
        let guide = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/themes.md")).unwrap();
        let tables = guide.replace("\r\n", "\n");
        let tables = tables.split_once(MARK).expect("the mark is missing").1;
        assert!(tables == reference(), "run `cargo test -p velora-core -- --ignored` to update docs/themes.md");
    }

    #[test]
    #[ignore = "rewrites docs/themes.md"]
    fn write_the_guide() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/themes.md");
        let guide = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let intro = guide.split_once(MARK).expect("the mark is missing").0;
        std::fs::write(path, format!("{intro}{MARK}{}", reference())).unwrap();
    }
}
