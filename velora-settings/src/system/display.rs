//! The screens: size, frequency, scale, direction, light and where each one is.

use super::{Answer, Change, Control, Done, Group, Panel, Row, Shown, Undo, buttons, part};
use velora_core::i18n::tr;
use velora_core::{log, power};
use velora_core::win::from_wide;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{HANDLE, LPARAM, LUID, POINTL, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::core::{BOOL, HSTRING, PCWSTR};

pub const PANEL: Panel = Panel {
    name: "display",
    title: ("Display", "Pantalla"),
    glyph: '\u{E7F4}',
    words: "screen monitor resolution scale refresh rate hz brightness hdr orientation projector resolución escala frecuencia brillo orientación proyector duplicar extender",
    read,
    change,
};

const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Mode {
    width: u32,
    height: u32,
    hz: u32,
}

/// Enough to recognise a source or a target of a card.
#[derive(Clone, Copy)]
struct Place {
    adapter: LUID,
    id: u32,
}

struct Screen {
    /// The name GDI gives it, such as `\\.\DISPLAY1`.
    device: String,
    name: String,
    source: Place,
    target: Place,
    now: DEVMODEW,
}

fn header(kind: i32, size: usize, place: Place) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(kind), size: size as u32, adapterId: place.adapter, id: place.id }
}

fn blank() -> DEVMODEW {
    DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() }
}

fn settings(device: &str, which: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut mode = blank();
    unsafe { EnumDisplaySettingsExW(&HSTRING::from(device), which, &mut mode, ENUM_DISPLAY_SETTINGS_FLAGS(0)) }.as_bool().then_some(mode)
}

fn mode_of(mode: &DEVMODEW) -> Mode {
    Mode { width: mode.dmPelsWidth, height: mode.dmPelsHeight, hz: mode.dmDisplayFrequency }
}

fn position(mode: &DEVMODEW) -> POINTL {
    unsafe { mode.Anonymous1.Anonymous2.dmPosition }
}

fn direction(mode: &DEVMODEW) -> DEVMODE_DISPLAY_ORIENTATION {
    unsafe { mode.Anonymous1.Anonymous2.dmDisplayOrientation }
}

fn screens() -> Vec<Screen> {
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes).is_err() {
            return Vec::new();
        }
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, path.as_mut_ptr(), &mut modes, mode.as_mut_ptr(), None).is_err() {
            return Vec::new();
        }
        let mut found: Vec<Screen> = Vec::new();
        for p in &path[..paths as usize] {
            let source = Place { adapter: p.sourceInfo.adapterId, id: p.sourceInfo.id };
            let target = Place { adapter: p.targetInfo.adapterId, id: p.targetInfo.id };
            let mut gdi = DISPLAYCONFIG_SOURCE_DEVICE_NAME { header: header(1, size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(), source), ..Default::default() };
            let mut own = DISPLAYCONFIG_TARGET_DEVICE_NAME { header: header(2, size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(), target), ..Default::default() };
            if DisplayConfigGetDeviceInfo(&mut gdi.header) != 0 {
                continue;
            }
            DisplayConfigGetDeviceInfo(&mut own.header);
            let device = from_wide(&gdi.viewGdiDeviceName);
            let mut name = from_wide(&own.monitorFriendlyDeviceName);
            if name.is_empty() {
                name = tr("Built-in screen", "Pantalla integrada").to_owned();
            }
            // Those that show the same share what follows.
            if let Some(same) = found.iter_mut().find(|s| s.device == device) {
                same.name = format!("{} + {name}", same.name);
                continue;
            }
            if let Some(now) = settings(&device, ENUM_CURRENT_SETTINGS) {
                found.push(Screen { device, name, source, target, now });
            }
        }
        found.sort_by_key(|s| (position(&s.now).x != 0 || position(&s.now).y != 0, s.device.clone()));
        found
    }
}

fn modes(device: &str) -> Vec<Mode> {
    let mut all: Vec<Mode> = (0..).map_while(|i| settings(device, ENUM_DISPLAY_SETTINGS_MODE(i))).filter(|m| m.dmBitsPerPel >= 32).map(|m| mode_of(&m)).collect();
    all.sort_by_key(|m| std::cmp::Reverse((m.width as u64 * m.height as u64, m.width, m.hz)));
    all.dedup();
    all
}

fn sizes(all: &[Mode]) -> Vec<(u32, u32)> {
    let mut sizes: Vec<(u32, u32)> = all.iter().map(|m| (m.width, m.height)).filter(|(w, h)| w.max(h) >= &800).collect();
    sizes.dedup();
    sizes
}

fn frequencies(all: &[Mode], width: u32, height: u32) -> Vec<u32> {
    let mut list: Vec<u32> = all.iter().filter(|m| (m.width, m.height) == (width, height)).map(|m| m.hz).collect();
    list.dedup();
    list
}

#[repr(C)]
struct ScaleNow {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    least: i32,
    now: i32,
    most: i32,
}

#[repr(C)]
struct ScaleNew {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    wanted: i32,
}

/// The scales it allows, which one it has and which one Windows recommends. The settings of Windows use the same; there is
/// no public description.
fn scale(source: Place) -> Option<(Vec<u32>, usize, usize)> {
    let mut ask = ScaleNow { header: header(-3, size_of::<ScaleNow>(), source), least: 0, now: 0, most: 0 };
    if unsafe { DisplayConfigGetDeviceInfo(&mut ask.header) } != 0 {
        return None;
    }
    // They are counted from the recommended one.
    let recommended = usize::try_from(-ask.least).ok()?;
    let last = usize::try_from(recommended as i32 + ask.most).ok()?.min(SCALES.len() - 1);
    let now = usize::try_from(recommended as i32 + ask.now).ok()?.min(last);
    Some((SCALES[..=last].to_vec(), now, recommended))
}

fn set_scale(source: Place, wanted: i32) -> bool {
    let ask = ScaleNew { header: header(-4, size_of::<ScaleNew>(), source), wanted };
    unsafe { DisplayConfigSetDeviceInfo(&ask.header) == 0 }
}

/// Whether it can show high dynamic range, and does.
fn hdr(target: Place) -> Option<bool> {
    let mut ask = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO { header: header(9, size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(), target), ..Default::default() };
    let answered = unsafe { DisplayConfigGetDeviceInfo(&mut ask.header) } == 0;
    let bits = unsafe { ask.Anonymous.value };
    (answered && bits & 1 != 0).then_some(bits & 2 != 0)
}

fn set_hdr(target: Place, on: bool) -> bool {
    let mut ask = DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE { header: header(10, size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>(), target), ..Default::default() };
    ask.Anonymous.value = on as u32;
    unsafe { DisplayConfigSetDeviceInfo(&ask.header) == 0 }
}

// Light. The screen of a portable computer answers to its driver, and the others through their cable.

fn monitor_of(device: &str) -> Option<HMONITOR> {
    struct Search<'a>(&'a str, Option<HMONITOR>);
    unsafe extern "system" fn look(monitor: HMONITOR, _: HDC, _: *mut RECT, search: LPARAM) -> BOOL {
        unsafe {
            let search = &mut *(search.0 as *mut Search);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() && from_wide(&info.szDevice) == search.0 {
                search.1 = Some(monitor);
            }
        }
        true.into()
    }
    let mut search = Search(device, None);
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(look), LPARAM(&raw mut search as isize)) };
    search.1
}

/// Does something with the screen at the other end of the cable.
fn through_cable<R>(device: &str, run: impl FnOnce(HANDLE) -> Option<R>) -> Option<R> {
    unsafe {
        let monitor = monitor_of(device)?;
        let mut count = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count).ok()?;
        let mut list = vec![PHYSICAL_MONITOR::default(); count as usize];
        GetPhysicalMonitorsFromHMONITOR(monitor, &mut list).ok()?;
        let result = list.first().and_then(|m| run({ m.hPhysicalMonitor }));
        let _ = DestroyPhysicalMonitors(&list);
        result
    }
}

/// From 0 to 1.
fn light(device: &str, only: bool) -> Option<f32> {
    let cable = through_cable(device, |m| unsafe {
        let (mut least, mut now, mut most) = (0, 0, 0);
        (GetMonitorBrightness(m, &mut least, &mut now, &mut most) != 0 && most > least).then(|| (now.saturating_sub(least)) as f32 / (most - least) as f32)
    });
    cable.or_else(|| power::screen_light().filter(|_| only))
}

fn set_light(device: &str, at: f32) -> bool {
    let cable = through_cable(device, |m| unsafe {
        let (mut least, mut now, mut most) = (0, 0, 0);
        (GetMonitorBrightness(m, &mut least, &mut now, &mut most) != 0 && most > least).then(|| SetMonitorBrightness(m, least + (at * (most - least) as f32).round() as u32) != 0)
    });
    if let Some(done) = cable {
        return done;
    }
    power::set_screen_light(at)
}

// Changes.

fn apply(device: &str, mode: &DEVMODEW) -> Result<(), String> {
    let result = unsafe { ChangeDisplaySettingsExW(&HSTRING::from(device), Some(mode), None, CDS_UPDATEREGISTRY, None) };
    match result {
        DISP_CHANGE_SUCCESSFUL => Ok(()),
        DISP_CHANGE_RESTART => Err(tr("It will work after restarting.", "Funcionará después de reiniciar.").into()),
        code => {
            log!("{device}: {code:?}");
            Err(tr("The screen does not accept it.", "La pantalla no lo acepta.").into())
        }
    }
}

fn change_mode(screen: &Screen, edit: impl FnOnce(&mut DEVMODEW)) -> Answer {
    let (device, before) = (screen.device.clone(), screen.now);
    let mut new = before;
    edit(&mut new);
    apply(&device, &new)?;
    let undo: Undo = Box::new(move || {
        let _ = apply(&device, &before);
    });
    Ok(Done::Unsure(undo))
}

/// Puts every screen where it goes at once: `origin` becomes the first, and the rest keep their distance to it.
fn place(screens: &[Screen], at: impl Fn(&Screen) -> POINTL) -> Result<(), String> {
    let mut flags_of_all = Vec::new();
    for screen in screens {
        let to = at(screen);
        let mut mode = screen.now;
        mode.dmFields = DM_POSITION;
        mode.Anonymous1.Anonymous2.dmPosition = to;
        let mut flags = CDS_UPDATEREGISTRY | CDS_NORESET;
        if (to.x, to.y) == (0, 0) {
            flags |= CDS_SET_PRIMARY;
        }
        flags_of_all.push(unsafe { ChangeDisplaySettingsExW(&HSTRING::from(&screen.device), Some(&mode), None, flags, None) });
    }
    let last = unsafe { ChangeDisplaySettingsExW(PCWSTR::null(), None, None, CDS_TYPE(0), None) };
    if flags_of_all.into_iter().chain([last]).all(|r| r == DISP_CHANGE_SUCCESSFUL) {
        return Ok(());
    }
    Err(tr("Windows could not place the screens.", "Windows no pudo colocar las pantallas.").into())
}

/// Which side of the main screen another one is on.
fn side(main: &DEVMODEW, other: &DEVMODEW) -> usize {
    let p = position(other);
    match () {
        _ if p.x + other.dmPelsWidth as i32 <= 0 => 0,
        _ if p.x >= main.dmPelsWidth as i32 => 1,
        _ if p.y < 0 => 2,
        _ => 3,
    }
}

fn beside(main: &DEVMODEW, other: &DEVMODEW, side: usize) -> POINTL {
    let (mw, mh) = (main.dmPelsWidth as i32, main.dmPelsHeight as i32);
    let (w, h) = (other.dmPelsWidth as i32, other.dmPelsHeight as i32);
    match side {
        0 => POINTL { x: -w, y: (mh - h) / 2 },
        1 => POINTL { x: mw, y: (mh - h) / 2 },
        2 => POINTL { x: (mw - w) / 2, y: -h },
        _ => POINTL { x: (mw - w) / 2, y: mh },
    }
}

const TOPOLOGIES: [SET_DISPLAY_CONFIG_FLAGS; 4] = [SDC_TOPOLOGY_EXTEND, SDC_TOPOLOGY_CLONE, SDC_TOPOLOGY_INTERNAL, SDC_TOPOLOGY_EXTERNAL];

fn choice(options: Vec<String>, at: Option<usize>) -> Control {
    Control::Choice { options, at }
}

fn read() -> Shown {
    let screens = screens();
    let Some(main) = screens.first() else {
        return vec![Group::new("", vec![]).empty(tr("Windows does not say which screens there are.", "Windows no dice qué pantallas hay."))].into();
    };
    let several = screens.len() > 1;
    let mut groups = Vec::new();
    for (i, screen) in screens.iter().enumerate() {
        let device = &screen.device;
        let key = |what: &str| format!("{what}:{device}");
        let (all, now) = (modes(device), mode_of(&screen.now));
        let mut rows = Vec::new();
        if let Some(at) = light(device, !several) {
            rows.push(Row::new(key("light"), tr("Brightness", "Brillo"), Control::Slider { at, label: format!("{:.0} %", at * 100.0) }));
        }
        if let Some((scales, at, recommended)) = scale(screen.source) {
            let options = scales.iter().enumerate().map(|(i, s)| if i == recommended { format!("{s} % ({})", tr("recommended", "recomendada")) } else { format!("{s} %") });
            rows.push(Row::new(key("scale"), tr("Size of text and applications", "Tamaño del texto y las aplicaciones"), choice(options.collect(), Some(at))));
        }
        let sizes = sizes(&all);
        let at = sizes.iter().position(|s| *s == (now.width, now.height));
        rows.push(Row::new(key("size"), tr("Resolution", "Resolución"), choice(sizes.iter().map(|(w, h)| format!("{w} × {h}")).collect(), at)));
        let hz = frequencies(&all, now.width, now.height);
        let at = hz.iter().position(|h| *h == now.hz);
        rows.push(Row::new(key("hz"), tr("Refresh rate", "Frecuencia"), choice(hz.iter().map(|h| format!("{h} Hz")).collect(), at)));
        let ways = [tr("Landscape", "Horizontal"), tr("Portrait", "Vertical"), tr("Landscape, upside down", "Horizontal, invertida"), tr("Portrait, upside down", "Vertical, invertida")];
        rows.push(Row::new(key("turn"), tr("Orientation", "Orientación"), choice(ways.map(str::to_owned).to_vec(), Some(direction(&screen.now).0 as usize))));
        if let Some(on) = hdr(screen.target) {
            rows.push(Row::new(key("hdr"), "HDR", Control::Switch(on)).detail(tr("Brighter colours in films and games that have them.", "Colores más vivos en películas y juegos que los tengan.")));
        }
        if several && i > 0 {
            let sides = [tr("To the left", "A la izquierda"), tr("To the right", "A la derecha"), tr("Above", "Encima"), tr("Below", "Debajo")];
            rows.push(Row::new(key("side"), tr("Where it is from the main one", "Dónde está respecto a la principal"), choice(sides.map(str::to_owned).to_vec(), Some(side(&main.now, &screen.now)))));
            rows.push(Row::new(key("main"), tr("Main screen", "Pantalla principal"), buttons([tr("Make it the main one", "Hacerla principal")])).detail(tr("Where the bar and the Dock are.", "Donde están la barra y el Dock.")));
        }
        let title = if several && i == 0 { format!("{} ({})", screen.name, tr("main", "principal")) } else { screen.name.clone() };
        groups.push(Group::new(title, rows));
    }
    if several {
        let ways = [tr("One after another", "Una a continuación de otra"), tr("The same in all of them", "Lo mismo en todas"), tr("Only the first one", "Solo la primera"), tr("Only the second one", "Solo la segunda")];
        let row = Row::new("several", tr("What they show", "Qué muestran"), choice(ways.map(str::to_owned).to_vec(), Some(0)));
        groups.push(Group::new(tr("Several screens", "Varias pantallas"), vec![row]));
    }
    groups.into()
}

fn change(key: &str, change: Change) -> Answer {
    let screens = screens();
    let not = || tr("Windows did not accept it.", "Windows no lo aceptó.").to_owned();
    if let ("several", Change::Choose(i)) = (key, &change) {
        let Some(topology) = TOPOLOGIES.get(*i) else { return Ok(Done::Well) };
        return if unsafe { SetDisplayConfig(None, None, SDC_APPLY | *topology) } == 0 { Ok(Done::Well) } else { Err(not()) };
    }
    let Some((what, device)) = key.split_once(':') else { return Ok(Done::Well) };
    let Some(screen) = screens.iter().find(|s| s.device == device) else { return Ok(Done::Well) };
    debug_assert_eq!(part(key, what), Some(device));
    let now = mode_of(&screen.now);
    match (what, change) {
        ("light", Change::Slide(at)) => {
            if !set_light(device, at) {
                return Err(not());
            }
        }
        ("scale", Change::Choose(i)) => {
            let (_, before, recommended) = scale(screen.source).ok_or_else(not)?;
            let (source, back) = (screen.source, before as i32 - recommended as i32);
            if !set_scale(source, i as i32 - recommended as i32) {
                return Err(not());
            }
            return Ok(Done::Unsure(Box::new(move || {
                set_scale(source, back);
            })));
        }
        ("size", Change::Choose(i)) => {
            let all = modes(device);
            let Some((width, height)) = sizes(&all).get(i).copied() else { return Ok(Done::Well) };
            let hz = frequencies(&all, width, height);
            let hz = hz.iter().find(|h| **h == now.hz).or(hz.first()).copied().unwrap_or(now.hz);
            return change_mode(screen, |m| {
                m.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
                (m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency) = (width, height, hz);
            });
        }
        ("hz", Change::Choose(i)) => {
            let Some(hz) = frequencies(&modes(device), now.width, now.height).get(i).copied() else { return Ok(Done::Well) };
            return change_mode(screen, |m| {
                m.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
                m.dmDisplayFrequency = hz;
            });
        }
        ("turn", Change::Choose(i)) => {
            let turned = (direction(&screen.now).0 as usize + i) % 2 == 1;
            return change_mode(screen, |m| {
                m.dmFields = DM_DISPLAYORIENTATION | DM_PELSWIDTH | DM_PELSHEIGHT;
                m.Anonymous1.Anonymous2.dmDisplayOrientation = DEVMODE_DISPLAY_ORIENTATION(i as u32);
                if turned {
                    (m.dmPelsWidth, m.dmPelsHeight) = (m.dmPelsHeight, m.dmPelsWidth);
                }
            });
        }
        ("hdr", Change::Switch(on)) => {
            if !set_hdr(screen.target, on) {
                return Err(not());
            }
        }
        ("side", Change::Choose(side)) => {
            let main = screens[0].now;
            place(&screens, |s| if s.device == device { beside(&main, &s.now, side) } else { position(&s.now) })?;
        }
        ("main", Change::Press(_)) => {
            let origin = position(&screen.now);
            place(&screens, |s| POINTL { x: position(&s.now).x - origin.x, y: position(&s.now).y - origin.y })?;
        }
        _ => {}
    }
    Ok(Done::Well)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(width: u32, height: u32, x: i32, y: i32) -> DEVMODEW {
        let mut m = DEVMODEW { dmPelsWidth: width, dmPelsHeight: height, ..blank() };
        m.Anonymous1.Anonymous2.dmPosition = POINTL { x, y };
        m
    }

    #[test]
    fn a_screen_goes_to_the_side_it_is_told() {
        let main = screen(3840, 2160, 0, 0);
        for i in 0..4 {
            let at = beside(&main, &screen(1920, 1080, 0, 0), i);
            assert_eq!(side(&main, &screen(1920, 1080, at.x, at.y)), i, "{at:?}");
        }
    }

    #[test]
    fn sizes_and_frequencies_come_once() {
        let m = |width, height, hz| Mode { width, height, hz };
        let all = [m(3840, 2160, 120), m(3840, 2160, 60), m(1920, 1080, 60), m(640, 480, 60)];
        assert_eq!(sizes(&all), [(3840, 2160), (1920, 1080)]);
        assert_eq!(frequencies(&all, 3840, 2160), [120, 60]);
    }
}
