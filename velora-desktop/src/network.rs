//! The network panel: wireless networks, cards with their addresses, and private networks.

use velora_core::adapters::{self, Adapter, Setup};
use crate::panel::{Content, Pass, Sign};
use velora_core::wifi::{Lock, Network, Trouble, Wifi};
use std::cell::{Cell, RefCell};
use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, channel};
use velora_core::i18n::tr;
use velora_core::process;
use velora_core::ui::{Align, id};

/// What the user is doing with something in the list.
#[derive(Clone, Debug, PartialEq)]
enum Open {
    Nothing,
    Network(String),
    Card(u32),
    /// Writing the addresses of a card.
    Setup(u32),
}

pub struct Net {
    wifi: Option<Wifi>,
    on: Cell<bool>,
    networks: RefCell<Result<Vec<Network>, Trouble>>,
    cards: RefCell<Vec<Adapter>>,
    tunnels: RefCell<Vec<(String, bool)>>,
    open: RefCell<Open>,
    /// Network being connected to, and what went wrong with the last one.
    trying: RefCell<Option<String>>,
    complaint: RefCell<String>,
    /// Bytes received and sent at the last look, and per second.
    counted: Cell<(u64, u64)>,
    speed: Cell<(u64, u64)>,
    /// A private network connecting on another thread.
    dialing: RefCell<Option<(String, Receiver<Option<String>>)>>,
    /// Whether the cards without a connection are listed.
    idle: Cell<bool>,
}

const PASSWORD: &str = "password";

fn amount(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} B/s"),
        1000..1_000_000 => format!("{:.0} KB/s", bytes as f64 / 1e3),
        _ => format!("{:.1} MB/s", bytes as f64 / 1e6),
    }
}

fn rate(bits: u64) -> String {
    match bits {
        0 => String::new(),
        1..1_000_000_000 => format!("{:.0} Mb/s", bits as f64 / 1e6),
        _ => format!("{:.1} Gb/s", bits as f64 / 1e9),
    }
}

impl Net {
    pub fn new() -> Self {
        let wifi = Wifi::open();
        if let Some(wifi) = &wifi {
            wifi.scan();
        }
        let net = Self {
            wifi,
            on: Cell::default(),
            networks: RefCell::new(Err(Trouble::Missing)),
            cards: RefCell::default(),
            tunnels: RefCell::new(adapters::tunnels()),
            open: RefCell::new(Open::Nothing),
            trying: RefCell::default(),
            complaint: RefCell::default(),
            counted: Cell::default(),
            speed: Cell::default(),
            dialing: RefCell::default(),
            idle: Cell::default(),
        };
        net.read();
        net.counted.set(net.count());
        net
    }

    fn read(&self) {
        if let Some(wifi) = &self.wifi {
            self.on.set(wifi.is_on());
            let _ = self.networks.replace(if self.on.get() { wifi.networks() } else { Ok(Vec::new()) });
        }
        self.cards.replace(adapters::adapters());
    }

    /// Traffic of the card that leads outside.
    fn count(&self) -> (u64, u64) {
        self.cards.borrow().iter().find(|c| c.up && c.gateway.is_some()).map_or((0, 0), |c| adapters::traffic(c.index))
    }

    fn connect(&self, network: &Network, password: Option<&str>) {
        let Some(wifi) = &self.wifi else { return };
        self.complaint.borrow_mut().clear();
        match wifi.connect(network, password) {
            Ok(()) => drop(self.trying.replace(Some(network.name.clone()))),
            Err(e) => drop(self.complaint.replace(e)),
        }
    }

    fn wireless(&self, p: &mut Pass) {
        let Some(wifi) = &self.wifi else { return };
        if let Some(on) = p.toggle(id("wifi"), "Wi-Fi", "", self.on.get()) {
            match wifi.turn(on) {
                Ok(()) => {
                    self.on.set(on);
                    wifi.scan();
                }
                Err(e) => drop(self.complaint.replace(e)),
            }
        }
        let complaint = self.complaint.borrow().clone();
        if !complaint.is_empty() {
            let r = p.row(26.0);
            p.ui.text(&complaint, &p.ui.fonts.small, r, p.ui.t.colors.danger, Align::Left);
        }
        if !self.on.get() {
            return;
        }
        let networks = self.networks.borrow().clone();
        let networks = match networks {
            Ok(networks) => networks,
            Err(Trouble::Missing) => return p.note(tr("Windows does not answer about it.", "Windows no contesta sobre ella.")),
            Err(Trouble::Location) => {
                p.note(tr("Windows hides the networks while location is off.", "Windows esconde las redes con la ubicación apagada."));
                p.note(tr("Turn it on in Settings > Privacy > Location.", "Enciéndela en Configuración > Privacidad > Ubicación."));
                return;
            }
        };
        if networks.is_empty() {
            p.note(tr("Looking for networks…", "Buscando redes…"));
        }
        for network in networks.iter().take(14) {
            let trying = self.trying.borrow().as_ref() == Some(&network.name);
            let detail = if trying { tr("Connecting…", "Conectando…").to_owned() } else { network.describe() };
            let (r, clicked) = p.option(id(("net", &network.name)), Sign::Glyph(network.glyph()), &network.name, &detail, network.connected);
            if network.lock != Lock::Open {
                let s = p.s();
                let at = velora_core::gfx::RectF { left: r.right - 34.0 * s, right: r.right - 10.0 * s, ..r };
                p.ui.text("\u{E72E}", &p.ui.fonts.small_glyphs, at, p.ui.t.colors.text_disabled, Align::Center);
            }
            let this = Open::Network(network.name.clone());
            let open = *self.open.borrow() == this;
            if clicked {
                self.open.replace(if open { Open::Nothing } else { this });
                self.complaint.borrow_mut().clear();
                p.set_text(id(PASSWORD), "");
                if !open && !network.known && matches!(network.lock, Lock::Password(_)) {
                    p.focus(id(PASSWORD));
                }
                continue;
            }
            if open {
                self.network(p, wifi, network);
            }
        }
    }

    /// What can be done with a network.
    fn network(&self, p: &mut Pass, wifi: &Wifi, network: &Network) {
        if network.connected {
            let labels = [(tr("Disconnect", "Desconectar"), false), (tr("Forget", "Olvidar"), false)];
            match p.buttons(id("connected"), &labels) {
                Some(0) => wifi.disconnect(),
                Some(_) => wifi.forget(&network.name),
                None => {}
            }
            return;
        }
        if network.known {
            let labels = [(tr("Connect", "Conectar"), true), (tr("Forget", "Olvidar"), false)];
            match p.buttons(id("known"), &labels) {
                Some(0) => self.connect(network, None),
                Some(_) => wifi.forget(&network.name),
                None => {}
            }
            return;
        }
        match network.lock {
            Lock::Company => p.note(tr("It needs an account that Windows has to set up.", "Necesita una cuenta que debe preparar Windows.")),
            Lock::Open => {
                if p.buttons(id("open"), &[(tr("Connect", "Conectar"), true)]).is_some() {
                    self.connect(network, None);
                }
            }
            Lock::Password(_) => {
                let entered = p.field(id(PASSWORD), tr("Password", "Contraseña"), true);
                let clicked = p.buttons(id("new"), &[(tr("Connect", "Conectar"), true)]).is_some();
                if entered || clicked {
                    let password = p.text_of(id(PASSWORD));
                    // Shorter ones do not exist.
                    if password.len() >= 8 {
                        self.connect(network, Some(&password));
                    } else {
                        self.complaint.replace(tr("The password has at least 8 characters.", "La contraseña tiene al menos 8 caracteres.").into());
                    }
                }
            }
        }
    }

    fn card(&self, p: &mut Pass, card: &Adapter) {
        let glyph = if card.wireless { '\u{E701}' } else { '\u{E839}' };
        let state = match card.address {
            _ if !card.up => tr("Not connected", "Sin conexión").to_owned(),
            Some((address, _)) => [address.to_string(), rate(card.speed)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "),
            None => tr("Without an address", "Sin dirección").to_owned(),
        };
        let (_, clicked) = p.option(id(("card", card.index)), Sign::Glyph(glyph), &card.name, &state, false);
        let open = self.open.borrow().clone();
        let mine = matches!(open, Open::Card(i) | Open::Setup(i) if i == card.index);
        if clicked {
            self.open.replace(if mine { Open::Nothing } else { Open::Card(card.index) });
            return;
        }
        if !mine {
            return;
        }
        if open == Open::Setup(card.index) {
            return self.setup(p, card);
        }
        let given = if card.automatic { tr("Automatic", "Automática") } else { tr("Fixed", "Fija") };
        let facts = [
            (tr("Address", "Dirección"), card.address.map_or(String::new(), |(a, n)| format!("{a} / {n}"))),
            (tr("Assigned", "Asignación"), given.to_owned()),
            (tr("Gateway", "Puerta de enlace"), card.gateway.map_or(String::new(), |g| g.to_string())),
            ("DNS", card.dns.join(", ")),
            ("IPv6", card.address6.clone()),
            ("MAC", card.hardware.clone()),
            (tr("Card", "Tarjeta"), card.model.clone()),
        ];
        let s = p.s();
        for (name, value) in facts.iter().filter(|(_, v)| !v.is_empty()) {
            let r = p.row(24.0);
            p.ui.text(name, &p.ui.fonts.small, r, p.ui.t.colors.text_secondary, Align::Left);
            let at = velora_core::gfx::RectF { left: r.left + 120.0 * s, ..r };
            p.ui.text(value, &p.ui.fonts.small, at, p.ui.t.colors.text, Align::Left);
        }
        let switch = if card.up { tr("Turn off", "Desactivar") } else { tr("Turn on", "Activar") };
        match p.buttons(id(("do", card.index)), &[(tr("Change…", "Cambiar…"), false), (tr("Renew", "Renovar"), false), (switch, false)]) {
            Some(0) => {
                let text = |a: Option<Ipv4Addr>| a.map_or(String::new(), |a| a.to_string());
                p.set_text(id("ip"), &if card.automatic { String::new() } else { text(card.address.map(|a| a.0)) });
                p.set_text(id("mask"), &text(card.address.map(|a| adapters::mask(a.1))));
                p.set_text(id("gateway"), &text(card.gateway));
                let dns: Vec<&str> = card.dns.iter().map(String::as_str).filter(|d| d.contains('.')).collect();
                p.set_text(id("dns"), &dns.join(", "));
                self.complaint.borrow_mut().clear();
                self.open.replace(Open::Setup(card.index));
            }
            Some(1) => drop(adapters::renew(card)),
            Some(_) => drop(adapters::enable(card, !card.up)),
            None => {}
        }
    }

    fn setup(&self, p: &mut Pass, card: &Adapter) {
        p.note(tr("Address. Empty to let the network give it.", "Dirección. Vacía para que la dé la red."));
        let mut entered = p.field(id("ip"), "192.168.1.20", false);
        if !p.text_of(id("ip")).trim().is_empty() {
            p.note(tr("Mask and gateway", "Máscara y puerta de enlace"));
            entered |= p.field(id("mask"), "255.255.255.0", false);
            entered |= p.field(id("gateway"), "192.168.1.1", false);
        }
        p.note(tr("DNS, separated by commas. Empty for that of the network.", "DNS, separados por comas. Vacío para el de la red."));
        entered |= p.field(id("dns"), "1.1.1.1, 8.8.8.8", false);
        let complaint = self.complaint.borrow().clone();
        if !complaint.is_empty() {
            let r = p.row(26.0);
            p.ui.text(&complaint, &p.ui.fonts.small, r, p.ui.t.colors.danger, Align::Left);
        }
        let labels = [(tr("Apply", "Aplicar"), true), (tr("Cancel", "Cancelar"), false)];
        match p.buttons(id("setup"), &labels) {
            Some(1) => drop(self.open.replace(Open::Card(card.index))),
            clicked if clicked.is_some() || entered => {
                let texts = ["ip", "mask", "gateway", "dns"].map(|k| p.text_of(id(k)));
                match read_setup(&texts) {
                    Ok(setup) => {
                        adapters::apply(card.index, &setup);
                        self.open.replace(Open::Card(card.index));
                    }
                    Err(e) => drop(self.complaint.replace(e.to_owned())),
                }
            }
            _ => {}
        }
    }

    fn private(&self, p: &mut Pass) {
        let tunnels = self.tunnels.borrow().clone();
        if tunnels.is_empty() {
            return;
        }
        p.heading("VPN");
        for (name, on) in &tunnels {
            let busy = self.dialing.borrow().as_ref().is_some_and(|(n, _)| n == name);
            let detail = match (busy, on) {
                (true, _) => tr("A moment…", "Un momento…"),
                (_, true) => tr("Connected", "Conectada"),
                _ => "",
            };
            if let Some(on) = p.toggle(id(("vpn", name)), name, detail, *on)
                && self.dialing.borrow().is_none()
            {
                let (sender, receiver) = channel();
                let target = name.clone();
                std::thread::spawn(move || sender.send(adapters::dial(&target, on)));
                self.dialing.replace(Some((name.clone(), receiver)));
            }
        }
    }
}

/// Reads what was written for a card, or says what is wrong with it.
fn read_setup([address, mask, gateway, dns]: &[String; 4]) -> Result<Setup, &'static str> {
    let ip = |text: &str| text.trim().parse::<Ipv4Addr>().ok();
    let dns = dns.split([',', ';', ' ']).filter(|t| !t.is_empty()).map(ip).collect::<Option<Vec<_>>>();
    let dns = dns.ok_or(tr("A DNS address is not right.", "Una dirección DNS no es correcta."))?;
    if address.trim().is_empty() {
        return Ok(Setup { address: None, dns });
    }
    let address = ip(address).ok_or(tr("The address is not right.", "La dirección no es correcta."))?;
    let mask = ip(mask).filter(|m| adapters::prefix(*m).is_some()).ok_or(tr("The mask is not right.", "La máscara no es correcta."))?;
    let gateway = match gateway.trim() {
        "" => None,
        text => Some(ip(text).ok_or(tr("The gateway is not right.", "La puerta de enlace no es correcta."))?),
    };
    Ok(Setup { address: Some((address, mask, gateway)), dns })
}

impl Content for Net {
    fn draw(&self, p: &mut Pass) {
        let r = p.title(tr("Network", "Red"));
        let (down, up) = self.speed.get();
        let text = format!("↓ {}   ↑ {}", amount(down), amount(up));
        p.ui.text(&text, &p.ui.fonts.small, r, p.ui.t.colors.text_secondary, Align::Right);
        self.wireless(p);
        p.line();
        p.heading(tr("Cards", "Tarjetas"));
        let cards = self.cards.borrow().clone();
        for card in cards.iter().filter(|c| c.up) {
            self.card(p, card);
        }
        // Most computers have a few that are never used.
        let idle = cards.iter().filter(|c| !c.up).count();
        if idle > 0 {
            let label = format!("{} ({idle})", tr("Not connected", "Sin conexión"));
            if p.opener(id("idle"), Sign::Glyph('\u{E839}'), &label, "", self.idle.get()) {
                self.idle.set(!self.idle.get());
            }
            if self.idle.get() {
                for card in cards.iter().filter(|c| !c.up) {
                    self.card(p, card);
                }
            }
        }
        self.private(p);
        p.space(6.0);
        if p.buttons(id("all"), &[(tr("All the connections of Windows", "Todas las conexiones de Windows"), false)]).is_some() {
            process::open_folder(process::NETWORK_CONNECTIONS);
        }
    }

    fn tick(&self, count: u32) -> bool {
        let mut changed = false;
        if let Some(wifi) = &self.wifi {
            let ended = wifi.outcome.lock().unwrap().take();
            if let Some((name, why)) = ended
                && self.trying.borrow().as_ref() == Some(&name)
            {
                self.trying.take();
                match why {
                    None => drop(self.open.replace(Open::Nothing)),
                    Some(why) => {
                        // What was saved with a wrong password would fail again on its own.
                        let known = self.networks.borrow().as_ref().is_ok_and(|n| n.iter().any(|n| n.name == name && n.known));
                        if !known {
                            wifi.forget(&name);
                        }
                        self.complaint.replace(format!("{name}: {why}"));
                    }
                }
                changed = true;
            }
            if count.is_multiple_of(200) {
                wifi.scan();
            }
        }
        let answer = self.dialing.borrow().as_ref().and_then(|(_, r)| r.try_recv().ok());
        if let Some(complaint) = answer {
            self.dialing.take();
            self.complaint.replace(complaint.unwrap_or_default());
            self.tunnels.replace(adapters::tunnels());
            changed = true;
        }
        if count.is_multiple_of(20) {
            let (was, now) = (self.counted.get(), self.count());
            self.speed.set((now.0.saturating_sub(was.0), now.1.saturating_sub(was.1)));
            self.counted.set(now);
            changed = true;
        }
        if count.is_multiple_of(30) {
            self.read();
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(texts: [&str; 4]) -> Result<Setup, &'static str> {
        read_setup(&texts.map(str::to_owned))
    }

    #[test]
    fn only_addresses_get_through() {
        let ip = |t: &str| t.parse::<Ipv4Addr>().unwrap();
        assert_eq!(setup(["", "x", "y", ""]), Ok(Setup { address: None, dns: vec![] }));
        assert_eq!(setup([" 10.0.0.2 ", "255.0.0.0", "", "1.1.1.1; 8.8.8.8"]).unwrap().dns, [ip("1.1.1.1"), ip("8.8.8.8")]);
        assert!(setup(["10.0.0.2 & calc", "255.0.0.0", "", ""]).is_err());
        assert!(setup(["10.0.0.2", "255.0.255.0", "", ""]).is_err());
        assert!(setup(["10.0.0.2", "255.0.0.0", "nada", ""]).is_err());
        assert!(setup(["", "", "", "1.1.1.1 | dir"]).is_err());
    }

    #[test]
    fn amounts_are_short() {
        assert_eq!((amount(12), amount(45_600), amount(3_210_000)), ("12 B/s".into(), "46 KB/s".into(), "3.2 MB/s".into()));
        assert_eq!((rate(0), rate(866_000_000), rate(2_500_000_000)), (String::new(), "866 Mb/s".into(), "2.5 Gb/s".into()));
    }
}
