//! La capa que escucha el teclado, en un hilo propio de prioridad alta: Windows espera su respuesta en cada
//! pulsación.

use crate::devices::{self, Profile, handles};
use crate::engine::{Action, Engine, Options, Out, Place};
use crate::output;
use crate::router::{Dev, Habits, Router};
use crate::windows_of;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use velora_core::config::KeyboardOptions;
use velora_core::ipc::{self, KeysOrder};
use velora_core::win::{
    HIGH_INTEGRITY, Handle, create_window, integrity, is_administrator, is_administrator_window, is_out_of_reach, process_path, reaches_everything,
    register_class, window_pid, window_text,
};
use velora_core::{log, process};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::GlobalAddAtomW;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

/// La de la capa que solo atiende a las ventanas de administrador.
const HELPER_CLASS: PCWSTR = if cfg!(debug_assertions) { w!("Velora.Keys.Administrator.Dev") } else { w!("Velora.Keys.Administrator") };
/// Marca de las teclas de las pruebas, solo en compilaciones de desarrollo.
const TEST_KEY: usize = 0x5445_5354;
/// La de MagicKey, de donde viene esta capa. Mientras una de las dos la tenga, la otra se aparta.
const ONLY_ONE: PCWSTR =
    if cfg!(debug_assertions) { w!("Local\\MagicKeyRemapper.Dev") } else { w!("Local\\MagicKeyRemapper") };

/// La de la capa que atiende a las ventanas de administrador.
const ONLY_ADMINISTRATOR: PCWSTR =
    if cfg!(debug_assertions) { w!("Local\\Velora.Keyboard.Administrator.Dev") } else { w!("Local\\Velora.Keyboard.Administrator") };

const MSG_MOUSE: u32 = WM_APP + 2;
const MSG_PAUSE: u32 = WM_APP + 3;
const MSG_TEST: u32 = WM_APP + 5;
const MSG_LOOK: u32 = WM_APP + 6;
const TIMER_STALE: usize = 1;
const TIMER_RETRY: usize = 2;
/// Quien pidió que las teclas se quedaran como vienen no ha vuelto a decir nada.
const TIMER_REST: usize = 3;
const REST: u32 = 30_000;

/// Esta capa solo atiende a las ventanas de administrador, porque la del escritorio no puede.
static ADMINISTRATOR: AtomicBool = AtomicBool::new(false);
/// La ventana en primer plano cambió con teclas pulsadas, y hay que mirarla cuando se suelten.
static LOOK_LATER: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Veces que se ha intentado ponerla en marcha mientras había otra.
static TRIES: AtomicU32 = AtomicU32::new(0);
static KEYS: AtomicIsize = AtomicIsize::new(0);
static MOUSE: AtomicIsize = AtomicIsize::new(0);
static EVENTS: [AtomicIsize; 2] = [AtomicIsize::new(0), AtomicIsize::new(0)];
static PAUSED: AtomicBool = AtomicBool::new(false);
/// El gancho está quitado un momento, porque alguien lee todas las teclas.
static RESTING: AtomicBool = AtomicBool::new(false);
/// Última vez que el gancho recibió algo, y que hubo que ponerlo otra vez.
static HEARD: AtomicU32 = AtomicU32::new(0);
static MENDED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static ROUTER: RefCell<Router> = RefCell::new(Router::new(Engine::new(Options::default())));
    static SETTINGS: RefCell<KeyboardOptions> = RefCell::new(velora_core::config::Config::default().keyboard);
    static BUFFER: RefCell<Vec<Out>> = RefCell::new(Vec::with_capacity(32));
    static DEVICES: RefCell<HashMap<isize, Rc<Profile>>> = RefCell::default();
    /// Distribución del último teclado en el que se escribió.
    static LAYOUT: RefCell<String> = const { RefCell::new(String::new()) };
    /// Cómo es ese teclado.
    static TYPING: Cell<Habits> = Cell::default();
    /// Lo que impide que haya dos capas a la vez.
    static MINE: RefCell<Option<Vec<Handle>>> = const { RefCell::new(None) };
}

/// Las acciones, en el orden en que viajan en `wParam`.
pub(crate) const ACTIONS: [Action; 32] = [
    Action::Monitor,
    Action::HideOthers,
    Action::Quit,
    Action::ShowDesktop,
    Action::ToggleDock,
    Action::LogOut,
    Action::CaptureScreen,
    Action::CaptureArea,
    Action::CopyScreen,
    Action::CopyArea,
    Action::FindFiles,
    Action::BrightnessUp,
    Action::BrightnessDown,
    Action::Lock,
    Action::Minimize,
    Action::Hide,
    Action::Search,
    Action::Apps,
    Action::NextLanguage,
    Action::TogglePause,
    Action::ToggleFkeys,
    Action::Overview,
    Action::CaptureVideo,
    Action::StopCapture,
    Action::PreviousDesktop,
    Action::NextDesktop,
    Action::Desktop(0),
    Action::Desktop(1),
    Action::Desktop(2),
    Action::Desktop(3),
    Action::Desktop(4),
    Action::Desktop(5),
];

const HELPER: &str = "--administrator-keys";

/// Lleva los atajos a las ventanas de administrador, si este programa lo es y Velora es el escritorio.
///
/// Windows no deja que un programa normal lea ni escriba teclas en ellas, así que la capa del escritorio deja de
/// funcionar en cuanto hay una delante. Un programa de Velora abierto como administrador sí puede, mientras esté
/// abierto. Fuera de ellas se aparta.
///
/// Lo hace otro proceso, porque un gancho no recibe las teclas de las ventanas de su propio programa si este usa
/// también Raw Input. Es este mismo ejecutable y no otro: el que el usuario autorizó.
pub fn serve_administrator() {
    if is_administrator() && ipc::find(ipc::DESKTOP_CLASS).is_some_and(|desktop| !is_administrator_window(desktop)) {
        let started = std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| {
            process::spawn(&exe, &format!("{HELPER} {}", std::process::id())).map_err(|e| e.message())
        });
        if let Err(e) = started {
            log!("keyboard layer of administrator: {e}");
        }
    }
}

/// Si este proceso es el que abrió [`serve_administrator`], hace su trabajo hasta que se cierre quien lo abrió. Va
/// al principio del programa.
pub fn is_helper() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(HELPER) {
        return false;
    }
    if let Some(parent) = args.next().and_then(|pid| pid.parse().ok()) {
        ADMINISTRATOR.store(true, Relaxed);
        listen(parent);
    }
    true
}

/// Escucha hasta que se cierre el programa `parent`. Es lo que hace el proceso de la capa.
pub fn serve(parent: u32) {
    let stop = |hwnd| unsafe {
        let stop = WPARAM(KeysOrder::Stop as usize);
        SendMessageTimeoutW(hwnd, ipc::keys_order_message(), stop, LPARAM(0), SMTO_ABORTIFHUNG, 500, None);
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    while let Some(other) = ipc::find(ipc::KEYS_CLASS) {
        // Se queda la que llega a más sitios. Si no, puede que la otra se esté cerrando.
        if reaches_everything() && integrity(window_pid(other)) < HIGH_INTEGRITY {
            stop(other);
        } else if Instant::now() > deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if reaches_everything() {
        // Esta ya hace lo suyo.
        while let Some(helper) = ipc::find(HELPER_CLASS).filter(|_| Instant::now() < deadline) {
            stop(helper);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    listen(parent);
}

fn listen(parent: u32) {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent).map(Handle) else { return log!("keyboard layer: nobody to serve") };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let class = if ADMINISTRATOR.load(Relaxed) { HELPER_CLASS } else { ipc::KEYS_CLASS };
        register_class(class, WNDCLASS_STYLES(0), Some(wndproc));
        let Ok(hwnd) = create_window(class, "Velora Keyboard", WS_EX_TOOLWINDOW, WS_POPUP, RECT::default(), None) else { return };
        WINDOW.store(hwnd.0 as isize, Relaxed);
        // El escritorio tiene menos permisos que esta capa, si llega a todas partes.
        for message in [ipc::keys_order_message(), ipc::keys_move_message()] {
            let _ = ChangeWindowMessageFilterEx(hwnd, message, MSGFLT_ALLOW, None);
        }
        // Avisa también de los teclados que se conectan y se quitan.
        let page = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY, hwndTarget: hwnd };
        if let Err(e) = RegisterRawInputDevices(&[page], size_of::<RAWINPUTDEVICE>() as u32) {
            log!("raw input: {e}");
        }
        let (process, window) = (process.0.0 as isize, hwnd.0 as isize);
        std::thread::spawn(move || {
            WaitForSingleObject(HANDLE(process as *mut _), INFINITE);
            let _ = PostMessageW(Some(HWND(window as *mut _)), ipc::keys_order_message(), WPARAM(KeysOrder::Stop as usize), LPARAM(0));
        });
        apply(velora_core::config::Config::load().keyboard);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        // Quien espera al programa lo usa hasta el final.
        let _ = CloseHandle(HANDLE(process as *mut _));
    }
}

/// Cuenta al escritorio cómo está.
fn report() {
    if ADMINISTRATOR.load(Relaxed) {
        return;
    }
    let bits = [(is_on(), ipc::KEYS_ON), (is_paused(), ipc::KEYS_PAUSED), (reaches_everything(), ipc::KEYS_EVERYWHERE)];
    let state = bits.into_iter().filter(|(on, _)| *on).map(|(_, bit)| bit).sum();
    ipc::post(ipc::DESKTOP_CLASS, ipc::keys_state_message(), WPARAM(state), LPARAM(0));
}

/// El nombre de una distribución, como viaja en un mensaje.
pub(crate) fn pack(layout: &str) -> WPARAM {
    if layout.is_empty() {
        return WPARAM(0);
    }
    WPARAM(usize::from(unsafe { GlobalAddAtomW(&HSTRING::from(layout)) }))
}

unsafe fn apply(settings: KeyboardOptions) {
    unsafe {
        with(|router, outs| {
            // Se suelta lo que esté pulsado con las reglas de antes.
            router.reset(outs);
        });
        SETTINGS.set(settings);
        refresh();
        report();
        look(GetForegroundWindow());
    }
}

/// Mira qué teclados hay. El gancho solo está puesto si alguno lo necesita, para que los demás no esperen.
unsafe fn refresh() {
    unsafe {
        let hwnd = HWND(WINDOW.load(Relaxed) as *mut _);
        DEVICES.with_borrow_mut(HashMap::clear);
        let all: Vec<Rc<Profile>> = handles().into_iter().map(|h| device(h)).collect();
        // Mientras no se sepa más, se supone que se escribe en el de Apple.
        let served = || all.iter().filter(|p| p.dev == Dev::Mac);
        let Some(first) = served().find(|p| p.apple).or_else(|| served().next()) else { return turn_off() };
        with(|router, _| {
            router.cur = Dev::Mac;
            router.adapt(first.options, first.swap);
        });
        TYPING.set(habits(first));
        if KEYS.load(Relaxed) != 0 || RESTING.load(Relaxed) {
            return;
        }
        if !alone() {
            // La de una versión anterior se cierra enseguida. MagicKey, cuando quiera el usuario.
            let tries = TRIES.fetch_add(1, Relaxed);
            if tries == 25 && !ADMINISTRATOR.load(Relaxed) {
                log!("keyboard: MagicKey is running, waiting for it to close");
            }
            SetTimer(Some(hwnd), TIMER_RETRY, if tries < 25 { 200 } else { 5000 }, None);
            return;
        }
        let _ = KillTimer(Some(hwnd), TIMER_RETRY);
        hook();
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        for (slot, event) in EVENTS.iter().zip([EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_DESKTOPSWITCH]) {
            slot.store(SetWinEventHook(event, event, None, Some(on_event), 0, 0, flags).0 as isize, Relaxed);
        }
        SetTimer(Some(hwnd), TIMER_STALE, 250, None);
        let whose = match () {
            _ if ADMINISTRATOR.load(Relaxed) => ", only for the windows of administrator",
            _ if reaches_everything() => ", for every program",
            _ => "",
        };
        log!("keyboard layer on: {} keyboards{whose}", served().count());
    }
}

fn habits(profile: &Profile) -> Habits {
    Habits { swap: profile.swap, mac: profile.options.mac, served: profile.dev == Dev::Mac }
}

/// Quita el gancho para que otro programa lea las teclas como vienen, y dice cómo es el teclado en el que se escribe. Si no
/// se fuera primero, al notar que no le llega nada lo pondría otra vez, y delante.
unsafe fn rest(hwnd: HWND) -> Habits {
    unsafe {
        let hook = KEYS.swap(0, Relaxed);
        if hook != 0 {
            with(|router, outs| router.reset(outs));
            let _ = UnhookWindowsHookEx(HHOOK(hook as *mut _));
            RESTING.store(true, Relaxed);
        }
        if RESTING.load(Relaxed) {
            SetTimer(Some(hwnd), TIMER_REST, REST, None);
        }
        TYPING.get()
    }
}

unsafe fn wake(hwnd: HWND) {
    let _ = unsafe { KillTimer(Some(hwnd), TIMER_REST) };
    if RESTING.swap(false, Relaxed) {
        unsafe { hook() };
    }
}

unsafe fn turn_off() {
    unsafe {
        RESTING.store(false, Relaxed);
        let hwnd = HWND(WINDOW.load(Relaxed) as *mut _);
        let _ = KillTimer(Some(hwnd), TIMER_STALE);
        let _ = KillTimer(Some(hwnd), TIMER_RETRY);
        mouse_hook(false);
        for events in EVENTS.iter().map(|e| e.swap(0, Relaxed)).filter(|e| *e != 0) {
            let _ = UnhookWinEvent(HWINEVENTHOOK(events as *mut _));
        }
        let hook = KEYS.swap(0, Relaxed);
        if hook != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(hook as *mut _));
            log!("keyboard layer off");
        }
        drop(MINE.take());
    }
}

/// Si ninguna otra capa como esta está en marcha.
unsafe fn alone() -> bool {
    if MINE.with_borrow(Option::is_some) {
        return true;
    }
    unsafe {
        let take = |name| {
            let handle = CreateMutexW(None, true, name).map(Handle).ok()?;
            (GetLastError() != ERROR_ALREADY_EXISTS).then_some(handle)
        };
        let names: &[PCWSTR] = match () {
            _ if ADMINISTRATOR.load(Relaxed) => &[ONLY_ADMINISTRATOR],
            _ if reaches_everything() => &[ONLY_ONE, ONLY_ADMINISTRATOR],
            _ => &[ONLY_ONE],
        };
        let mine: Option<Vec<Handle>> = names.iter().map(|n| take(*n)).collect();
        MINE.set(mine);
        MINE.with_borrow(Option::is_some)
    }
}

unsafe fn hook() {
    unsafe {
        let old = KEYS.swap(0, Relaxed);
        if old != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(old as *mut _));
        }
        let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
        match SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0) {
            Ok(hook) => KEYS.store(hook.0 as isize, Relaxed),
            Err(e) => log!("keyboard hook: {e}"),
        }
        HEARD.store(GetTickCount(), Relaxed);
    }
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        HEARD.store(GetTickCount(), Relaxed);
        let key = &*(l.0 as *const KBDLLHOOKSTRUCT);
        // Las pruebas no pueden pulsar un teclado de verdad: mandan las suyas marcadas.
        let test = cfg!(debug_assertions) && key.dwExtraInfo == TEST_KEY;
        if code != HC_ACTION as i32 || key.flags.contains(LLKHF_INJECTED) && !test {
            return CallNextHookEx(None, code, w, l);
        }
        // El Raw Input de las teclas anteriores aún sin leer dice de qué teclado venían, y hay que saberlo
        // antes de decidir esta.
        drain();
        let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let extended = key.flags.contains(LLKHF_EXTENDED);
        let mut swallow = false;
        BUFFER.with(|buffer| {
            let Ok(mut outs) = buffer.try_borrow_mut() else { return };
            outs.clear();
            let done = ROUTER.with(|r| {
                let mut r = r.try_borrow_mut().ok()?;
                let was = r.engine.cmd_held();
                let taken = r.on_key(key.vkCode as u16, key.scanCode, extended, down, key.time, &mut outs);
                Some((taken, was, r.engine.cmd_held()))
            });
            if let Some((taken, was, now)) = done {
                swallow = taken;
                emit(&outs, was, now);
            }
        });
        if test && !swallow {
            // Su Raw Input, que como el de verdad llega después.
            let hwnd = HWND(WINDOW.load(Relaxed) as *mut _);
            let how = WPARAM(extended as usize | (down as usize) << 1);
            let _ = PostMessageW(Some(hwnd), MSG_TEST, how, LPARAM(key.scanCode as isize));
        }
        if swallow { LRESULT(1) } else { CallNextHookEx(None, code, w, l) }
    }
}

/// Escribe las teclas y manda las acciones a quien las hace.
unsafe fn emit(outs: &[Out], was_cmd: bool, now_cmd: bool) {
    output::send(outs);
    unsafe {
        for out in outs {
            if let Out::Action(action) = out {
                let index = ACTIONS.iter().position(|a| a == action).unwrap_or(0);
                if *action == Action::TogglePause {
                    toggle_pause();
                    // La del escritorio hace lo mismo que esta, si no son la misma.
                    if !ADMINISTRATOR.load(Relaxed) {
                        continue;
                    }
                }
                let front = GetForegroundWindow();
                if windows_of::is_about_windows(*action) && is_administrator_window(front) && reaches_everything() {
                    // El escritorio no puede tocar esta ventana. Aparte, para no hacer esperar a las teclas.
                    let (action, front) = (*action, front.0 as isize);
                    std::thread::spawn(move || {
                        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                        windows_of::perform(action, HWND(front as *mut _));
                    });
                    continue;
                }
                // Las demás las hace el escritorio, y para poder abrir algo delante tiene que recibir una tecla. Va con
                // los modificadores como estén: soltarlos y volver a pulsarlos aquí podría dejar alguno pulsado.
                ipc::post(ipc::DESKTOP_CLASS, ipc::keyboard_message(), WPARAM(index), LPARAM(0));
                output::send(&[true, false].map(|down| Out::key(ipc::KEYBOARD_KEY as u16, down)));
            }
        }
        let hwnd = HWND(WINDOW.load(Relaxed) as *mut _);
        if LOOK_LATER.load(Relaxed) && !now_cmd {
            let _ = PostMessageW(Some(hwnd), MSG_LOOK, WPARAM(0), LPARAM(0));
        }
        if was_cmd != now_cmd {
            let _ = PostMessageW(Some(hwnd), MSG_MOUSE, WPARAM(now_cmd as usize), LPARAM(0));
        }
    }
}

/// Trabaja con el enrutador y escribe lo que produzca.
fn with<R>(f: impl FnOnce(&mut Router, &mut Vec<Out>) -> R) -> Option<R> {
    let mut outs = Vec::new();
    let (result, was, now) = ROUTER.with(|r| {
        let mut r = r.try_borrow_mut().ok()?;
        let was = r.engine.cmd_held();
        let result = f(&mut r, &mut outs);
        Some((result, was, r.engine.cmd_held()))
    })?;
    unsafe { emit(&outs, was, now) };
    Some(result)
}

/// Deja de tocar las teclas hasta que se llame otra vez.
fn toggle_pause() {
    let hwnd = HWND(WINDOW.load(Relaxed) as *mut _);
    let _ = unsafe { PostMessageW(Some(hwnd), MSG_PAUSE, WPARAM(0), LPARAM(0)) };
}

fn is_paused() -> bool {
    PAUSED.load(Relaxed)
}

/// Si hay algún teclado al que atender.
fn is_on() -> bool {
    KEYS.load(Relaxed) != 0
}

// El ratón: un clic mientras se mantiene Cmd quiere decir que no era Cmd solo.

unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let pressed = [WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_MBUTTONDOWN, WM_XBUTTONDOWN, WM_MOUSEWHEEL, WM_MOUSEHWHEEL];
    if code == HC_ACTION as i32 && pressed.contains(&(w.0 as u32)) {
        ROUTER.with(|r| {
            if let Ok(mut r) = r.try_borrow_mut() {
                r.engine.mouse_activity();
            }
        });
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// Solo está puesto mientras se mantiene Cmd, para no añadir latencia al ratón el resto del tiempo.
unsafe fn mouse_hook(on: bool) {
    unsafe {
        let now = MOUSE.load(Relaxed);
        if on && now == 0 {
            let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
            if let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0) {
                MOUSE.store(hook.0 as isize, Relaxed);
            }
        } else if !on && now != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(now as *mut _));
            MOUSE.store(0, Relaxed);
        }
    }
}

// La ventana en primer plano: en algunos programas la capa no hace nada.

fn list(text: &str) -> impl Iterator<Item = String> {
    text.split(',').map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty())
}

/// Si un programa está entre los que el usuario apartó.
pub fn is_excluded(settings: &KeyboardOptions, program: &str, title: &str) -> bool {
    let (program, title) = (program.to_lowercase(), title.to_lowercase());
    list(&settings.excluded).any(|e| e == program) || list(&settings.excluded_titles).any(|t| title.contains(&t))
}

unsafe fn look(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    let mut away = false;
    if ADMINISTRATOR.load(Relaxed) {
        away = !is_administrator_window(hwnd) || ipc::find(ipc::DESKTOP_CLASS).is_none();
        // Con Cmd+Tab pasa delante el selector, que no es de administrador, y Cmd tiene que seguir pulsado en él.
        let held = away && ROUTER.with(|r| r.try_borrow().is_ok_and(|r| r.engine.mods_held()));
        LOOK_LATER.store(held, Relaxed);
        if held {
            return;
        }
        // Los avisos de que cambió la configuración solo llegan a la capa del escritorio.
        if !away {
            let window = HWND(WINDOW.load(Relaxed) as *mut _);
            let _ = unsafe { PostMessageW(Some(window), ipc::keys_order_message(), WPARAM(KeysOrder::Reload as usize), LPARAM(0)) };
        }
    } else if is_out_of_reach(hwnd) {
        // Aquí ya no llegará el momento en que se suelten las teclas pulsadas.
        with(|router, outs| router.reset(outs));
    }
    let program = process_path(window_pid(hwnd)).and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
    let program = program.unwrap_or_default();
    let excluded = away || SETTINGS.with_borrow(|s| is_excluded(s, &program, &window_text(hwnd)));
    with(|router, outs| {
        router.set_excluded(excluded, outs);
        router.engine.place = place(&program);
    });
    learn_layout();
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32) {
    if event == EVENT_SYSTEM_DESKTOPSWITCH {
        // Al bloquear, o cuando Windows pide permiso, las teclas se sueltan donde no se ve.
        with(|router, outs| router.reset(outs));
        return;
    }
    unsafe { look(hwnd) };
}

/// Qué clase de programa es, por su ejecutable.
fn place(program: &str) -> Place {
    const FILES: &[&str] = &["velora-files", "velora-desktop", "explorer"];
    const BROWSERS: &[&str] = &["chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc", "zen", "librewolf", "chromium"];
    const TERMINALS: &[&str] = &[
        "velora-terminal", "windowsterminal", "conhost", "openconsole", "cmd", "powershell", "pwsh", "wsl", "mintty",
        "alacritty", "wezterm-gui", "putty", "kitty", "hyper", "tabby", "warp",
    ];
    let name = program.to_lowercase();
    let name = name.trim_end_matches(".exe");
    match () {
        _ if FILES.contains(&name) => Place::Files,
        _ if BROWSERS.contains(&name) => Place::Browser,
        _ if TERMINALS.contains(&name) => Place::Terminal,
        _ => Place::Other,
    }
}

/// Mira qué hacen algunas teclas en la distribución de la ventana en uso, si no es la de la última vez.
fn learn_layout() {
    thread_local!(static KNOWN: Cell<isize> = const { Cell::new(0) });
    let layout = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)) };
    if layout.0.is_null() || KNOWN.replace(layout.0 as isize) == layout.0 as isize {
        return;
    }
    let key = |scan| unsafe { MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK_EX, Some(layout)) } as u16;
    let mut altgr = [[false; 256]; 2];
    for (shift, keys) in altgr.iter_mut().enumerate() {
        let mut state = [0u8; 256];
        for held in [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU] {
            state[held.0 as usize] = 0x80;
        }
        state[VK_SHIFT.0 as usize] = 0x80 * shift as u8;
        // Números, letras y signos.
        for vk in (0x30..=0x5A).chain(0xBA..=0xE2) {
            let scan = unsafe { MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC_EX, Some(layout)) };
            let mut text = [0u16; 8];
            /// No tocar los acentos que haya a medias.
            const QUIET: u32 = 4;
            let count = unsafe { ToUnicodeEx(vk, scan, &state, &mut text, QUIET, Some(layout)) };
            keys[vk as usize] = scan != 0 && count != 0 && text[0] > 0x20;
        }
    }
    with(|router, _| {
        router.engine.iso_keys = (key(0x29), key(0x56));
        router.engine.altgr = altgr;
    });
}

// De qué teclado viene cada tecla.

unsafe fn device(handle: HANDLE) -> Rc<Profile> {
    let key = handle.0 as isize;
    if let Some(dev) = DEVICES.with_borrow(|d| d.get(&key).cloned()) {
        return dev;
    }
    let name = devices::key(&unsafe { devices::path(handle) });
    let profile = Rc::new(SETTINGS.with_borrow(|s| devices::profile(s, &name)));
    DEVICES.with_borrow_mut(|d| d.insert(key, profile.clone()));
    profile
}

/// Lee los `WM_INPUT` pendientes sin atender mensajes enviados, para no volver a entrar en el gancho.
unsafe fn drain() {
    unsafe {
        let hwnd = HWND(WINDOW.load(Relaxed) as *mut _);
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, Some(hwnd), WM_INPUT, WM_INPUT, PM_REMOVE | PM_QS_INPUT).as_bool() {
            on_raw(msg.lParam);
            DefWindowProcW(hwnd, WM_INPUT, msg.wParam, msg.lParam);
        }
    }
}

unsafe fn on_raw(l: LPARAM) {
    unsafe {
        let mut raw = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let header = size_of::<RAWINPUTHEADER>() as u32;
        let got = GetRawInputData(HRAWINPUT(l.0 as *mut _), RID_INPUT, Some((&raw mut raw).cast()), &mut size, header);
        // Sin dispositivo, la escribió un programa: este u otro.
        if got == u32::MAX || raw.header.dwType != RIM_TYPEKEYBOARD.0 || raw.header.hDevice.is_invalid() {
            return;
        }
        // Windows quita el gancho en silencio si alguna vez tarda. Entonces las teclas llegan por aquí y no
        // por él, y hay que ponerlo otra vez.
        let now = GetTickCount();
        let silent = now.wrapping_sub(HEARD.load(Relaxed)) > 1000 && now.wrapping_sub(MENDED.load(Relaxed)) > 5000;
        if silent && KEYS.load(Relaxed) != 0 {
            MENDED.store(now, Relaxed);
            hook();
            log!("keyboard hook set again");
        }
        let key = raw.data.keyboard;
        let profile = device(raw.header.hDevice);
        let flags = key.Flags as u32;
        typed(&profile, key.MakeCode, flags & RI_KEY_E0 != 0, flags & RI_KEY_BREAK == 0);
    }
}

/// Una tecla de un teclado, ya que se sabe de cuál.
unsafe fn typed(profile: &Profile, code: u16, extended: bool, down: bool) {
    TYPING.set(habits(profile));
    with(|router, outs| {
        if profile.dev == Dev::Mac {
            router.adapt(profile.options, profile.swap);
        }
        router.on_raw(profile.dev, code, extended, !down, outs);
    });
    // De la distribución se encarga el escritorio.
    if ADMINISTRATOR.load(Relaxed) || LAYOUT.with_borrow(|l| *l == profile.layout) {
        return;
    }
    LAYOUT.set(profile.layout.clone());
    ipc::post(ipc::DESKTOP_CLASS, ipc::keys_layout_message(), pack(&profile.layout), LPARAM(0));
}

/// Sin repetirse durante este tiempo, una tecla se soltó. Es lo que tarda con lo puesto en Windows, con margen.
unsafe fn stale_after() -> u32 {
    let (mut delay, mut speed) = (1u32, 31u32);
    let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETKEYBOARDDELAY, 0, Some((&raw mut delay).cast()), none);
        let _ = SystemParametersInfoW(SPI_GETKEYBOARDSPEED, 0, Some((&raw mut speed).cast()), none);
    }
    let rate = 25 + speed.min(31) * 275 / 31; // De 2,5 a 30 por segundo, por diez.
    ((delay.min(3) + 1) * 250 + 3 * 10_000 / rate + 400).max(1000)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            MSG_MOUSE => mouse_hook(w.0 != 0),
            WM_TIMER if w.0 == TIMER_RETRY => {
                refresh();
                report();
            }
            WM_TIMER if w.0 == TIMER_REST => wake(hwnd),
            WM_TIMER => {
                let after = stale_after();
                learn_layout();
                with(|router, outs| router.engine.check_stale(GetTickCount(), after, outs));
            }
            WM_INPUT => {
                on_raw(l);
                return DefWindowProcW(hwnd, msg, w, l);
            }
            MSG_TEST => {
                // El de verdad llega cuando Windows ya ha terminado con la tecla.
                std::thread::sleep(std::time::Duration::from_millis(5));
                let served = DEVICES.with_borrow(|d| d.values().find(|p| p.dev == Dev::Mac).cloned());
                if let Some(profile) = served {
                    typed(&profile, l.0 as u16, w.0 & 1 != 0, w.0 & 2 != 0);
                }
            }
            MSG_LOOK => {
                if LOOK_LATER.load(Relaxed) {
                    look(GetForegroundWindow());
                }
            }
            WM_INPUT_DEVICE_CHANGE => {
                refresh();
                report();
            }
            MSG_PAUSE => {
                let paused = !PAUSED.load(Relaxed);
                PAUSED.store(paused, Relaxed);
                with(|router, outs| router.set_paused(paused, outs));
                report();
            }
            m if m == ipc::keys_move_message() => {
                let window = HWND(w.0 as *mut _);
                // Las demás las mueve cualquiera.
                if is_administrator_window(window) {
                    let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
                    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
                    let _ = SetWindowPos(window, None, x, y, 0, 0, flags);
                }
            }
            m if m == ipc::keys_order_message() => match KeysOrder::from_wparam(w) {
                Some(KeysOrder::Reload) => {
                    // Los atajos que se pueden cambiar van en cada perfil, y se hacen de nuevo.
                    apply(velora_core::config::Config::load().keyboard);
                }
                Some(KeysOrder::TogglePause) => toggle_pause(),
                Some(KeysOrder::Rest) => return LRESULT(rest(hwnd).pack()),
                Some(KeysOrder::Wake) => wake(hwnd),
                Some(KeysOrder::Stop) => {
                    with(|router, outs| router.reset(outs));
                    turn_off();
                    WINDOW.store(0, Relaxed);
                    let _ = DestroyWindow(hwnd);
                    PostQuitMessage(0);
                }
                None => {}
            },
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_core::config::Config;

    #[test]
    fn games_are_left_alone() {
        let settings = Config::default().keyboard;
        assert!(is_excluded(&settings, "VALORANT-Win64-Shipping.exe", ""));
        assert!(is_excluded(&settings, "", "League of Legends (TM) Client"));
        assert!(!is_excluded(&settings, "Code.exe", "notas"));
    }

    #[test]
    fn programs_are_known_by_their_name() {
        assert_eq!(["Chrome.exe", "WindowsTerminal.exe", "velora-files.exe", "Code.exe"].map(place), [Place::Browser, Place::Terminal, Place::Files, Place::Other]);
    }
}
