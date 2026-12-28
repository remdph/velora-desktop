//! Motor de remapeo puro, traído de MagicKey: recibe eventos físicos del teclado y decide qué
//! eventos sintéticos hay que emitir. No toca la API de Windows, así que se
//! puede probar con tests unitarios.
//!
//! Idea central: llevamos dos estados de modificadores:
//!   * `phys`: qué modificadores físicos del Magic Keyboard están pulsados.
//!   * `out`:  qué modificadores le hemos dicho a Windows que están pulsados.
//!
//! Cuando llega una tecla normal, calculamos qué modificadores necesita la
//! salida y sincronizamos `out` antes de emitirla.

pub type Vk = u16;

#[allow(dead_code)]
pub mod vk {
    pub const BACK: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const RETURN: u16 = 0x0D;
    pub const CAPITAL: u16 = 0x14;
    pub const ESCAPE: u16 = 0x1B;
    pub const SPACE: u16 = 0x20;
    pub const PRIOR: u16 = 0x21;
    pub const NEXT: u16 = 0x22;
    pub const END: u16 = 0x23;
    pub const HOME: u16 = 0x24;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const SNAPSHOT: u16 = 0x2C;
    pub const INSERT: u16 = 0x2D;
    pub const DELETE: u16 = 0x2E;
    pub const LWIN: u16 = 0x5B;
    pub const RWIN: u16 = 0x5C;
    /// La del menú contextual.
    pub const APPS: u16 = 0x5D;
    pub const F1: u16 = 0x70;
    pub const F2: u16 = 0x71;
    pub const F3: u16 = 0x72;
    pub const F4: u16 = 0x73;
    pub const F5: u16 = 0x74;
    pub const F6: u16 = 0x75;
    pub const F7: u16 = 0x76;
    pub const F8: u16 = 0x77;
    pub const F9: u16 = 0x78;
    pub const F10: u16 = 0x79;
    pub const F11: u16 = 0x7A;
    pub const F12: u16 = 0x7B;
    pub const LSHIFT: u16 = 0xA0;
    pub const RSHIFT: u16 = 0xA1;
    pub const LCONTROL: u16 = 0xA2;
    pub const RCONTROL: u16 = 0xA3;
    pub const LMENU: u16 = 0xA4;
    pub const RMENU: u16 = 0xA5;
    pub const VOLUME_MUTE: u16 = 0xAD;
    pub const VOLUME_DOWN: u16 = 0xAE;
    pub const VOLUME_UP: u16 = 0xAF;
    pub const MEDIA_NEXT: u16 = 0xB0;
    pub const MEDIA_PREV: u16 = 0xB1;
    pub const MEDIA_PLAY_PAUSE: u16 = 0xB3;
    pub const OEM_PERIOD: u16 = 0xBE;
    /// VK sin asignar: se pulsa entre Alt/Win abajo y arriba para que Windows
    /// no abra el menú de la ventana ni el menú Inicio.
    pub const MASK: u16 = 0xE8;
}

// ---- Modificadores de salida (lo que ve Windows) ----
pub const CTRL: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;
pub const ALTGR: u8 = 8;
pub const WIN: u8 = 16;
const OUT_BITS: [(u8, Vk); 5] = [
    (CTRL, vk::LCONTROL),
    (SHIFT, vk::LSHIFT),
    (ALT, vk::LMENU),
    (ALTGR, vk::RMENU),
    (WIN, vk::LWIN),
];

// ---- Modificadores físicos del Magic Keyboard ----
const P_LCTRL: u8 = 1;
const P_RCTRL: u8 = 2;
const P_LSHIFT: u8 = 4;
const P_RSHIFT: u8 = 8;
const P_LOPT: u8 = 16; // Option izquierdo  -> llega como LAlt
const P_ROPT: u8 = 32; // Option derecho    -> llega como RAlt (capa "Fn")
const P_LCMD: u8 = 64; // Cmd izquierdo     -> llega como LWin
const P_RCMD: u8 = 128; // Cmd derecho      -> llega como RWin
const P_CTRL: u8 = P_LCTRL | P_RCTRL;
const P_SHIFT: u8 = P_LSHIFT | P_RSHIFT;
const P_CMD: u8 = P_LCMD | P_RCMD;

pub(crate) fn phys_bit(v: Vk) -> u8 {
    match v {
        vk::LCONTROL => P_LCTRL,
        vk::RCONTROL => P_RCTRL,
        vk::LSHIFT => P_LSHIFT,
        vk::RSHIFT => P_RSHIFT,
        vk::LMENU => P_LOPT,
        vk::RMENU => P_ROPT,
        vk::LWIN => P_LCMD,
        vk::RWIN => P_RCMD,
        _ => 0,
    }
}

/// Modificadores que Windows debe ver mientras solo se mantienen modificadores
/// (sin tecla normal). Cmd se comporta como Ctrl; Option derecho es "perezoso".
fn rest_mods(p: u8) -> u8 {
    let mut m = 0;
    if p & (P_CTRL | P_CMD) != 0 {
        m |= CTRL;
    }
    if p & P_SHIFT != 0 {
        m |= SHIFT;
    }
    if p & P_LOPT != 0 {
        m |= ALT;
    }
    m
}


/// Qué modificadores de salida pueden seguir pulsados mientras se mantengan
/// estos modificadores físicos (p. ej. el Alt de Cmd+Tab sigue mientras Cmd).
fn allowed(p: u8) -> u8 {
    let mut m = 0;
    if p & P_CTRL != 0 {
        m |= CTRL | WIN;
    }
    if p & P_SHIFT != 0 {
        m |= SHIFT;
    }
    if p & P_LOPT != 0 {
        m |= ALT | CTRL | ALTGR;
    }
    if p & P_ROPT != 0 {
        m |= ALTGR;
    }
    if p & P_CMD != 0 {
        m |= CTRL | ALT | WIN;
    }
    m
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    BrightnessUp,
    BrightnessDown,
    Lock,
    Minimize,
    /// Esconde todas las ventanas de la aplicación.
    Hide,
    /// Esconde las de las demás.
    HideOthers,
    /// Cierra todas las ventanas de la aplicación.
    Quit,
    /// Quita de en medio todas las ventanas, o las trae de vuelta.
    ShowDesktop,
    /// Muestra todas las ventanas y los escritorios.
    Overview,
    /// Pone o quita que el Dock se oculte.
    ToggleDock,
    LogOut,
    /// Abre el monitor, para ver qué está atascado y cerrarlo.
    Monitor,
    /// Guarda una imagen de la pantalla, o de la parte que se elija.
    CaptureScreen,
    CaptureArea,
    /// Lo mismo, pero solo al portapapeles.
    CopyScreen,
    CopyArea,
    /// Elige qué grabar en vídeo, o deja de grabar.
    CaptureVideo,
    StopCapture,
    /// Abre el buscador.
    Search,
    /// Lo abre buscando solo archivos.
    FindFiles,
    /// Abre la vista de aplicaciones.
    Apps,
    /// Pasa al siguiente idioma del teclado.
    NextLanguage,
    TogglePause,
    ToggleFkeys,
}

/// Qué programa hay delante. En algunos, un atajo de macOS no es el mismo de Windows cambiando Cmd por Ctrl.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    #[default]
    Other,
    /// Un explorador de archivos, o el escritorio.
    Files,
    Browser,
    /// Donde Ctrl+C interrumpe, y no copia.
    Terminal,
}

/// Qué hace la tecla Bloq Mayús.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Caps {
    #[default]
    Same,
    Control,
    Command,
    Escape,
    Language,
    Nothing,
}

/// Lo que se puede elegir del comportamiento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Atajos de macOS. Si no, Cmd es Win, Option es Alt, y las teclas hacen lo de siempre en Windows.
    pub mac: bool,
    /// Lo que lleva impreso el teclado, si Windows no tiene esa distribución.
    pub print: Print,
    /// La fila superior es multimedia, y no F1-F12.
    pub fkeys_media: bool,
    /// Cmd pulsado y soltado solo abre las aplicaciones.
    pub cmd_alone: bool,
    /// Cmd y Option con flechas y borrar se mueven por el texto como en macOS.
    pub text_keys: bool,
    /// Cmd+Q, Cmd+M y Cmd+H.
    pub window_keys: bool,
    /// Cmd+Mayús+3, 4 y 5.
    pub capture_keys: bool,
    /// Ctrl con flechas cambia de escritorio.
    pub desktop_keys: bool,
    /// Ctrl con A, E, K, D… se mueve por el texto y lo borra.
    pub control_keys: bool,
    /// Option derecho hace de Fn y de AltGr. Si no, es como el izquierdo.
    pub fn_layer: bool,
    /// Option escribe los símbolos y acentos de macOS.
    pub symbols: bool,
    /// Los teclados ISO de Apple mandan cambiadas la tecla sobre Tab y la de la izquierda de la Z.
    pub iso_swap: bool,
    pub caps: Caps,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mac: true,
            print: Print::Same,
            fkeys_media: true,
            cmd_alone: true,
            text_keys: true,
            window_keys: true,
            capture_keys: true,
            desktop_keys: true,
            control_keys: true,
            fn_layer: true,
            symbols: false,
            iso_swap: false,
            caps: Caps::Same,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// `scan == 0` => calcular a partir del VK.
    Key { vk: Vk, down: bool, scan: u16, ext: bool },
    /// Un carácter, tenga o no tecla en la distribución actual.
    Char(char),
    Action(Action),
}

impl Out {
    pub(crate) fn key(vk: Vk, down: bool) -> Out {
        Out::Key { vk, down, scan: 0, ext: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Mod,
    /// La tecla física pasó tal cual a Windows.
    PassKey,
    /// Emitimos `vk` abajo; al soltar hay que emitir `vk` arriba.
    Key { vk: Vk, mods: u8, scan: u16, ext: bool },
    /// Secuencia/acción ya ejecutada; la repetición se ignora.
    Consumed,
    /// Acción o carácter que se repite al mantener la tecla.
    Again,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    None,
    /// Se dejó pasar sin tocar (pausado / app excluida).
    Pass,
    Engine(Held),
}

enum Res {
    Pass,
    Chord(u8, Vk),
    Seq(&'static [(u8, Vk)]),
    Action(Action, bool),
    Char(char),
    /// Un acento que espera a la letra siguiente.
    Dead(char),
    /// Tecla que Windows recibe como otra: VK y código de escaneo.
    Other(Vk, u16),
}

/// Tiempo máximo (ms) para que soltar Cmd solo abra el menú Inicio.
const CMD_TAP_MS: u32 = 600;

pub struct Engine {
    pub paused: bool,
    pub excluded: bool,
    pub options: Options,
    /// VK de la tecla sobre Tab y de la de la izquierda de la Z, en la distribución actual.
    pub iso_keys: (Vk, Vk),
    pub place: Place,
    /// Teclas que escriben algo con AltGr en la distribución actual: solas y con Mayús.
    pub altgr: [[bool; 256]; 2],
    dead: Option<char>,
    /// Código de escaneo de la tecla en curso.
    scan: u16,
    raw: u8,
    phys: u8,
    out: u8,
    cmd_tap: Option<u32>,
    mask_pending: bool,
    route: [Route; 256],
    /// Nos tragamos el Ctrl falso de AltGr al pulsarlo: hay que tragarse su soltar.
    fake_ctrl: bool,
    /// Última tecla pulsada (o autorrepetida) y su hora: Windows solo
    /// autorrepite la última tecla, así que si deja de repetirse es que se soltó.
    last_dn: Option<(Vk, u32)>,
    /// Teclas que ya hemos visto autorrepetirse en esta sesión.
    repeats: [bool; 256],
}

impl Engine {
    pub fn new(options: Options) -> Self {
        Engine {
            paused: false,
            excluded: false,
            options,
            iso_keys: (0xC0, 0xE2),
            place: Place::Other,
            altgr: [[false; 256]; 2],
            dead: None,
            scan: 0,
            raw: 0,
            phys: 0,
            out: 0,
            cmd_tap: None,
            mask_pending: false,
            route: [Route::None; 256],
            fake_ctrl: false,
            last_dn: None,
            repeats: [false; 256],
        }
    }

    /// Los modificadores físicos, con el Option derecho igual que el izquierdo si no hace de Fn.
    fn seen(&self, p: u8) -> u8 {
        if self.options.fn_layer || p & P_ROPT == 0 { p } else { p & !P_ROPT | P_LOPT }
    }

    /// Los modificadores físicos tal como los debe ver Windows, sin tecla normal.
    fn rest(&self, p: u8) -> u8 {
        let p = self.seen(p);
        if self.options.mac {
            return rest_mods(p);
        }
        rest_mods(p & !P_CMD) | if p & P_CMD != 0 { WIN } else { 0 }
    }

    fn allowed(&self, p: u8) -> u8 {
        let p = self.seen(p);
        if self.options.mac {
            return allowed(p);
        }
        self.rest(p) | if p & P_ROPT != 0 { ALTGR } else { 0 }
    }

    /// Modificadores para una tecla normal sin regla especial.
    fn key_mods(&self) -> u8 {
        let p = self.seen(self.phys);
        // Option derecho + letra = AltGr (á, é, ñ... en US-International)
        self.rest(p) | if p & P_ROPT != 0 { ALTGR } else { 0 }
    }

    pub fn set_paused(&mut self, v: bool, out: &mut Vec<Out>) {
        let was = self.active();
        self.paused = v;
        if was && !self.active() {
            self.reset(out);
        }
    }

    pub fn set_excluded(&mut self, v: bool, out: &mut Vec<Out>) {
        let was = self.active();
        self.excluded = v;
        if was && !self.active() {
            self.reset(out);
        }
    }

    /// Suelta todo lo que hayamos inyectado y olvida el estado. Se usa al
    /// pausar, al entrar en una app excluida y al salir: nunca dejamos un
    /// modificador inyectado "colgado" en un juego.
    pub fn reset(&mut self, out: &mut Vec<Out>) {
        for r in self.route.iter_mut() {
            if let Route::Engine(h) = *r {
                if let Held::Key { vk, scan, ext, .. } = h {
                    out.push(Out::Key { vk, down: false, scan, ext });
                }
                *r = Route::None;
            }
        }
        self.sync(0, out);
        self.phys = 0;
        self.cmd_tap = None;
        self.last_dn = None;
        self.dead = None;
    }

    /// Red de seguridad contra "soltar" perdidos (p. ej. un juego que se traga
    /// el evento al coger el foco). Si la última tecla pulsada sigue pulsada
    /// para nosotros pero hace `threshold` ms que no se autorrepite, es que se
    /// soltó: simulamos el soltar. Solo para teclas que ya vimos repetirse.
    pub fn check_stale(&mut self, now: u32, threshold: u32, out: &mut Vec<Out>) -> Option<Vk> {
        let (k, t) = self.last_dn?;
        if now.wrapping_sub(t) <= threshold {
            return None;
        }
        self.last_dn = None;
        if self.repeats[k as usize] && matches!(self.route[k as usize], Route::Engine(_)) {
            self.handle(k, 0, false, false, now, out);
            return Some(k);
        }
        None
    }

    pub fn active(&self) -> bool {
        !self.paused && !self.excluded
    }

    /// ¿Hay algún Cmd pulsado (enrutado por el motor)? Se usa para instalar el
    /// hook de ratón solo cuando hace falta.
    pub fn cmd_held(&self) -> bool {
        self.phys & P_CMD != 0
    }

    /// ¿Hay algún modificador del teclado Mac pulsado?
    pub fn mods_held(&self) -> bool {
        self.phys != 0
    }

    /// Un clic o la rueda del ratón cancelan "Cmd solo = Inicio".
    pub fn mouse_activity(&mut self) {
        self.cmd_tap = None;
    }

    /// Una tecla de otro teclado también cancela "Cmd solo = Inicio".
    pub fn foreign_activity(&mut self) {
        self.cmd_tap = None;
    }

    /// Un modificador que ya pasó tal cual a Windows (había que dejarlo pasar
    /// para saber de qué teclado venía) y que resulta ser del Mac: el motor se
    /// hace cargo. Si Windows ya lo tiene como lo queremos (Ctrl, Shift izq.,
    /// Option = Alt) no se inyecta nada; si no (Cmd, Option derecho...), se
    /// suelta y se pulsa lo que toca. `fake_ctrl`: también pasó el Ctrl falso
    /// que Windows añade al Option derecho (AltGr). `passed`: la tecla que Windows recibió, que en un teclado de
    /// PC no es la que `v` representa (su Alt hace de Cmd).
    pub fn adopt_mod(&mut self, passed: Vk, v: Vk, time: u32, fake_ctrl: bool, out: &mut Vec<Out>) {
        let v = v & 0xFF;
        let b = phys_bit(v);
        if b == 0 || !self.active() {
            return;
        }
        self.raw |= b;
        let before = self.phys;
        self.phys |= b;
        self.route[v as usize] = Route::Engine(Held::Mod);
        self.cmd_tap = if b & P_CMD != 0 && before == 0 { Some(time) } else { None };
        // Pasa a ser "la última tecla" (sus repeticiones llegan al motor), salvo
        // que el motor ya haya visto una tecla posterior.
        if self.last_dn.is_none_or(|(_, t)| time.wrapping_sub(t) as i32 >= 0) {
            self.last_dn = Some((v, time));
        }
        let target = self.out | self.rest(b);
        let same = OUT_BITS.iter().find(|&&(bit, k)| k == passed && target & bit != 0);
        if let Some(&(bit, _)) = same {
            if self.out & bit == 0 {
                self.out |= bit;
                if bit & (ALT | WIN | ALTGR) != 0 {
                    self.mask_pending = true;
                }
            }
        } else {
            if matches!(passed, vk::LWIN | vk::RWIN | vk::LMENU | vk::RMENU) {
                // Que soltar el Win/Alt que pasó no abra Inicio ni el menú.
                out.push(Out::key(vk::MASK, true));
                out.push(Out::key(vk::MASK, false));
            }
            out.push(Out::key(passed, false));
            if fake_ctrl && self.out & CTRL == 0 {
                out.push(Out::key(vk::LCONTROL, false));
            }
        }
        self.sync(target, out);
    }

    /// Procesa un evento físico. Devuelve `true` si hay que tragarse el evento
    /// original. Los eventos a inyectar se añaden a `out`.
    pub fn handle(
        &mut self,
        v: Vk,
        scan: u32,
        ext: bool,
        down: bool,
        time: u32,
        out: &mut Vec<Out>,
    ) -> bool {
        let v = match (v & 0xFF, self.options.caps) {
            (vk::CAPITAL, Caps::Control) if self.active() || self.route[vk::LCONTROL as usize] != Route::None => vk::LCONTROL,
            (vk::CAPITAL, Caps::Command) if self.active() || self.route[vk::RWIN as usize] != Route::None => vk::RWIN,
            (v, _) => v,
        };
        self.scan = scan as u16;
        // Ctrl falso que Windows genera junto a AltGr (Option derecho).
        // Lo tiramos: si hace falta AltGr lo inyectamos nosotros. Su "soltar"
        // solo se traga si nos tragamos su "pulsar".
        if v == vk::LCONTROL && scan & 0x200 != 0 {
            if down {
                self.fake_ctrl = self.active();
                return self.fake_ctrl;
            }
            return std::mem::take(&mut self.fake_ctrl);
        }

        let b = phys_bit(v);
        // Windows solo autorrepite la última tecla pulsada: si esta no era la
        // última, una nueva pulsación no puede ser una repetición.
        let was_last = matches!(self.last_dn, Some((k, _)) if k == v);
        if down {
            self.raw |= b;
            if self.route[v as usize] != Route::None {
                self.repeats[v as usize] = true;
            }
            self.last_dn = Some((v, time));
        } else {
            self.raw &= !b;
            if was_last {
                self.last_dn = None;
            }
        }

        // "Pulsar" de una tecla que creíamos ya pulsada y que no es una
        // autorrepetición: su "soltar" se perdió (pasa p. ej. con el Tab de
        // Cmd+Tab cuando el selector cambia de ventana). Cerramos la pulsación
        // vieja sin efectos (ni Inicio ni nada) y tratamos esta como nueva.
        if down && !was_last {
            match self.route[v as usize] {
                Route::Engine(h) => {
                    self.cmd_tap = None;
                    self.up(v, b, h, time, out);
                    self.route[v as usize] = Route::None;
                }
                Route::Pass => self.route[v as usize] = Route::None,
                Route::None => {}
            }
        }

        // Atajos de control, funcionan incluso en pausa:
        //   Ctrl+Option+Cmd+P = pausar, Ctrl+Option+Cmd+F = modo de la fila F.
        if down
            && self.route[v as usize] == Route::None
            && self.raw & P_CTRL != 0
            && self.raw & (P_LOPT | P_ROPT) != 0
            && self.raw & P_CMD != 0
            && (v == b'P' as Vk || v == b'F' as Vk)
        {
            self.route[v as usize] = Route::Engine(Held::Consumed);
            out.push(Out::Action(if v == b'P' as Vk {
                Action::TogglePause
            } else {
                Action::ToggleFkeys
            }));
            return true;
        }

        let route = self.route[v as usize];
        // Cualquier tecla normal (también una repetición) cancela "Cmd solo = Inicio".
        if down && (b == 0 || (route == Route::None && !self.active())) {
            self.cmd_tap = None;
        }
        if !down {
            self.route[v as usize] = Route::None;
            return match route {
                Route::Pass | Route::None => false,
                Route::Engine(h) => self.up(v, b, h, time, out),
            };
        }

        match route {
            Route::Pass => false,
            Route::Engine(h) => self.repeat(v, h, out),
            Route::None => {
                if !self.active() {
                    self.route[v as usize] = Route::Pass;
                    return false;
                }
                if b != 0 {
                    self.mod_down(v, b, time, out)
                } else {
                    self.key_down(v, scan as u16, ext, out)
                }
            }
        }
    }

    fn sync(&mut self, target: u8, out: &mut Vec<Out>) {
        let rm = self.out & !target;
        let add = target & !self.out;
        if rm & (ALT | WIN | ALTGR) != 0 && self.mask_pending {
            // Con los atajos de Windows, Win solo abre Inicio y Alt solo va al menú, como siempre.
            if self.options.mac {
                out.push(Out::key(vk::MASK, true));
                out.push(Out::key(vk::MASK, false));
            }
            self.mask_pending = false;
        }
        for (bit, k) in OUT_BITS {
            if rm & bit != 0 {
                out.push(Out::key(k, false));
            }
        }
        for (bit, k) in OUT_BITS {
            if add & bit != 0 {
                out.push(Out::key(k, true));
                if bit & (ALT | WIN | ALTGR) != 0 {
                    self.mask_pending = true;
                }
            }
        }
        self.out = target;
    }

    fn mod_down(&mut self, v: Vk, b: u8, time: u32, out: &mut Vec<Out>) -> bool {
        let before = self.phys;
        self.phys |= b;
        self.route[v as usize] = Route::Engine(Held::Mod);
        self.cmd_tap = if b & P_CMD != 0 && before == 0 { Some(time) } else { None };
        let target = self.out | self.rest(b);
        self.sync(target, out);
        true
    }

    fn up(&mut self, v: Vk, b: u8, h: Held, time: u32, out: &mut Vec<Out>) -> bool {
        match h {
            Held::Mod => {
                self.phys &= !b;
                if self.options.mac && b & P_CMD != 0 && self.phys == 0
                    && let Some(t0) = self.cmd_tap.take()
                        && self.options.cmd_alone && time.wrapping_sub(t0) <= CMD_TAP_MS {
                            // Cmd pulsado y soltado solo => menú Inicio.
                            self.sync(0, out);
                            out.push(Out::key(vk::LWIN, true));
                            out.push(Out::key(vk::LWIN, false));
                            return true;
                        }
                let target = self.out & self.allowed(self.phys);
                // Se suelta Cmd con el Tab de Cmd+Tab aún pulsado: soltamos ya
                // el Tab inyectado. Así Windows no se queda con un Tab pegado si
                // su "soltar" se pierde al cambiar de ventana, y su
                // autorrepetición no vuelve a abrir el selector.
                if target & ALT == 0
                    && let Route::Engine(Held::Key { vk: vk::TAB, mods, scan, ext }) = self.route[vk::TAB as usize]
                        && mods & ALT != 0 {
                            out.push(Out::Key { vk: vk::TAB, down: false, scan, ext });
                            self.route[vk::TAB as usize] = Route::Engine(Held::Consumed);
                        }
                self.sync(target, out);
                true
            }
            Held::PassKey => false,
            Held::Key { vk: k, scan, ext, .. } => {
                let _ = v;
                out.push(Out::Key { vk: k, down: false, scan, ext });
                true
            }
            Held::Consumed | Held::Again => true,
        }
    }

    fn repeat(&mut self, v: Vk, h: Held, out: &mut Vec<Out>) -> bool {
        match h {
            Held::Mod => true,
            Held::PassKey => false,
            Held::Key { vk: k, mods, scan, ext } => {
                self.sync(mods, out);
                out.push(Out::Key { vk: k, down: true, scan, ext });
                true
            }
            Held::Consumed => true,
            Held::Again => {
                match self.map(v) {
                    Res::Action(a, _) => out.push(Out::Action(a)),
                    Res::Char(c) => out.push(Out::Char(c)),
                    _ => {}
                }
                true
            }
        }
    }

    fn key_down(&mut self, v: Vk, scan: u16, ext: bool, out: &mut Vec<Out>) -> bool {
        self.cmd_tap = None;
        // La letra que esperaba un acento.
        if let Some(accent) = self.dead.take()
            && self.phys & !P_SHIFT == 0
        {
            let shift = self.phys & P_SHIFT != 0;
            if let Some(c) = compose(accent, v, shift) {
                self.sync(0, out);
                out.push(Out::Char(c));
                self.route[v as usize] = Route::Engine(Held::Consumed);
                return true;
            }
            out.push(Out::Char(accent));
        }
        let held;
        let swallow = match self.map(v) {
            Res::Pass => {
                let req = self.key_mods();
                if req == self.out {
                    held = Held::PassKey;
                    false
                } else {
                    self.sync(req, out);
                    out.push(Out::Key { vk: v, down: true, scan, ext });
                    held = Held::Key { vk: v, mods: req, scan, ext };
                    true
                }
            }
            Res::Chord(mods, k) if k == v && mods == self.out => {
                held = Held::PassKey;
                false
            }
            Res::Chord(mods, k) => {
                self.sync(mods, out);
                out.push(Out::key(k, true));
                held = Held::Key { vk: k, mods, scan: 0, ext: false };
                true
            }
            Res::Seq(list) => {
                for &(mods, k) in list {
                    self.sync(mods, out);
                    out.push(Out::key(k, true));
                    out.push(Out::key(k, false));
                    self.mask_pending = false;
                }
                let rest = self.rest(self.phys);
                self.sync(rest, out);
                held = Held::Consumed;
                true
            }
            Res::Char(c) => {
                // Nada pulsado: con Alt o Mayús abajo, Windows lo tomaría por un atajo.
                self.sync(0, out);
                out.push(Out::Char(c));
                held = Held::Again;
                true
            }
            Res::Dead(c) => {
                self.sync(0, out);
                self.dead = Some(c);
                held = Held::Consumed;
                true
            }
            Res::Other(k, code) => {
                let req = self.key_mods();
                self.sync(req, out);
                out.push(Out::Key { vk: k, down: true, scan: code, ext: false });
                held = Held::Key { vk: k, mods: req, scan: code, ext: false };
                true
            }
            Res::Action(a, repeat) => {
                out.push(Out::Action(a));
                held = if repeat { Held::Again } else { Held::Consumed };
                true
            }
        };
        self.mask_pending = false;
        self.route[v as usize] = Route::Engine(held);
        swallow
    }

    /// Código de escaneo que le toca a la tecla en curso por su sitio en el teclado.
    fn place(&self) -> u16 {
        match (self.options.iso_swap, self.scan) {
            (true, 0x29) => 0x56,
            (true, 0x56) => 0x29,
            (_, scan) => scan,
        }
    }

    /// Cmd con una tecla, en los programas donde no basta con cambiarla por Ctrl.
    fn cmd_here(&self, v: Vk, scan: u16, shift: bool) -> Option<Res> {
        /// Las teclas de los corchetes en un teclado de Estados Unidos.
        const BRACKETS: [u16; 2] = [0x1A, 0x1B];
        let tabs = matches!(self.place, Place::Files | Place::Browser);
        Some(match (self.place, v) {
            _ if tabs && scan == BRACKETS[0] => if shift { Res::Chord(CTRL | SHIFT, vk::TAB) } else { Res::Chord(ALT, vk::LEFT) },
            _ if tabs && scan == BRACKETS[1] => if shift { Res::Chord(CTRL, vk::TAB) } else { Res::Chord(ALT, vk::RIGHT) },
            // Como en el Finder.
            (Place::Files, vk::BACK) if !shift => Res::Chord(0, vk::DELETE),
            (Place::Files, vk::UP) if !shift => Res::Chord(ALT, vk::UP),
            (Place::Files, vk::DOWN) if !shift => Res::Chord(0, vk::RETURN),
            (Place::Files, 0x4F /* O */) if !shift => Res::Chord(0, vk::RETURN),
            (Place::Files, 0x49 /* I */) if !shift => Res::Chord(ALT, vk::RETURN),
            (Place::Files, 0x47 /* G */) if shift => Res::Chord(CTRL, b'L' as Vk),
            (Place::Browser, 0x59 /* Y */) if !shift => Res::Chord(CTRL, b'H' as Vk),
            (Place::Browser, vk::BACK) if shift => Res::Chord(CTRL | SHIFT, vk::DELETE),
            (Place::Terminal, 0x43 /* C */) if !shift => Res::Chord(CTRL, vk::INSERT),
            (Place::Terminal, 0x56 /* V */) if !shift => Res::Chord(SHIFT, vk::INSERT),
            (Place::Terminal, 0x4B /* K */) if !shift => Res::Chord(CTRL, b'L' as Vk),
            // Q, H y M hacen lo de siempre. Las demás son atajos de la terminal: Ctrl solo es del intérprete, y
            // Cmd+D no puede cerrarlo.
            (Place::Terminal, 0x51 | 0x48 | 0x4D) => return None,
            (Place::Terminal, 0x41..=0x5A) if !shift => Res::Chord(CTRL | SHIFT, v),
            _ => return None,
        })
    }

    fn map(&self, v: Vk) -> Res {
        let p = self.seen(self.phys);
        let o = self.options;
        let cmd = p & P_CMD != 0;
        let ctrl = p & P_CTRL != 0;
        let lopt = p & P_LOPT != 0;
        let ropt = p & P_ROPT != 0;
        let shift = p & P_SHIFT != 0;
        let sh = if shift { SHIFT } else { 0 };
        let rest = self.rest(p);
        let scan = self.place();

        match (v, o.caps) {
            (vk::CAPITAL, Caps::Escape) => return Res::Chord(rest, vk::ESCAPE),
            (vk::CAPITAL, Caps::Language) => return Res::Action(Action::NextLanguage, false),
            (vk::CAPITAL, Caps::Nothing) => return Res::Seq(&[]),
            _ => {}
        }

        // ---- Fila superior ----
        if o.mac && cmd && v == vk::F3 {
            return Res::Action(Action::ShowDesktop, false);
        }
        if (vk::F1..=vk::F12).contains(&v) {
            // Option derecho invierte el modo (hace de "Fn").
            if o.fkeys_media == ropt {
                return Res::Chord(rest, v);
            }
            return match v {
                vk::F1 => Res::Action(Action::BrightnessDown, true),
                vk::F2 => Res::Action(Action::BrightnessUp, true),
                vk::F3 => Res::Action(Action::Apps, false),
                vk::F4 => Res::Action(Action::Search, false),
                vk::F5 => Res::Seq(&[(WIN, b'H' as Vk)]), // Dictado
                vk::F6 => Res::Seq(&[(WIN, b'N' as Vk)]), // No molestar -> notificaciones
                vk::F7 => Res::Chord(rest, vk::MEDIA_PREV),
                vk::F8 => Res::Chord(rest, vk::MEDIA_PLAY_PAUSE),
                vk::F9 => Res::Chord(rest, vk::MEDIA_NEXT),
                vk::F10 => Res::Chord(rest, vk::VOLUME_MUTE),
                vk::F11 => Res::Chord(rest, vk::VOLUME_DOWN),
                _ => Res::Chord(rest, vk::VOLUME_UP),
            };
        }

        // ---- Capa "Fn" con Option derecho ----
        if ropt {
            match v {
                vk::BACK => return Res::Chord(rest, vk::DELETE),
                vk::UP => return Res::Chord(rest, vk::PRIOR),
                vk::DOWN => return Res::Chord(rest, vk::NEXT),
                vk::LEFT => return Res::Chord(rest, vk::HOME),
                vk::RIGHT => return Res::Chord(rest, vk::END),
                _ => {}
            }
        }

        // ---- Cmd (sin Ctrl ni Option) ----
        if o.mac && cmd && !ctrl && !lopt {
            // La tecla sobre Tab cambia entre las ventanas de la aplicación.
            if scan == 0x29 {
                return Res::Chord(ALT | sh, if o.iso_swap { self.iso_keys.0 } else { v });
            }
            // Los escritorios, antes que lo que cada programa haga con estas teclas.
            if o.desktop_keys {
                match v {
                    vk::LEFT | vk::RIGHT if shift => return Res::Chord(WIN | CTRL, v),
                    0x31..=0x36 if !shift => return Res::Chord(WIN | CTRL, v),
                    _ => {}
                }
            }
            if let Some(res) = self.cmd_here(v, scan, shift) {
                return res;
            }
            match v {
                vk::LEFT | vk::RIGHT | vk::UP | vk::DOWN | vk::BACK if !o.text_keys => {}
                0x51 | 0x4D | 0x48 if !o.window_keys => {}
                0x33..=0x35 if !o.capture_keys => {}
                vk::LEFT => return Res::Chord(sh, vk::HOME),
                vk::RIGHT => return Res::Chord(sh, vk::END),
                vk::UP => return Res::Chord(CTRL | sh, vk::HOME),
                vk::DOWN => return Res::Chord(CTRL | sh, vk::END),
                vk::BACK if !shift => {
                    return Res::Seq(&[(SHIFT, vk::HOME), (0, vk::BACK)])
                }
                vk::TAB => return Res::Chord(ALT | sh, vk::TAB),
                0x51 /* Q */ => return Res::Action(if shift { Action::LogOut } else { Action::Quit }, false),
                vk::SPACE if !shift => return Res::Action(Action::Search, false),
                0x4D /* M */ if !shift => return Res::Action(Action::Minimize, false),
                0x48 /* H */ if !shift => return Res::Action(Action::Hide, false),
                0x5A /* Z */ if shift => return Res::Chord(CTRL, b'Y' as Vk),
                0x33 /* 3 */ if shift => return Res::Action(Action::CaptureScreen, false),
                0x34 /* 4 */ if shift => return Res::Action(Action::CaptureArea, false),
                0x35 /* 5 */ if shift => return Res::Action(Action::CaptureVideo, false),
                _ if shift && scan == 0x35 => return Res::Chord(0, vk::F1), // Cmd+? = ayuda
                _ => {}
            }
        }

        // ---- Cmd + Option ----
        if o.mac && cmd && lopt && !ctrl {
            match v {
                vk::ESCAPE => return Res::Action(Action::Monitor, false), // Forzar salida
                // Herramientas de desarrollo (Cmd+Option+I/J/C). Evita Ctrl+Alt = AltGr.
                0x49 | 0x4A | 0x43 => return Res::Chord(CTRL | SHIFT, v),
                0x55 /* U */ => return Res::Chord(CTRL, v), // Código fuente
                0x46 /* F */ => return Res::Chord(CTRL, b'H' as Vk), // Reemplazar
                0x56 /* V */ => return Res::Chord(CTRL | SHIFT, v), // Pegar sin formato
                0x48 /* H */ if o.window_keys => return Res::Action(Action::HideOthers, false),
                0x4D /* M */ if o.window_keys => return Res::Action(Action::Hide, false),
                0x57 /* W */ if o.window_keys => return Res::Action(Action::Quit, false),
                0x44 /* D */ => return Res::Action(Action::ToggleDock, false),
                vk::SPACE => return Res::Action(Action::FindFiles, false),
                // La pestaña anterior y la siguiente.
                vk::LEFT if self.place == Place::Files => return Res::Chord(CTRL | SHIFT, vk::TAB),
                vk::RIGHT if self.place == Place::Files => return Res::Chord(CTRL, vk::TAB),
                vk::LEFT => return Res::Chord(CTRL, vk::PRIOR),
                vk::RIGHT => return Res::Chord(CTRL, vk::NEXT),
                _ => {}
            }
        }

        // ---- Cmd + Ctrl ----
        if o.mac && cmd && ctrl && !lopt {
            match v {
                0x51 /* Q */ => return Res::Action(Action::Lock, false),
                0x46 /* F */ => return Res::Seq(&[(0, vk::F11)]),
                vk::SPACE => return Res::Seq(&[(WIN, vk::OEM_PERIOD)]), // Emojis
                0x33 if shift && o.capture_keys => return Res::Action(Action::CopyScreen, false),
                0x34 if shift && o.capture_keys => return Res::Action(Action::CopyArea, false),
                0x35 if shift && o.capture_keys => return Res::Action(Action::CaptureVideo, false),
                vk::ESCAPE if o.capture_keys => return Res::Action(Action::StopCapture, false),
                _ => {}
            }
        }

        // ---- Lo que lleva impreso un teclado de Apple ----
        // Con los atajos de Windows, Option izquierdo es Alt y solo escribe el derecho.
        if !cmd && !ctrl && (o.mac || !lopt)
            && let Some(c) = o.print.char(scan, shift, lopt || ropt) {
                return Res::Char(c);
            }

        // ---- Option (sin Cmd ni Ctrl): saltar palabras ----
        if o.mac && lopt && !cmd && !ctrl && o.symbols {
            match symbol(v, shift, scan) {
                Some((c, true)) => return Res::Dead(c),
                Some((c, false)) => return Res::Char(c),
                None => {}
            }
        }
        if o.mac && lopt && !cmd && !ctrl && o.text_keys {
            match v {
                vk::LEFT | vk::RIGHT | vk::UP | vk::DOWN => return Res::Chord(CTRL | sh, v),
                vk::BACK => return Res::Chord(CTRL, vk::BACK),
                vk::DELETE => return Res::Chord(CTRL, vk::DELETE),
                _ => {}
            }
        }

        // Los demás caracteres de la distribución: @, #, €, ñ… En un Mac salen con Option, no con AltGr.
        if o.mac && lopt && !cmd && !ctrl && self.altgr[shift as usize][v as usize] {
            return Res::Chord(ALTGR | sh, v);
        }

        // ---- Ctrl con letras: moverse por el texto ----
        if o.mac && ctrl && lopt && !cmd && v == vk::SPACE {
            return Res::Action(Action::NextLanguage, false);
        }
        if o.mac && ctrl && !cmd && !lopt && !ropt && o.control_keys && self.place != Place::Terminal {
            match v as u8 {
                b'A' => return Res::Chord(sh, vk::HOME),
                b'E' => return Res::Chord(sh, vk::END),
                b'F' => return Res::Chord(sh, vk::RIGHT),
                b'B' => return Res::Chord(sh, vk::LEFT),
                b'N' => return Res::Chord(sh, vk::DOWN),
                b'P' => return Res::Chord(sh, vk::UP),
                b'D' if !shift => return Res::Chord(0, vk::DELETE),
                b'H' if !shift => return Res::Chord(0, vk::BACK),
                b'K' if !shift => return Res::Seq(&[(SHIFT, vk::END), (0, vk::DELETE)]),
                _ => {}
            }
        }

        // ---- Ctrl + flechas: escritorios virtuales ----
        if o.mac && ctrl && !cmd && !lopt && !shift && o.desktop_keys {
            match v {
                vk::LEFT | vk::RIGHT => return Res::Chord(WIN | CTRL, v),
                vk::UP => return Res::Action(Action::Overview, false),
                _ => {}
            }
        }

        // ---- Teclados ISO de Apple ----
        if o.iso_swap && self.scan == 0x29 {
            return Res::Other(self.iso_keys.1, 0x56);
        }
        if o.iso_swap && self.scan == 0x56 {
            return Res::Other(self.iso_keys.0, 0x29);
        }

        Res::Pass
    }
}

/// Teclados de Apple que llevan impreso algo distinto de los de PC del mismo idioma.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Print {
    /// Igual que la distribución de Windows.
    #[default]
    Same,
    British,
    French,
    German,
    Italian,
    Spanish,
}

impl Print {
    /// Lo que escribe una tecla, si no es lo que Windows cree. Por código de escaneo: sola, con Mayús, con
    /// Option y con las dos. Un espacio es "lo que diga Windows".
    fn table(self) -> &'static [(u16, &'static str)] {
        match self {
            Print::Same => &[],
            Print::British => &[
                (0x29, "§±  "),
                (0x56, "`~  "),
                (0x03, " @€ "),
                (0x04, " £# "),
                (0x28, " \"  "),
                (0x2B, "\\|  "),
            ],
            Print::French => &[
                (0x29, "@#  "),
                (0x06, "  {["),
                (0x07, "§6  "),
                (0x09, "!8  "),
                (0x0C, "  }]"),
                (0x0D, "-_  "),
                (0x12, "  € "),
                (0x1B, "$*€ "),
                (0x26, "   |"),
                (0x2B, "`£  "),
                (0x31, "  ~ "),
                (0x34, "   \\"),
                (0x35, "=+  "),
            ],
            Print::German => &[
                (0x06, "  [ "),
                (0x07, "  ] "),
                (0x08, "  |\\"),
                (0x09, "  { "),
                (0x0A, "  } "),
                (0x12, "  € "),
                (0x26, "  @ "),
                (0x31, "  ~ "),
            ],
            Print::Italian => &[
                (0x12, "  € "),
                (0x1A, "  [{"),
                (0x1B, "  ]}"),
                (0x27, "  @ "),
                (0x28, "  # "),
                (0x31, "  ~ "),
            ],
            Print::Spanish => &[
                (0x02, "  | "),
                (0x03, "  @ "),
                (0x04, "  # "),
                (0x12, "  € "),
                (0x1A, "  [ "),
                (0x1B, "  ] "),
                (0x28, "  { "),
                (0x29, "  \\ "),
                (0x2B, "  } "),
                (0x31, "  ~ "),
            ],
        }
    }

    fn char(self, scan: u16, shift: bool, option: bool) -> Option<char> {
        let (_, chars) = self.table().iter().find(|(s, _)| *s == scan)?;
        chars.chars().nth(shift as usize + 2 * option as usize).filter(|c| *c != ' ')
    }
}

/// Lo que escribe Option con cada tecla en un Mac, y si es un acento que espera a otra letra.
fn symbol(v: Vk, shift: bool, scan: u16) -> Option<(char, bool)> {
    let dead = match v as u8 {
        _ if scan == 0x29 => Some('`'),
        b'E' => Some('´'),
        b'U' => Some('¨'),
        b'I' => Some('ˆ'),
        b'N' => Some('˜'),
        _ => None,
    };
    if let Some(accent) = dead.filter(|_| !shift) {
        return Some((accent, true));
    }
    const KEYS: &str = "ABCDFGHJKLMOPQRSTVWXYZ1234567890";
    const PLAIN: &str = "å∫ç∂ƒ©˙∆˚¬µøπœ®ß†√∑≈¥Ω¡™£¢∞§¶•ªº";
    const SHIFTED: &str = "ÅıÇÎÏ˝ÓÔÒÂ˜Ø∏Œ‰ÍˇÆ„˛Á¸⁄€‹›ﬁﬂ‡°·‚";
    if let Some(i) = KEYS.bytes().position(|k| k as Vk == v) {
        return (if shift { SHIFTED } else { PLAIN }).chars().nth(i).map(|c| (c, false));
    }
    // Las de puntuación, por su sitio en el teclado.
    let (plain, shifted) = match scan {
        0x0C => ('–', '—'),
        0x0D => ('≠', '±'),
        0x1A => ('“', '”'),
        0x1B => ('‘', '’'),
        0x2B => ('«', '»'),
        0x27 => ('…', 'Ú'),
        0x28 => ('æ', 'Æ'),
        0x33 => ('≤', '¯'),
        0x34 => ('≥', '˘'),
        0x35 => ('÷', '¿'),
        _ => return None,
    };
    Some((if shift { shifted } else { plain }, false))
}

/// Una letra con su acento.
fn compose(accent: char, v: Vk, shift: bool) -> Option<char> {
    if v == vk::SPACE {
        return Some(accent);
    }
    let (letters, marked) = match accent {
        '´' => ("AEIOUY", "áéíóúý"),
        '`' => ("AEIOU", "àèìòù"),
        '¨' => ("AEIOUY", "äëïöüÿ"),
        'ˆ' => ("AEIOU", "âêîôû"),
        '˜' => ("ANO", "ãñõ"),
        _ => return None,
    };
    let c = marked.chars().nth(letters.bytes().position(|l| l as Vk == v)?)?;
    if shift { c.to_uppercase().next() } else { Some(c) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Vk = 0x41;
    const E: Vk = 0x45;
    const C: Vk = 0x43;

    struct T {
        e: Engine,
        t: u32,
    }
    impl T {
        fn new() -> Self {
            T { e: Engine::new(Options::default()), t: 1000 }
        }
        /// Devuelve (tragado, salida simplificada como "+VK"/"-VK"/acciones).
        fn ev(&mut self, v: Vk, down: bool) -> (bool, Vec<String>) {
            self.t += 10;
            let mut o = vec![];
            let s = self.e.handle(v, 0, false, down, self.t, &mut o);
            let txt = o
                .iter()
                .map(|x| match x {
                    Out::Key { vk, down, .. } => format!("{}{:02X}", if *down { '+' } else { '-' }, vk),
                    Out::Char(c) => c.to_string(),
                    Out::Action(a) => format!("{:?}", a),
                })
                .collect();
            (s, txt)
        }
        fn d(&mut self, v: Vk) -> (bool, Vec<String>) {
            self.ev(v, true)
        }
        fn u(&mut self, v: Vk) -> (bool, Vec<String>) {
            self.ev(v, false)
        }
    }
    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn plain_typing_passes_through() {
        let mut t = T::new();
        assert_eq!(t.d(A), (false, vec![]));
        assert_eq!(t.u(A), (false, vec![]));
    }

    /// Lo último que recibe Windows, o la acción, al pulsar una tecla con esos modificadores.
    fn chord(place: Place, mods: &[Vk], v: Vk, scan: u32) -> Vec<String> {
        let mut t = T::new();
        t.e.place = place;
        for m in mods {
            t.d(*m);
        }
        let mut o = vec![];
        t.e.handle(v, scan, false, true, t.t + 10, &mut o);
        o.iter()
            .filter_map(|x| match x {
                Out::Key { vk, down: true, .. } => Some(format!("{vk:02X}")),
                Out::Action(a) => Some(format!("{a:?}")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn some_shortcuts_depend_on_the_program() {
        use Place::*;
        let cmd = [vk::LWIN];
        // Cmd+C no puede interrumpir lo que haya en una terminal, y Ctrl+C sí.
        assert_eq!(chord(Terminal, &cmd, C, 0), ["2D"]);
        assert_eq!(chord(Other, &cmd, C, 0), [""; 0]);
        assert_eq!(chord(Terminal, &cmd, b'D' as Vk, 0), ["A0", "44"]);
        assert_eq!(chord(Terminal, &cmd, b'Q' as Vk, 0), ["Quit"]);
        assert_eq!(chord(Terminal, &[vk::LCONTROL], C, 0), [""; 0]);
        // Cmd+borrar: al principio de la línea, o a la papelera.
        assert_eq!(chord(Other, &cmd, vk::BACK, 0), ["A0", "24", "08", "A2"]);
        assert_eq!(chord(Files, &cmd, vk::BACK, 0), ["2E"]);
        assert_eq!(chord(Browser, &cmd, 0xDB, 0x1A), ["A4", "25"]);
        assert_eq!(chord(Browser, &[vk::LWIN, vk::LSHIFT], 0xDD, 0x1B), ["09"]);
        assert_eq!(chord(Other, &cmd, 0xDB, 0x1A), [""; 0]);
    }

    #[test]
    fn the_rest_of_macos_is_there() {
        let (cmd, opt, shift, ctrl) = (vk::LWIN, vk::LMENU, vk::LSHIFT, vk::LCONTROL);
        let on = |mods: &[Vk], v: Vk| chord(Place::Other, mods, v, 0);
        assert_eq!(on(&[cmd], vk::SPACE), ["Search"]);
        assert_eq!(on(&[cmd, opt], vk::SPACE), ["FindFiles"]);
        assert_eq!(on(&[cmd, shift], 0x33), ["CaptureScreen"]);
        assert_eq!(on(&[cmd, shift], 0x34), ["CaptureArea"]);
        assert_eq!(on(&[cmd, shift], 0x35), ["CaptureVideo"]);
        assert_eq!(on(&[cmd, ctrl], vk::ESCAPE), ["StopCapture"]);
        assert_eq!(on(&[cmd, ctrl, shift], 0x34), ["CopyArea"]);
        assert_eq!(on(&[cmd, opt], b'H' as Vk), ["HideOthers"]);
        assert_eq!(on(&[cmd, opt], b'D' as Vk), ["ToggleDock"]);
        assert_eq!(on(&[cmd, shift], b'Q' as Vk), ["LogOut"]);
        assert_eq!(on(&[cmd], vk::F3), ["ShowDesktop"]);
        assert_eq!(on(&[ctrl], b'A' as Vk), ["24"]);
        assert_eq!(on(&[ctrl], b'E' as Vk), ["23"]);
        assert_eq!(on(&[ctrl], b'K' as Vk), ["A0", "23", "2E", "A2"]);
        assert_eq!(chord(Place::Terminal, &[ctrl], b'A' as Vk, 0), [""; 0]);
    }

    #[test]
    fn cmd_with_the_key_above_tab_goes_through_the_windows() {
        let pressed = |iso: bool, v: Vk, scan: u32| {
            let mut e = Engine::new(Options { iso_swap: iso, ..Options::default() });
            e.iso_keys = (0xDF, 0xE2);
            let mut o = vec![];
            e.handle(vk::LWIN, 0, false, true, 1000, &mut o);
            o.clear();
            e.handle(v, scan, false, true, 1010, &mut o);
            o.iter().filter_map(|o| if let Out::Key { vk, down: true, .. } = o { Some(*vk) } else { None }).collect::<Vec<_>>()
        };
        assert_eq!(pressed(false, 0xC0, 0x29), [vk::LMENU, 0xC0]);
        // En los teclados que las mandan cambiadas, también es la de arriba.
        assert_eq!(pressed(true, 0xE2, 0x56), [vk::LMENU, 0xDF]);
    }

    #[test]
    fn option_types_what_altgr_does_in_the_layout() {
        let mut t = T::new();
        t.e.altgr[0][E as usize] = true;
        t.d(vk::LMENU);
        assert_eq!(t.d(E), (true, s(&["+E8", "-E8", "-A4", "+A5", "+45"])));
        t.u(E);
        assert_eq!(t.u(vk::LMENU), (true, s(&["-A5"])));
        // Sin nada que escribir, sigue siendo Alt.
        t.d(vk::LMENU);
        assert_eq!(t.d(A), (false, vec![]));
    }

    #[test]
    fn apple_keyboards_type_what_they_have_printed() {
        let typed = |print, mac, mods: &[Vk], scan: u32| {
            let mut e = Engine::new(Options { print, mac, ..Options::default() });
            let mut o = vec![];
            for (i, m) in mods.iter().enumerate() {
                e.handle(*m, 0, false, true, 1000 + i as u32, &mut o);
            }
            o.clear();
            e.handle(0x32, scan, false, true, 1100, &mut o);
            o.iter().find_map(|o| if let Out::Char(c) = o { Some(*c) } else { None })
        };
        use Print::*;
        assert_eq!(typed(British, true, &[vk::LSHIFT], 0x03), Some('@'));
        assert_eq!(typed(British, false, &[vk::RSHIFT], 0x28), Some('"'));
        assert_eq!(typed(British, true, &[vk::LMENU], 0x04), Some('#'));
        assert_eq!(typed(British, true, &[], 0x03), None);
        // Con los atajos de Windows, el Option izquierdo es Alt.
        assert_eq!(typed(Spanish, false, &[vk::LMENU], 0x03), None);
        assert_eq!(typed(Spanish, false, &[vk::RMENU], 0x03), Some('@'));
        assert_eq!(typed(French, true, &[vk::LMENU, vk::LSHIFT], 0x06), Some('['));
        // Los atajos no escriben.
        assert_eq!(typed(British, true, &[vk::LWIN, vk::LSHIFT], 0x03), None);
        assert_eq!(typed(Same, true, &[vk::LSHIFT], 0x03), None);
        for print in [British, French, German, Italian, Spanish] {
            assert!(print.table().iter().all(|(_, chars)| chars.chars().count() == 4), "{print:?}");
        }
    }

    #[test]
    fn cmd_c_is_ctrl_c() {
        let mut t = T::new();
        assert_eq!(t.d(vk::LWIN), (true, s(&["+A2"])));
        // Ctrl ya está abajo: la C pasa tal cual (evento físico, sin inyectar).
        assert_eq!(t.d(C), (false, vec![]));
        assert_eq!(t.u(C), (false, vec![]));
        assert_eq!(t.u(vk::LWIN), (true, s(&["-A2"])));
    }

    #[test]
    fn cmd_tap_opens_start() {
        let mut t = T::new();
        t.d(vk::LWIN);
        assert_eq!(t.u(vk::LWIN), (true, s(&["-A2", "+5B", "-5B"])));
    }

    #[test]
    fn cmd_long_hold_does_not_open_start() {
        let mut t = T::new();
        t.d(vk::LWIN);
        t.t += 2000;
        assert_eq!(t.u(vk::LWIN), (true, s(&["-A2"])));
    }

    #[test]
    fn cmd_click_does_not_open_start() {
        let mut t = T::new();
        t.d(vk::LWIN);
        t.e.mouse_activity();
        assert_eq!(t.u(vk::LWIN), (true, s(&["-A2"])));
    }

    #[test]
    fn cmd_tab_holds_alt_until_cmd_released() {
        let mut t = T::new();
        t.d(vk::LWIN); // +Ctrl
        assert_eq!(t.d(vk::TAB), (true, s(&["-A2", "+A4", "+09"])));
        assert_eq!(t.u(vk::TAB), (true, s(&["-09"])));
        // Shift+Tab hacia atrás sin soltar Cmd
        assert_eq!(t.d(vk::LSHIFT), (true, s(&["+A0"])));
        // Alt+Shift ya están abajo: el Tab físico pasa tal cual
        assert_eq!(t.d(vk::TAB), (false, vec![]));
        assert_eq!(t.u(vk::TAB), (false, vec![]));
        // Soltar Shift no cierra el selector (Alt sigue)
        assert_eq!(t.u(vk::LSHIFT), (true, s(&["-A0"])));
        assert_eq!(t.u(vk::LWIN), (true, s(&["-A4"])));
    }

    #[test]
    fn releasing_cmd_before_tab_releases_injected_tab() {
        let mut t = T::new();
        t.d(vk::LWIN);
        t.d(vk::TAB);
        assert_eq!(t.u(vk::LWIN), (true, s(&["-09", "-A4"])));
        // La autorrepetición del Tab ya no reabre el selector
        assert_eq!(t.d(vk::TAB), (true, vec![]));
        assert_eq!(t.u(vk::TAB), (true, vec![]));
    }

    /// El caso real del log: se pierde el "soltar" del Tab de Cmd+Tab; el
    /// siguiente Cmd+Tab se tomaba como repetición y, al soltar Cmd rápido,
    /// abría el menú Inicio.
    #[test]
    fn lost_tab_up_then_quick_cmd_tab_switches_instead_of_start() {
        let mut t = T::new();
        t.d(vk::LWIN);
        t.d(vk::TAB);
        t.u(vk::LWIN);
        // (el soltar del Tab nunca llega)
        t.d(vk::BACK);
        t.u(vk::BACK);
        t.d(vk::LWIN);
        assert_eq!(t.d(vk::TAB), (true, s(&["-A2", "+A4", "+09"])));
        assert_eq!(t.u(vk::LWIN), (true, s(&["-09", "-A4"])));
        assert_eq!(t.u(vk::TAB), (true, vec![]));
    }

    #[test]
    fn lost_key_up_is_closed_on_next_press() {
        let mut t = T::new();
        t.d(vk::LMENU);
        t.d(vk::LEFT); // Ctrl+Izquierda inyectado
        // (el soltar de Izquierda nunca llega)
        t.u(vk::LMENU);
        t.d(A);
        t.u(A);
        // Nueva pulsación: se suelta la vieja y la nueva pasa tal cual
        assert_eq!(t.d(vk::LEFT), (false, s(&["-25"])));
        assert_eq!(t.u(vk::LEFT), (false, vec![]));
    }

    #[test]
    fn lost_cmd_up_is_closed_without_opening_start() {
        let mut t = T::new();
        t.d(vk::LWIN);
        t.d(C);
        t.u(C);
        // (el soltar de Cmd nunca llega) y se vuelve a pulsar
        assert_eq!(t.d(vk::LWIN), (true, s(&["-A2", "+A2"])));
        assert_eq!(t.d(C), (false, vec![]));
        t.u(C);
        assert_eq!(t.u(vk::LWIN), (true, s(&["-A2"])));
    }

    #[test]
    fn cmd_q_quits_the_application_once() {
        let mut t = T::new();
        t.d(vk::LWIN);
        assert_eq!(t.d(0x51), (true, s(&["Quit"])));
        // Mantener Cmd+Q no cierra más ventanas
        assert_eq!(t.d(0x51), (true, vec![]));
        assert_eq!(t.u(0x51), (true, vec![]));
        assert_eq!(t.u(vk::LWIN), (true, s(&["-A2"])));
    }

    #[test]
    fn option_tap_does_not_trigger_menu() {
        let mut t = T::new();
        assert_eq!(t.d(vk::LMENU), (true, s(&["+A4"])));
        assert_eq!(t.u(vk::LMENU), (true, s(&["+E8", "-E8", "-A4"])));
    }

    #[test]
    fn option_letter_is_alt_letter() {
        let mut t = T::new();
        t.d(vk::LMENU);
        assert_eq!(t.d(A), (false, vec![]));
        t.u(A);
        // Ya hubo tecla: no hace falta la tecla máscara
        assert_eq!(t.u(vk::LMENU), (true, s(&["-A4"])));
    }

    #[test]
    fn option_arrows_jump_words() {
        let mut t = T::new();
        t.d(vk::LMENU);
        assert_eq!(
            t.d(vk::LEFT),
            (true, s(&["+E8", "-E8", "-A4", "+A2", "+25"]))
        );
        // repetición
        assert_eq!(t.d(vk::LEFT), (true, s(&["+25"])));
        assert_eq!(t.u(vk::LEFT), (true, s(&["-25"])));
        assert_eq!(t.u(vk::LMENU), (true, s(&["-A2"])));
    }

    #[test]
    fn cmd_goes_to_other_desktops() {
        // Lo último es la tecla. Antes, la tecla Windows, que se suma a Ctrl, pulsado desde que se pulsó Cmd.
        let last = |mods: &[Vk], v: Vk| {
            let keys = chord(Place::Terminal, mods, v, 0);
            (keys.contains(&"5B".to_string()), keys.last().cloned().unwrap_or_default())
        };
        for (n, v) in (0x31..=0x36).enumerate() {
            assert_eq!(last(&[vk::LWIN], v), (true, format!("{v:02X}")), "Cmd+{}", n + 1);
        }
        assert_eq!(last(&[vk::LWIN, vk::LSHIFT], vk::LEFT), (true, "25".into()));
        assert_eq!(last(&[vk::LWIN, vk::LSHIFT], vk::RIGHT), (true, "27".into()));
        // Sin Mayús, sigue siendo el final de la línea.
        assert_eq!(last(&[vk::LWIN], vk::RIGHT), (false, "23".into()));
    }

    #[test]
    fn cmd_arrows_home_end_with_shift_selection() {
        let mut t = T::new();
        // Con los escritorios, Mayús y una flecha llevan al de al lado.
        t.e.options.desktop_keys = false;
        t.d(vk::LSHIFT);
        t.d(vk::LWIN);
        assert_eq!(t.d(vk::RIGHT), (true, s(&["-A2", "+23"])));
        t.u(vk::RIGHT);
        assert_eq!(t.d(vk::UP), (true, s(&["+A2", "+24"])));
    }

    #[test]
    fn right_option_is_fn_layer_and_altgr() {
        let mut t = T::new();
        // Option derecho solo: no manda nada (perezoso)
        assert_eq!(t.d(vk::RMENU), (true, vec![]));
        // Fn+Backspace = Supr, sin AltGr
        assert_eq!(t.d(vk::BACK), (true, s(&["+2E"])));
        t.u(vk::BACK);
        // Fn+F5 = F5 real
        assert_eq!(t.d(vk::F5), (false, vec![]));
        t.u(vk::F5);
        // Option derecho + E = AltGr+E (é)
        assert_eq!(t.d(0x45), (true, s(&["+A5", "+45"])));
        t.u(0x45);
        assert_eq!(t.u(vk::RMENU), (true, s(&["-A5"])));
    }

    #[test]
    fn altgr_fake_ctrl_is_dropped() {
        let mut t = T::new();
        let mut o = vec![];
        assert!(t.e.handle(vk::LCONTROL, 0x21D, false, true, 0, &mut o));
        assert!(t.e.handle(vk::LCONTROL, 0x21D, false, false, 0, &mut o));
        assert!(o.is_empty());
    }

    #[test]
    fn stray_fake_ctrl_up_is_not_swallowed() {
        let mut t = T::new();
        let mut o = vec![];
        assert!(!t.e.handle(vk::LCONTROL, 0x21D, false, false, 0, &mut o));
    }

    /// El caso real del log: Ctrl pulsado, se repite, el juego coge el foco y
    /// el "soltar" nunca llega. Debe curarse solo.
    #[test]
    fn missed_key_up_heals_after_repeat_stops() {
        let mut t = T::new();
        assert_eq!(t.d(vk::LCONTROL), (true, s(&["+A2"])));
        assert_eq!(t.d(vk::LCONTROL), (true, vec![])); // autorrepetición
        let last = t.t;
        let mut o = vec![];
        // Mientras siga dentro del umbral, no toca nada
        assert_eq!(t.e.check_stale(last + 500, 1000, &mut o), None);
        assert!(o.is_empty());
        assert_eq!(t.e.check_stale(last + 1500, 1000, &mut o), Some(vk::LCONTROL));
        assert_eq!(o, vec![Out::key(vk::LCONTROL, false)]);
        // Y Cmd vuelve a funcionar
        t.t += 2000;
        assert_eq!(t.d(vk::LWIN), (true, s(&["+A2"])));
    }

    #[test]
    fn never_releases_a_key_that_was_not_seen_repeating() {
        let mut t = T::new();
        t.d(vk::LWIN);
        let mut o = vec![];
        assert_eq!(t.e.check_stale(t.t + 60_000, 1000, &mut o), None);
        assert!(o.is_empty());
        assert!(t.e.cmd_held());
    }

    #[test]
    fn repeating_key_is_not_released() {
        let mut t = T::new();
        t.d(vk::LWIN);
        for _ in 0..100 {
            t.d(vk::LWIN); // repite cada 10 ms
            let mut o = vec![];
            assert_eq!(t.e.check_stale(t.t + 50, 1000, &mut o), None);
        }
        assert!(t.e.cmd_held());
    }

    #[test]
    fn entering_excluded_app_releases_everything() {
        let mut t = T::new();
        t.d(vk::LWIN);
        t.d(vk::LMENU);
        let mut o = vec![];
        t.e.set_excluded(true, &mut o);
        assert_eq!(o, vec![
            Out::key(vk::MASK, true), Out::key(vk::MASK, false),
            Out::key(vk::LCONTROL, false), Out::key(vk::LMENU, false),
        ]);
        // Los "soltar" posteriores pasan tal cual, sin inyectar nada
        assert_eq!(t.u(vk::LWIN), (false, vec![]));
        assert_eq!(t.u(vk::LMENU), (false, vec![]));
        assert_eq!(t.d(0x51), (false, vec![]));
    }

    #[test]
    fn pausing_releases_held_remapped_key() {
        let mut t = T::new();
        t.d(vk::LMENU);
        t.d(vk::LEFT); // Ctrl+Left
        let mut o = vec![];
        t.e.set_paused(true, &mut o);
        assert!(o.contains(&Out::key(vk::LEFT, false)));
        assert!(o.contains(&Out::key(vk::LCONTROL, false)));
        assert_eq!(t.u(vk::LEFT), (false, vec![]));
    }

    #[test]
    fn fkeys_media_and_toggle() {
        let mut t = T::new();
        assert_eq!(t.d(vk::F12), (true, s(&["+AF"])));
        assert_eq!(t.d(vk::F12), (true, s(&["+AF"]))); // repetición = sube más
        assert_eq!(t.u(vk::F12), (true, s(&["-AF"])));
        assert_eq!(t.d(vk::F1), (true, s(&["BrightnessDown"])));
        assert_eq!(t.d(vk::F1), (true, s(&["BrightnessDown"])));
        t.u(vk::F1);
        t.e.options.fkeys_media = false;
        assert_eq!(t.d(vk::F12), (false, vec![]));
    }

    #[test]
    fn paused_passes_everything_and_releases_consistently() {
        let mut t = T::new();
        t.d(vk::LWIN); // motor: +Ctrl
        t.e.paused = true;
        assert_eq!(t.d(A), (false, vec![]));
        assert_eq!(t.u(A), (false, vec![]));
        // El Cmd que se pulsó antes de pausar se suelta por el motor
        assert_eq!(t.u(vk::LWIN), (true, s(&["-A2"])));
        // Y uno nuevo pasa tal cual
        assert_eq!(t.d(vk::LWIN), (false, vec![]));
        t.e.paused = false;
        assert_eq!(t.u(vk::LWIN), (false, vec![]));
    }

    #[test]
    fn pause_hotkey_works_while_paused() {
        let mut t = T::new();
        t.e.paused = true;
        t.d(vk::LCONTROL);
        t.d(vk::LMENU);
        t.d(vk::LWIN);
        assert_eq!(t.d(0x50), (true, s(&["TogglePause"])));
        assert_eq!(t.u(0x50), (true, vec![]));
    }

    #[test]
    fn cmd_option_i_is_devtools_not_altgr() {
        let mut t = T::new();
        t.d(vk::LWIN);
        t.d(vk::LMENU);
        assert_eq!(t.d(0x49), (true, s(&["+E8", "-E8", "-A4", "+A0", "+49"])));
        t.u(0x49);
        assert_eq!(t.u(vk::LMENU), (true, s(&["-A0"])));
        assert_eq!(t.u(vk::LWIN), (true, s(&["-A2"])));
    }

    #[test]
    fn ctrl_arrows_switch_desktops() {
        let mut t = T::new();
        t.d(vk::LCONTROL);
        assert_eq!(t.d(vk::RIGHT), (true, s(&["+5B", "+27"])));
        t.u(vk::RIGHT);
        assert_eq!(t.u(vk::LCONTROL), (true, s(&["-A2", "-5B"])));
    }

    #[test]
    fn option_types_what_a_mac_does() {
        let mut t = T::new();
        t.e.options.symbols = true;
        t.d(vk::LMENU);
        assert_eq!(t.d(b'C' as Vk), (true, s(&["+E8", "-E8", "-A4", "ç"])));
        t.u(b'C' as Vk);
        // Option+N y luego N: la virgulilla espera a la letra
        assert_eq!(t.d(b'N' as Vk), (true, vec![]));
        t.u(b'N' as Vk);
        t.u(vk::LMENU);
        assert_eq!(t.d(b'N' as Vk), (true, s(&["ñ"])));
        assert_eq!(t.u(b'N' as Vk), (true, vec![]));
        // Con Mayús sale en mayúscula
        t.d(vk::LMENU);
        t.d(b'E' as Vk);
        t.u(b'E' as Vk);
        t.u(vk::LMENU);
        t.d(vk::LSHIFT);
        assert_eq!(t.d(b'A' as Vk).1.last().unwrap(), "Á");
    }

    #[test]
    fn every_symbol_has_its_key() {
        for v in b"ABCDFGHJKLMOPQRSTVWXYZ1234567890" {
            assert!(symbol(*v as Vk, false, 0).is_some() && symbol(*v as Vk, true, 0).is_some(), "{}", *v as char);
        }
        assert_eq!(symbol(b'2' as Vk, true, 0), Some(('€', false)));
        assert_eq!(symbol(b'O' as Vk, false, 0), Some(('ø', false)));
        assert_eq!(symbol(b'0' as Vk, false, 0), Some(('º', false)));
    }

    #[test]
    fn caps_lock_can_be_something_else() {
        let with = |caps| {
            let mut t = T::new();
            t.e.options.caps = caps;
            t
        };
        assert_eq!(with(Caps::Escape).d(vk::CAPITAL), (true, s(&["+1B"])));
        assert_eq!(with(Caps::Language).d(vk::CAPITAL), (true, s(&["NextLanguage"])));
        assert_eq!(with(Caps::Nothing).d(vk::CAPITAL), (true, vec![]));
        assert_eq!(with(Caps::Same).d(vk::CAPITAL), (false, vec![]));
        let mut t = with(Caps::Control);
        assert_eq!(t.d(vk::CAPITAL), (true, s(&["+A2"])));
        assert_eq!(t.d(C), (false, vec![]));
        t.u(C);
        assert_eq!(t.u(vk::CAPITAL), (true, s(&["-A2"])));
    }

    #[test]
    fn groups_of_shortcuts_can_be_turned_off() {
        let mut t = T::new();
        (t.e.options.text_keys, t.e.options.window_keys) = (false, false);
        t.d(vk::LWIN);
        // Cmd+Izquierda y Cmd+Q llegan como Ctrl+Izquierda y Ctrl+Q
        assert_eq!(t.d(vk::LEFT), (false, vec![]));
        t.u(vk::LEFT);
        assert_eq!(t.d(0x51), (false, vec![]));
    }

    #[test]
    fn right_option_can_be_like_the_left_one() {
        let mut t = T::new();
        t.e.options.fn_layer = false;
        assert_eq!(t.d(vk::RMENU), (true, s(&["+A4"])));
        assert_eq!(t.d(vk::LEFT).1.last().unwrap(), "+25");
        t.u(vk::LEFT);
        assert_eq!(t.u(vk::RMENU), (true, s(&["-A2"])));
    }

    #[test]
    fn iso_keys_change_places() {
        let mut t = T::new();
        t.e.options.iso_swap = true;
        let mut o = vec![];
        assert!(t.e.handle(0xC0, 0x29, false, true, 5000, &mut o));
        assert_eq!(o, [Out::Key { vk: 0xE2, down: true, scan: 0x56, ext: false }]);
        o.clear();
        assert!(t.e.handle(0xC0, 0x29, false, false, 5010, &mut o));
        assert_eq!(o, [Out::Key { vk: 0xE2, down: false, scan: 0x56, ext: false }]);
    }
}
