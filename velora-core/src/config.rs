//! How Velora behaves, shared by every component in one JSON file. How it looks is in [`crate::theme`].

use crate::theme::schema;
use crate::theme::{self};
use crate::{ipc, log};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const DEFAULT: &str = include_str!("../themes/config.json");

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Appearance {
    /// A theme id, or [`theme::AUTO`].
    pub theme: String,
    pub light: String,
    pub dark: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct BarOptions {
    pub app_name: bool,
    pub tray: bool,
    /// Language of the keyboard.
    pub input: bool,
    pub network: bool,
    pub volume: bool,
    pub bluetooth: bool,
    pub battery: bool,
    /// The corner that puts all windows aside.
    pub show_desktop: bool,
    /// Which desktop is on screen.
    pub spaces: bool,
    /// To turn stage mode on and off.
    pub stage: bool,
    pub date: bool,
    pub date_format: String,
    /// `system`, `12` or `24`.
    pub clock: String,
    pub seconds: bool,
    /// `digital`, `analog`, or `both`.
    pub clock_style: String,
    pub all_monitors: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct CalendarOptions {
    /// `system`, `monday`, `sunday` or `saturday`.
    pub first_day: String,
    pub week_numbers: bool,
    /// What programs have told, under the calendar.
    pub notifications: bool,
    /// Those of the world clock, separated by commas.
    pub cities: String,
}

/// What programs tell, when they do.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct NotificationOptions {
    /// Over the other windows, for a moment.
    pub banners: bool,
    /// Nobody appears until this is off again.
    pub mute: bool,
    /// Not while something fills the screen or is being recorded.
    pub quiet: bool,
    /// Programs that never appear, separated by commas.
    pub silent: String,
}

impl NotificationOptions {
    pub fn is_silent(&self, app: &str) -> bool {
        self.silent.split(',').any(|name| !app.is_empty() && name.trim().to_lowercase() == app.trim().to_lowercase())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SpacesOptions {
    pub animation: bool,
    /// Whether a window of another space brings it when it comes to the front.
    pub follow: bool,
    /// Whether a window held at the side of the screen goes to the space beside.
    pub carry: bool,
}

/// Some windows in the middle and the others at the side, as in the Stage Manager of macOS.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct StageOptions {
    pub on: bool,
    /// Whether the sets that wait are at the side while no window covers them, or only when the mouse goes there.
    pub recent: bool,
    /// Whether windows may take the whole screen. The sets hide then, and when the mouse calls them windows are narrower
    /// until they go. Otherwise they always leave them room.
    pub stretch: bool,
    /// How near the left edge the mouse calls them when there is another monitor beyond it, where the mouse does not
    /// stop. In device-independent pixels.
    pub near: f32,
    /// `all` the windows of an application at once, or `one` at a time.
    pub windows: String,
    /// Whether the icons of the desktop stay behind the windows.
    pub icons: bool,
    /// Whether a click on the wallpaper puts the windows aside.
    pub click: bool,
}

/// How windows are put in a part of the screen.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct TilingOptions {
    /// By dragging them to an edge.
    pub edges: bool,
    /// By choosing among several at the top.
    pub layouts: bool,
    /// Between them, in device-independent pixels.
    pub gap: f32,
    /// Offer what to put on the side that is left free.
    pub beside: bool,
    /// Ctrl+Alt and the arrows.
    pub keys: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DockOptions {
    /// From one side of the screen to the other, resting on its edge.
    pub full_width: bool,
    /// Where the icons are when there is room to spare: `left`, `center` or `right`.
    pub align: String,
    /// On the monitor where the pointer is, and not always on the main one.
    pub follow_mouse: bool,
    pub auto_hide: bool,
    pub tooltips: bool,
    /// Pictures of the windows of an application. `click`: when clicking it, if it has more than one. When the mouse
    /// rests on it: `always`, or `several` when it has more than one. Or `never`.
    pub previews: String,
    pub click_minimizes: bool,
    pub recycle_bin: bool,
    /// `modified`, `name` or `kind`.
    pub stack_order: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DesktopOptions {
    /// One of those included, `windows`, or the path of a picture.
    pub wallpaper: String,
    /// `cover`, `contain`, `stretch`, `center`, `tile` or `span`. The one of Windows keeps its own.
    pub fit: String,
    pub icons: bool,
    /// Edge the icons start from: `right` or `left`.
    pub side: String,
    pub recycle_bin: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct FilesOptions {
    pub default_explorer: bool,
    /// `home`, `this_pc`, `downloads` or `documents`.
    pub start: String,
    /// `windows`, `show` or `hide`.
    pub hidden: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SearchOptions {
    /// Where to look on the web: `google`, `bing`, `duckduckgo` or `off`.
    pub web: String,
    /// More folders to look in, separated by semicolons.
    pub folders: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct LauncherOptions {
    /// `grid` or `list`.
    pub layout: String,
    /// `category` or `name`.
    pub group: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AiOptions {
    /// `auto`, or the id of an agent; see [`crate::agents`].
    pub agent: String,
    /// `own`, `subscription` or `api`.
    pub account: String,
    /// Models, by agent. Empty for the one it has configured.
    pub claude_model: String,
    pub codex_model: String,
    pub gemini_model: String,
    pub agy_model: String,
    /// `own`, `low`, `medium`, `high`, `xhigh` or `max`.
    pub effort: String,
    /// `own` for what each agent has configured, `ask`, `plan`, `edits`, `auto`, `admin` or `all`. With `admin`, it only
    /// asks for what would run as administrator.
    pub permissions: String,
    /// Added to what the agent is told in every conversation.
    pub instructions: String,
    /// Where agents work. Empty for a folder of their own.
    pub folder: String,
    /// Whether to have the agent started before it is asked anything.
    pub ready: bool,
    /// Folders with the settings and the account of each agent, for those who have more than one.
    pub claude_profile: String,
    pub codex_profile: String,
}

/// What was chosen for one keyboard. Everything empty is decided by Velora.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct KeyboardChoices {
    /// `apple` or `windows`.
    #[serde(rename = "type")]
    pub kind: String,
    /// What the keys beside the space bar do: `position`, as those in their place on a keyboard made for the
    /// chosen shortcuts; `left`, the same but leaving AltGr alone; or `label`, what they have printed.
    pub modifiers: String,
    /// Language and layout, as Windows knows them: `0809:00000809`. With `+apple`, as Apple prints it.
    pub layout: String,
    /// Swaps the keys above Tab and beside Z, which some European Apple keyboards send the other way round.
    pub iso: bool,
}

/// See the `velora-keyboard` crate.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct KeyboardOptions {
    /// `windows`, `macos`, or `auto` for those of the system each keyboard was made for.
    pub shortcuts: String,
    /// By maker and model, such as `046d:c548`.
    pub devices: BTreeMap<String, KeyboardChoices>,
    pub command_alone: bool,
    /// `fn` or `option`.
    pub right_option: String,
    pub symbols: bool,
    /// `same`, `control`, `command`, `escape`, `language` or `nothing`.
    pub caps_lock: String,
    pub text_keys: bool,
    pub window_keys: bool,
    pub capture_keys: bool,
    pub desktop_keys: bool,
    pub control_keys: bool,
    /// `media` or `function`.
    pub fkeys: String,
    pub brightness_step: f32,
    /// Programs and titles of windows, separated by commas, where keys are left alone.
    pub excluded: String,
    pub excluded_titles: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct TerminalOptions {
    /// `theme`, or one of those in [`crate::schemes`].
    pub scheme: String,
    /// `acrylic`, `transparent` or `solid`.
    pub material: String,
    pub opacity: f32,
    pub font: String,
    pub font_size: f32,
    pub line_height: f32,
    pub padding: f32,
    /// `bar`, `block` or `underline`.
    pub cursor: String,
    pub cursor_blink: bool,
    pub smooth: bool,
    /// `auto`, `powershell`, `wsl`, `bash`, `cmd` or `custom`, which runs `command`.
    pub shell: String,
    pub command: String,
    pub linux: bool,
    /// `linux`, `short` or `own`.
    pub prompt: String,
    /// Empty for the user's own folder.
    pub folder: String,
    pub suggestions: bool,
    pub marks: bool,
    pub copy_on_select: bool,
    pub confirm: bool,
    pub scrollback: f64,
    pub hotkey: bool,
}

/// Pictures of the screen.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct CaptureOptions {
    /// `both`, `copy` or `save`: what Enter does with them.
    pub accept: String,
    /// Whether that happens as soon as the area is chosen, instead of letting the user write on it.
    pub at_once: bool,
    /// Empty for the folder of Windows.
    pub folder: String,
    /// With the codes of `strftime`. Empty for a name in the language of Velora.
    pub name: String,
    /// `png` or `jpg`.
    pub format: String,
    pub jpeg_quality: f32,
    pub pointer: bool,
    /// How dark what stays out gets.
    pub shade: f32,
    pub magnifier: bool,
    /// Start with the area of the last time.
    pub last_area: bool,
    /// Show the result in a corner.
    pub notice: bool,
    /// Whether the Print Screen key opens it.
    pub print_screen: bool,
}

/// Videos of the screen.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RecordOptions {
    /// `high`, `balanced`, `small`, `tiny`, or `custom` for `loss`.
    pub quality: String,
    /// From 0, nothing lost, to 51.
    pub loss: f32,
    /// `h264` or `h265`.
    pub codec: String,
    /// `auto`, for the graphics card when it can, or `cpu`.
    pub encoder: String,
    pub fps: String,
    /// Height in lines it is reduced to, or `original`.
    pub size: String,
    /// What the computer plays.
    pub sound: bool,
    pub microphone: bool,
    pub pointer: bool,
    /// Whether clicks can be seen.
    pub clicks: bool,
    /// Seconds before it starts.
    pub countdown: String,
    /// Empty for one inside Videos.
    pub folder: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PreviewOptions {
    /// PDFs and pictures opened from Velora open in it.
    pub opens: bool,
    /// The space bar shows what is chosen.
    pub space: bool,
    /// `auto`, `thumbs`, `outline` or `hidden`.
    pub side: String,
    /// `continuous`, `single` or `double`.
    pub pages: String,
    /// `auto`, `fit`, `width` or `actual`.
    pub zoom: String,
    pub remember: bool,
    /// The arrows go through the pictures of the folder.
    pub folder: bool,
    /// Text in pictures and in scanned pages can be selected.
    pub read: bool,
    /// Of the JPG files it saves, out of 100.
    pub quality: f32,
    /// Seconds each page lasts.
    pub slideshow: f32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct MonitorOptions {
    pub all: bool,
    pub group: bool,
    /// Milliseconds.
    pub interval: String,
    /// `celsius` or `fahrenheit`.
    pub degrees: String,
    pub confirm: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct NotesOptions {
    /// Where they are kept. Empty for the folder of Velora.
    pub folder: String,
    /// `changed`, `created` or `title`.
    pub sort: String,
    /// In groups: today, yesterday, this week…
    pub groups: bool,
    pub gallery: bool,
    /// Size of the text, in device-independent pixels.
    pub size: f32,
    /// Works out what ends in an equals sign.
    pub sums: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct CameraOptions {
    /// Where pictures and videos go. Empty for the camera roll of Windows.
    pub folder: String,
    /// Seconds before taking a picture.
    pub timer: String,
    /// Lines over what is seen: `none`, `thirds`, `golden`, `cross` or `square`.
    pub grid: String,
    pub mirror: bool,
    pub sound: bool,
    /// Reads the codes in front of it, also while it takes pictures.
    pub codes: bool,
    /// Whether videos have the sound of the microphone.
    pub microphone: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ReportOptions {
    /// What to do when a program of Velora fails: `auto`, `ask` or `never`. The first answer is given with the terms of use.
    pub ask: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct UpdateOptions {
    /// What to do with new versions of Velora: `auto`, `notify` or `off`.
    pub velora: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SystemOptions {
    /// `windows`, `en` or `es`.
    pub language: String,
    pub start_with_windows: bool,
    /// `launcher`, `menu` or `off`.
    pub windows_key: String,
    /// Whether choosing an application brings all its windows, or only the last one used.
    pub alt_tab_all_windows: bool,
    /// Whether Alt+Tab is shown on every monitor, or only on the one where the pointer is.
    pub alt_tab_all_monitors: bool,
    /// That of a controller offers to change to Explorer and open Xbox.
    pub xbox_button: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Config {
    pub appearance: Appearance,
    pub bar: BarOptions,
    pub calendar: CalendarOptions,
    pub notifications: NotificationOptions,
    pub spaces: SpacesOptions,
    pub stage: StageOptions,
    pub tiling: TilingOptions,
    pub dock: DockOptions,
    pub desktop: DesktopOptions,
    pub files: FilesOptions,
    pub search: SearchOptions,
    pub launcher: LauncherOptions,
    pub ai: AiOptions,
    pub keyboard: KeyboardOptions,
    pub terminal: TerminalOptions,
    pub capture: CaptureOptions,
    pub record: RecordOptions,
    pub preview: PreviewOptions,
    pub monitor: MonitorOptions,
    pub notes: NotesOptions,
    pub camera: CameraOptions,
    pub reports: ReportOptions,
    pub updates: UpdateOptions,
    pub system: SystemOptions,
    /// How the keys of each thing are written. See `crate::shortcuts`.
    pub shortcuts: BTreeMap<String, String>,
}

impl AiOptions {
    /// Model chosen for an agent, if any.
    pub fn model(&self, agent: &str) -> Option<&str> {
        let model = match agent {
            "claude" => &self.claude_model,
            "codex" => &self.codex_model,
            "gemini" => &self.gemini_model,
            _ => &self.agy_model,
        };
        Some(model.trim()).filter(|m| !m.is_empty())
    }

    /// Path of its model in the configuration.
    pub fn model_path(agent: &str) -> String {
        format!("ai.{agent}_model")
    }
}

pub fn path() -> PathBuf {
    log::data_dir().join("config.json")
}

/// What the user changed, exactly as saved.
fn saved() -> Value {
    let Ok(text) = std::fs::read_to_string(path()) else { return json!({}) };
    serde_json::from_str(text.trim_start_matches('\u{FEFF}')).unwrap_or_else(|e| {
        log!("config.json: {e}");
        json!({})
    })
}

/// Every option, with defaults for what the user never touched.
pub fn complete() -> Value {
    let mut whole: Value = serde_json::from_str(DEFAULT).expect("the default configuration is valid");
    let mut problems = Vec::new();
    theme::merge(&mut whole, &saved(), schema::CONFIG, &mut problems);
    problems.iter().for_each(|p| log!("config.json: {p}"));
    whole
}

impl Default for Config {
    fn default() -> Self {
        serde_json::from_str(DEFAULT).expect("the default configuration is valid")
    }
}

impl Config {
    pub fn load() -> Self {
        let config: Self = serde_json::from_value(complete()).unwrap_or_else(|e| {
            log!("config.json: {e}");
            Self::default()
        });
        crate::i18n::set(&config.system.language);
        crate::shortcuts::keep(&config.shortcuts);
        config
    }
}

/// Changes to the built-in themes: `{"all": {...}, "light": {...}, "dark": {...}}`.
pub fn custom() -> Value {
    saved()["custom"].take()
}

/// Reads an option by path, such as `dock.auto_hide`.
pub fn at<'a>(value: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(value, |v, key| &v[key])
}

/// Sets an option by path, creating what is missing. `None` removes it.
pub fn put(root: &mut Value, path: &str, value: Option<Value>) {
    let (parents, key) = path.rsplit_once('.').unwrap_or(("", path));
    let mut here = root;
    for step in parents.split('.').filter(|s| !s.is_empty()) {
        if !here[step].is_object() {
            if value.is_none() {
                return;
            }
            here[step] = Value::Object(Map::new());
        }
        here = &mut here[step];
    }
    match value {
        Some(value) => here[key] = value,
        None => {
            here.as_object_mut().map(|m| m.remove(key));
        }
    }
}

/// Writes a JSON file so that readers never see half of it.
pub fn write_json(path: &std::path::Path, value: &Value) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(value)? + "\n";
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}

/// Saves one option and tells every component.
pub fn set(path: &str, value: Value) {
    let mut all = saved();
    put(&mut all, path, Some(value));
    save(&all);
}

/// Saves several changes at once, to the options and to the theme in use, and tells every component only once. Without
/// a value, each one goes back to how it comes.
pub fn change(theme_id: &str, changes: &[(schema::Scope, String, Option<Value>)]) {
    let apart = !theme::is_built_in(theme_id);
    let mut own = if apart { theme::source(theme_id).ok() } else { None };
    let mut all = saved();
    let mut touched = false;
    for (scope, path, value) in changes {
        match (scope, &mut own) {
            (schema::Scope::Theme, Some(own)) => put(own, path, value.clone()),
            (schema::Scope::Theme, None) if apart => {}
            (schema::Scope::Theme, None) => {
                put(&mut all, &format!("custom.{}.{path}", theme::layer(theme_id, path)), value.clone());
                touched = true;
            }
            (schema::Scope::Config, _) => {
                put(&mut all, path, value.clone());
                touched = true;
            }
        }
    }
    if let Some(own) = own
        && changes.iter().any(|(scope, ..)| *scope == schema::Scope::Theme)
        && let Err(e) = write_json(&theme::file(theme_id), &own)
    {
        log!("save theme {theme_id}: {e}");
    }
    if touched { save(&all) } else { ipc::announce_config() }
}

/// Saves a change to the built-in themes. `layer` is `all`, `light` or `dark`; `None` undoes the change.
pub fn set_custom(layer: &str, path: &str, value: Option<Value>) {
    let mut all = saved();
    put(&mut all, &format!("custom.{layer}.{path}"), value);
    save(&all);
}

/// Forgets every change to the built-in themes.
pub fn clear_custom() {
    let mut all = saved();
    put(&mut all, "custom", None);
    save(&all);
}

fn save(value: &Value) {
    match write_json(&path(), value) {
        Ok(()) => ipc::announce_config(),
        Err(e) => log!("save config.json: {e}"),
    }
}

/// Changes whenever the configuration or a theme is written, by Velora or by any editor.
pub fn stamp() -> u64 {
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(theme::folder()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.push(path());
    files.sort();
    files.iter().fold(0u64, |sum, file| {
        let time = file.metadata().and_then(|m| m.modified()).ok();
        let nanos = time.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
        sum.rotate_left(7) ^ nanos
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_set_and_removed_by_path() {
        let mut v = json!({"dock": {"auto_hide": true}});
        put(&mut v, "bar.icons.color", Some(json!("#FFFFFF")));
        assert_eq!(at(&v, "bar.icons.color"), "#FFFFFF");
        put(&mut v, "dock.auto_hide", None);
        put(&mut v, "never.there", None);
        assert_eq!(v, json!({"dock": {}, "bar": {"icons": {"color": "#FFFFFF"}}}));
    }

    #[test]
    fn default_configuration_loads() {
        let config: Config = serde_json::from_str(DEFAULT).unwrap();
        assert!(!config.desktop.recycle_bin && config.dock.recycle_bin);
    }
}
