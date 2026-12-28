//! Networks: wireless ones, cards and their addresses, private networks and the proxy.

use super::{Answer, Change, Control, Done, Group, Panel, Row, Shown, buttons, helper, part};
use std::cell::{Cell, OnceCell};
use std::net::Ipv4Addr;
use velora_core::adapters::{self, Adapter, Setup};
use velora_core::i18n::tr;
use velora_core::reg::{self, HKCU};
use velora_core::wifi::{Lock, Trouble, Wifi};
use windows::Win32::Networking::NetworkListManager::*;
use windows::Win32::Networking::WinInet::{INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED, InternetSetOptionW};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{GUID, Result};

pub const PANEL: Panel = Panel {
    name: "network",
    title: ("Network and Internet", "Red e Internet"),
    glyph: '\u{E774}',
    words: "wifi wi-fi wireless ethernet ip dns vpn proxy address gateway inalámbrica dirección puerta de enlace privada pública",
    read,
    change,
};

const PROXY: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

/// Servers of names anyone can use.
const NAMES: [(&str, [&str; 2]); 3] = [("Cloudflare", ["1.1.1.1", "1.0.0.1"]), ("Google", ["8.8.8.8", "8.8.4.4"]), ("Quad9", ["9.9.9.9", "149.112.112.112"])];

thread_local! {
    static WIFI: OnceCell<Option<Wifi>> = const { OnceCell::new() };
    /// How many more times to look, after something that takes a while.
    static LOOKS: Cell<u32> = const { Cell::new(0) };
}

fn with_wifi<R>(run: impl FnOnce(&Wifi) -> R) -> Option<R> {
    WIFI.with(|w| w.get_or_init(Wifi::open).as_ref().map(run))
}

fn wireless() -> Option<Group> {
    with_wifi(|wifi| {
        let on = wifi.is_on();
        let mut rows = vec![Row::new("wifi", "Wi-Fi", Control::Switch(on)).glyph('\u{E701}')];
        let failed = wifi.outcome.lock().unwrap().clone().and_then(|(name, why)| Some((name, why?)));
        if let Some((name, why)) = failed {
            rows.push(Row::new("wifi-failed", format!("{} {name}", tr("Could not connect to", "No se pudo conectar a")), Control::None).detail(why).glyph('\u{E7BA}'));
        }
        if !on {
            return Group::new("Wi-Fi", rows);
        }
        wifi.scan();
        let mut note = "";
        match wifi.networks() {
            Ok(networks) => {
                for network in networks {
                    let control = match (network.connected, network.known, network.lock) {
                        (true, ..) => buttons([tr("Forget", "Olvidar"), tr("Disconnect", "Desconectar")]),
                        (_, true, _) => buttons([tr("Forget", "Olvidar"), tr("Connect", "Conectar")]),
                        (_, _, Lock::Open) => buttons([tr("Connect", "Conectar")]),
                        (_, _, Lock::Password(_)) => Control::Secret(tr("Password", "Contraseña").into()),
                        _ => Control::None,
                    };
                    rows.push(Row::new(format!("wifi:{}", network.name), &network.name, control).detail(network.describe()).glyph(network.glyph()));
                }
            }
            Err(Trouble::Location) => note = tr("Windows hides the networks while location is off. It is in Privacy and security.", "Windows oculta las redes mientras la ubicación está apagada. Está en Privacidad y seguridad."),
            Err(Trouble::Missing) => {}
        }
        Group::new("Wi-Fi", rows).note(note)
    })
}

fn speed(bits: u64) -> String {
    match bits {
        0 => String::new(),
        1_000_000_000.. => format!("{} Gbps", (bits as f64 / 1e9 * 10.0).round() / 10.0),
        _ => format!("{} Mbps", bits / 1_000_000),
    }
}

fn servers(adapter: &Adapter) -> Vec<&String> {
    adapter.dns.iter().filter(|d| !d.contains(':')).collect()
}

/// Names in the list to choose from, and which one the card has.
fn dns(adapter: &Adapter) -> Control {
    let mut options = vec![tr("From the network", "Los de la red").to_owned()];
    options.extend(NAMES.iter().map(|(name, list)| format!("{name} ({})", list[0])));
    let now = servers(adapter);
    let mut at = NAMES.iter().position(|(_, list)| now.first().is_some_and(|d| *d == list[0])).map(|i| i + 1);
    if at.is_none() {
        // It cannot be told whether the network gave them or somebody wrote them.
        options[0] = match now.first() {
            Some(first) => format!("{} ({first})", options[0]),
            None => options[0].clone(),
        };
        at = Some(0);
    }
    Control::Choice { options, at }
}

fn card(adapter: &Adapter) -> Group {
    let key = |what: &str| format!("{what}:{}", adapter.index);
    let state = if adapter.up { format!("{} · {}", tr("Connected", "Conectada"), speed(adapter.speed)) } else { tr("Not connected", "Sin conexión").to_owned() };
    let both = [tr("Turn off", "Apagar"), tr("New address", "Pedir dirección")];
    let mut rows = vec![Row::new(key("card"), state, buttons(both)).detail(&adapter.model).glyph(if adapter.wireless { '\u{E701}' } else { '\u{E839}' })];
    if !adapter.up {
        return Group::new(&adapter.name, rows);
    }
    let modes = [tr("Automatic", "Automática"), tr("By hand", "A mano")].map(str::to_owned).to_vec();
    rows.push(Row::new(key("mode"), tr("Address", "Dirección"), Control::Choice { options: modes, at: Some(!adapter.automatic as usize) }));
    let address = adapter.address.map(|(a, p)| format!("{a}/{p}")).unwrap_or_default();
    let gateway = adapter.gateway.map(|g| g.to_string()).unwrap_or_default();
    if adapter.automatic {
        rows.push(Row::new(key("ip"), "IPv4", Control::Value(address)));
        rows.push(Row::new(key("gateway"), tr("Gateway", "Puerta de enlace"), Control::Value(gateway)));
    } else {
        rows.push(Row::new(key("ip"), "IPv4", Control::Field { text: address, hint: "192.168.1.20/24".into() }).detail(tr("With the length of its mask, such as /24.", "Con la longitud de su máscara, como /24.")));
        rows.push(Row::new(key("gateway"), tr("Gateway", "Puerta de enlace"), Control::Field { text: gateway, hint: "192.168.1.1".into() }));
    }
    rows.push(Row::new(key("dns"), "DNS", dns(adapter)).detail(tr("Who turns names into addresses.", "Quién convierte los nombres en direcciones.")));
    if !adapter.address6.is_empty() {
        rows.push(Row::new(key("ip6"), "IPv6", Control::Value(adapter.address6.clone())));
    }
    rows.push(Row::new(key("hardware"), "MAC", Control::Value(adapter.hardware.clone())));
    Group::new(&adapter.name, rows)
}

/// The networks in use, and whether others in them can see this computer.
fn known_networks() -> Result<Vec<(String, String, bool)>> {
    unsafe {
        let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        let list = manager.GetNetworks(NLM_ENUM_NETWORK_CONNECTED)?;
        let mut found = Vec::new();
        loop {
            let (mut one, mut count) = ([None], 0);
            if list.Next(&mut one, Some(&mut count)).is_err() || count == 0 {
                return Ok(found);
            }
            let Some(network) = one[0].take() else { return Ok(found) };
            let network: INetwork = network;
            found.push((format!("{:?}", network.GetNetworkId()?), super::text::plain(network.GetName()?), network.GetCategory()? != NLM_NETWORK_CATEGORY_PUBLIC));
        }
    }
}

/// With permission: whether others in a network can see this computer.
pub fn set_private(id: &str, private: bool) -> std::result::Result<(), String> {
    let run = || -> Result<()> {
        unsafe {
            let id = GUID::try_from(id).map_err(|_| windows::core::Error::empty())?;
            let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
            manager.GetNetwork(id)?.SetCategory(if private { NLM_NETWORK_CATEGORY_PRIVATE } else { NLM_NETWORK_CATEGORY_PUBLIC })
        }
    };
    run().map_err(|e| e.message())
}

fn proxy() -> Group {
    let text = |name: &str| reg::string(HKCU, PROXY, name).unwrap_or_default();
    let on = reg::dword(HKCU, PROXY, "ProxyEnable") == Some(1);
    let mut rows = vec![Row::new("proxy", tr("Use a proxy", "Usar un proxy"), Control::Switch(on))];
    if on {
        rows.push(Row::new("proxy-server", tr("Server", "Servidor"), Control::Field { text: text("ProxyServer"), hint: "proxy.example.com:8080".into() }));
        rows.push(Row::new("proxy-except", tr("Except for", "Excepto para"), Control::Field { text: text("ProxyOverride"), hint: "<local>".into() }).detail(tr("Separated by semicolons.", "Separados por punto y coma.")));
    }
    rows.push(Row::new("proxy-script", tr("Address of a set-up script", "Dirección de un script de configuración"), Control::Field { text: text("AutoConfigURL"), hint: tr("None", "Ninguna").into() }));
    Group::new("Proxy", rows)
}

fn set_proxy(name: &str, value: &str) -> std::result::Result<(), String> {
    if value.is_empty() { reg::delete_value(HKCU, PROXY, name)? } else { reg::set_string(HKCU, PROXY, name, value)? }
    tell_proxy();
    Ok(())
}

/// Programs that are open take it from now on.
fn tell_proxy() {
    unsafe {
        let _ = InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0);
        let _ = InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0);
    }
}

fn read() -> Shown {
    let mut groups: Vec<Group> = wireless().into_iter().collect();
    groups.extend(adapters::adapters().iter().map(card));
    let seen = known_networks().unwrap_or_default().into_iter().map(|(id, name, private)| {
        Row::new(format!("private:{id}"), name, Control::Switch(private)).detail(tr("Other computers in it can find this one. Only for home or work.", "Los otros equipos de la red pueden encontrar este. Solo para casa o el trabajo."))
    });
    groups.push(Group::new(tr("Networks you trust", "Redes de confianza"), seen.collect()));
    let tunnels = adapters::tunnels().into_iter().map(|(name, on)| Row::new(format!("vpn:{name}"), &name, Control::Switch(on)).glyph('\u{E705}'));
    groups.push(Group::new("VPN", tunnels.collect()));
    groups.push(proxy());
    let clean = Row::new("flush", tr("Forget the addresses of names", "Olvidar las direcciones de los nombres"), buttons([tr("Forget", "Olvidar")]));
    groups.push(Group::new(tr("If something does not load", "Si algo no carga"), vec![clean.detail(tr("Useful when a site has moved and does not open here.", "Útil si un sitio cambió de servidor y aquí no abre."))]));
    let left = LOOKS.with(|l| l.replace(l.get().saturating_sub(1)));
    Shown { groups, again: (left > 0).then_some(1500) }
}

/// What the user wrote as an address, with or without the length of its mask.
fn address(text: &str) -> Option<(Ipv4Addr, u8)> {
    let (address, length) = text.trim().split_once('/').unwrap_or((text.trim(), "24"));
    let length = length.parse().ok().filter(|l| (1..=30).contains(l))?;
    Some((address.parse().ok()?, length))
}

/// A card set up by hand, as it is now.
fn set_up(adapter: &Adapter) -> Setup {
    let dns = servers(adapter).iter().filter_map(|d| d.parse().ok()).collect();
    let address = adapter.address.map(|(a, p)| (a, adapters::mask(p), adapter.gateway));
    Setup { address, dns }
}

fn change(key: &str, change: Change) -> Answer {
    LOOKS.set(4);
    let not = || tr("Windows did not accept it.", "Windows no lo aceptó.").to_owned();
    let odd = || tr("That is not an address.", "Eso no es una dirección.").to_owned();
    if let Some(name) = part(key, "wifi") {
        return with_wifi(|wifi| {
            *wifi.outcome.lock().unwrap() = None;
            let network = wifi.networks().ok().and_then(|n| n.into_iter().find(|n| n.name == name)).ok_or_else(not)?;
            match change {
                Change::Write(password) => wifi.connect(&network, Some(&password))?,
                Change::Press(0) if network.known || network.connected => wifi.forget(name),
                Change::Press(_) if network.connected => wifi.disconnect(),
                _ => wifi.connect(&network, None)?,
            }
            Ok(Done::Well)
        })
        .unwrap_or(Ok(Done::Well));
    }
    if let (Some(name), Change::Switch(on)) = (part(key, "vpn"), &change) {
        return adapters::dial(name, *on).map_or(Ok(Done::Well), Err);
    }
    if let (Some(id), Change::Switch(on)) = (part(key, "private"), &change) {
        helper::quick(&["network", id.trim_matches(['{', '}']), if *on { "private" } else { "public" }])?;
        return Ok(Done::Well);
    }
    match (key, &change) {
        ("wifi", Change::Switch(on)) => with_wifi(|w| w.turn(*on)).unwrap_or(Ok(()))?,
        ("proxy", Change::Switch(on)) => {
            reg::set_dword(HKCU, PROXY, "ProxyEnable", *on as u32)?;
            tell_proxy();
        }
        ("proxy-server", Change::Write(text)) => set_proxy("ProxyServer", text)?,
        ("proxy-except", Change::Write(text)) => set_proxy("ProxyOverride", text)?,
        ("proxy-script", Change::Write(text)) => set_proxy("AutoConfigURL", text)?,
        ("flush", _) => {
            windows_core::link!("dnsapi.dll" "system" fn DnsFlushResolverCache() -> i32);
            unsafe { DnsFlushResolverCache() };
        }
        _ => {}
    }
    // The rest are about a card.
    let Some((what, index)) = key.split_once(':') else { return Ok(Done::Well) };
    let Some(adapter) = adapters::adapters().into_iter().find(|a| a.index.to_string() == index) else { return Ok(Done::Well) };
    let mut setup = set_up(&adapter);
    let done = match (what, change) {
        ("card", Change::Press(0)) => adapters::enable(&adapter, false),
        ("card", Change::Press(_)) => adapters::renew(&adapter),
        ("mode", Change::Choose(0)) => adapters::apply(adapter.index, &Setup { address: None, dns: Vec::new() }),
        ("mode", Change::Choose(_)) => setup.address.is_some() && adapters::apply(adapter.index, &setup),
        ("dns", Change::Choose(i)) => {
            setup.dns = i.checked_sub(1).and_then(|i| NAMES.get(i)).map_or(Vec::new(), |(_, list)| list.iter().filter_map(|d| d.parse().ok()).collect());
            if adapter.automatic {
                setup.address = None;
            }
            adapters::apply(adapter.index, &setup)
        }
        ("ip", Change::Write(text)) => {
            let (address, length) = address(&text).ok_or_else(odd)?;
            setup.address = Some((address, adapters::mask(length), adapter.gateway));
            adapters::apply(adapter.index, &setup)
        }
        ("gateway", Change::Write(text)) => {
            let gateway = if text.is_empty() { None } else { Some(text.parse().map_err(|_| odd())?) };
            let (address, mask, _) = setup.address.ok_or_else(not)?;
            setup.address = Some((address, mask, gateway));
            adapters::apply(adapter.index, &setup)
        }
        _ => true,
    };
    if done { Ok(Done::Well) } else { Err(not()) }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_read_as_people_write_them() {
        assert_eq!(address(" 10.0.0.5/16 "), Some((Ipv4Addr::new(10, 0, 0, 5), 16)));
        assert_eq!(address("10.0.0.5"), Some((Ipv4Addr::new(10, 0, 0, 5), 24)));
        for text in ["", "10.0.0", "10.0.0.5/40", "10.0.0.5/x", "a.b.c.d/24"] {
            assert_eq!(address(text), None, "{text}");
        }
    }

    #[test]
    fn speeds_are_short() {
        assert_eq!([0, 100_000_000, 1_000_000_000, 2_500_000_000].map(speed), ["", "100 Mbps", "1 Gbps", "2.5 Gbps"]);
    }
}
