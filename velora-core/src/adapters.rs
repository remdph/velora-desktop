//! The network cards of the computer, their addresses, and the private networks set up in Windows.

use std::net::Ipv4Addr;
use std::os::windows::process::CommandExt;
use std::process::Command;
use crate::process;
use crate::win::from_wide;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::NetworkManagement::Rras::*;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::PCWSTR;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adapter {
    pub index: u32,
    pub name: String,
    pub model: String,
    pub wireless: bool,
    pub up: bool,
    /// Whether the network gives it its address.
    pub automatic: bool,
    /// Address and length of its prefix.
    pub address: Option<(Ipv4Addr, u8)>,
    pub address6: String,
    pub gateway: Option<Ipv4Addr>,
    pub dns: Vec<String>,
    pub hardware: String,
    /// Bits per second.
    pub speed: u64,
}

fn v4(address: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    unsafe {
        let raw = address.lpSockaddr;
        if raw.is_null() || (*raw).sa_family != AF_INET {
            return None;
        }
        Some(Ipv4Addr::from(u32::from_be((*(raw as *const SOCKADDR_IN)).sin_addr.S_un.S_addr)))
    }
}

fn any(address: &SOCKET_ADDRESS) -> Option<String> {
    if let Some(address) = v4(address) {
        return Some(address.to_string());
    }
    unsafe {
        let raw = address.lpSockaddr;
        if raw.is_null() || (*raw).sa_family != AF_INET6 {
            return None;
        }
        Some(std::net::Ipv6Addr::from((*(raw as *const SOCKADDR_IN6)).sin6_addr.u.Byte).to_string())
    }
}

/// Goes through one of the linked lists Windows answers with.
fn chain<T: 'static>(first: *mut T, next: impl Fn(&T) -> *mut T) -> impl Iterator<Item = &'static T> {
    let step = move |p: &*mut T| Some(next(unsafe { &**p })).filter(|n| !n.is_null());
    std::iter::successors(Some(first).filter(|p| !p.is_null()), step).map(|p| unsafe { &*p })
}

/// The cards that connect somewhere, those working first.
pub fn adapters() -> Vec<Adapter> {
    const ETHERNET: u32 = 6;
    const WIRELESS: u32 = 71;
    const VIRTUAL: u32 = 53;
    const AUTOMATIC: u32 = 4;
    let mut size = 32 * 1024u32;
    let mut memory: Vec<u64>;
    loop {
        memory = vec![0; size as usize / 8 + 1];
        let first = Some(memory.as_mut_ptr().cast());
        match unsafe { GetAdaptersAddresses(AF_UNSPEC.0 as u32, GAA_FLAG_INCLUDE_GATEWAYS, None, first, &mut size) } {
            0 => break,
            111 => continue, // It says how much it needs.
            _ => return Vec::new(),
        }
    }
    let mut found = Vec::new();
    for a in chain(memory.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH, |a| a.Next) {
        let up = a.OperStatus == IfOperStatusUp;
        if !(matches!(a.IfType, ETHERNET | WIRELESS) || (a.IfType == VIRTUAL && up)) {
            continue;
        }
        let text = |p: windows::core::PWSTR| unsafe { p.to_string() }.unwrap_or_default();
        let model = text(a.Description);
        // Cards of Windows for its own use.
        if model.contains("Wi-Fi Direct Virtual") || model.contains("Bluetooth Device") {
            continue;
        }
        let unicast: Vec<_> = chain(a.FirstUnicastAddress, |u| u.Next).collect();
        let hardware = &a.PhysicalAddress[..(a.PhysicalAddressLength as usize).min(8)];
        found.push(Adapter {
            index: unsafe { a.Anonymous1.Anonymous.IfIndex },
            name: text(a.FriendlyName),
            wireless: a.IfType == WIRELESS,
            up,
            automatic: unsafe { a.Anonymous2.Flags } & AUTOMATIC != 0,
            address: unicast.iter().find_map(|u| Some((v4(&u.Address)?, u.OnLinkPrefixLength))),
            address6: unicast.iter().filter_map(|u| any(&u.Address)).find(|t| t.contains(':')).unwrap_or_default(),
            gateway: chain(a.FirstGatewayAddress, |g| g.Next).find_map(|g| v4(&g.Address)),
            dns: chain(a.FirstDnsServerAddress, |d| d.Next).filter_map(|d| any(&d.Address)).collect(),
            hardware: hardware.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":"),
            speed: if up { a.TransmitLinkSpeed } else { 0 },
            model,
        });
    }
    found.sort_by_key(|a| (!a.up, a.gateway.is_none(), a.name.clone()));
    found
}

/// Bytes received and sent since the card started.
pub fn traffic(index: u32) -> (u64, u64) {
    let mut row = MIB_IF_ROW2 { InterfaceIndex: index, ..Default::default() };
    if unsafe { GetIfEntry2(&mut row) }.0 != 0 {
        return (0, 0);
    }
    (row.InOctets, row.OutOctets)
}

pub fn mask(prefix: u8) -> Ipv4Addr {
    Ipv4Addr::from(u32::MAX.checked_shl(32 - prefix.min(32) as u32).unwrap_or(0))
}

/// Length of the prefix of a mask such as 255.255.255.0, if it is one.
pub fn prefix(mask: Ipv4Addr) -> Option<u8> {
    let bits = u32::from(mask);
    (bits.leading_ones() + bits.trailing_zeros() == 32 || bits == u32::MAX).then_some(bits.leading_ones() as u8)
}

/// What the user wrote for a card. Everything has been read as an address, so nothing else reaches a command.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    /// Address, mask and gateway. `None` to take what the network gives.
    pub address: Option<(Ipv4Addr, Ipv4Addr, Option<Ipv4Addr>)>,
    pub dns: Vec<Ipv4Addr>,
}

/// Commands that set a card up.
fn commands(index: u32, setup: &Setup) -> Vec<String> {
    let base = "netsh interface ipv4";
    let mut out = vec![match setup.address {
        None => format!("{base} set address name={index} source=dhcp"),
        Some((address, mask, gateway)) => {
            let gateway = gateway.map_or("none".into(), |g| g.to_string());
            format!("{base} set address name={index} source=static address={address} mask={mask} gateway={gateway}")
        }
    }];
    match setup.dns.split_first() {
        None => out.push(format!("{base} set dnsservers name={index} source=dhcp")),
        Some((first, rest)) => {
            out.push(format!("{base} set dnsservers name={index} source=static address={first} validate=no"));
            let more = rest.iter().enumerate();
            out.extend(more.map(|(i, d)| format!("{base} add dnsservers name={index} address={d} index={} validate=no", i + 2)));
        }
    }
    out
}

/// Sets a card up. Windows asks for permission, once for everything.
pub fn apply(index: u32, setup: &Setup) -> bool {
    process::run_as_administrator("cmd.exe", &format!("/d /c \"{}\"", commands(index, setup).join(" & ")))
}

/// Turns a card on or off. Needs permission too.
pub fn enable(adapter: &Adapter, on: bool) -> bool {
    // Windows does not allow quotes in these names.
    let name = adapter.name.replace('"', "");
    let state = if on { "enabled" } else { "disabled" };
    process::run_as_administrator("netsh.exe", &format!("interface set interface name=\"{name}\" admin={state}"))
}

/// Asks the network for a new address.
pub fn renew(adapter: &Adapter) -> bool {
    process::run_as_administrator("ipconfig.exe", &format!("/renew \"{}\"", adapter.name.replace('"', "")))
}

/// The private networks set up in Windows, and whether each is connected.
pub fn tunnels() -> Vec<(String, bool)> {
    unsafe {
        let entry = RASENTRYNAMEW { dwSize: size_of::<RASENTRYNAMEW>() as u32, ..Default::default() };
        let mut entries = vec![entry; 64];
        let (mut size, mut count) = ((entries.len() * size_of::<RASENTRYNAMEW>()) as u32, 0);
        if RasEnumEntriesW(PCWSTR::null(), PCWSTR::null(), Some(entries.as_mut_ptr()), &mut size, &mut count) != 0 {
            return Vec::new();
        }
        let connection = RASCONNW { dwSize: size_of::<RASCONNW>() as u32, ..Default::default() };
        let mut open = vec![connection; 32];
        let (mut size, mut active) = ((open.len() * size_of::<RASCONNW>()) as u32, 0);
        if RasEnumConnectionsW(Some(open.as_mut_ptr()), &mut size, &mut active) != 0 {
            active = 0;
        }
        // Fields of these are not aligned.
        let name = |e: &RASENTRYNAMEW| from_wide(&{ e.szEntryName });
        let active: Vec<String> = open[..active as usize].iter().map(|c| from_wide(&{ c.szEntryName })).collect();
        entries[..count as usize].iter().map(name).map(|n| (n.clone(), active.contains(&n))).collect()
    }
}

/// Connects or disconnects a private network with what Windows remembers of it. Takes a while, so it is for
/// another thread. Returns the complaint when it fails.
pub fn dial(name: &str, on: bool) -> Option<String> {
    let mut command = Command::new("rasdial.exe");
    command.arg(name).creation_flags(CREATE_NO_WINDOW.0);
    if !on {
        command.arg("/disconnect");
    }
    let output = command.output().ok()?;
    if output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    Some(text.lines().map(str::trim).find(|l| l.contains("rror")).unwrap_or(text.trim()).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_go_both_ways() {
        for (length, text) in [(0, "0.0.0.0"), (8, "255.0.0.0"), (24, "255.255.255.0"), (30, "255.255.255.252"), (32, "255.255.255.255")] {
            assert_eq!(mask(length).to_string(), text);
            assert_eq!(prefix(text.parse().unwrap()), Some(length));
        }
        assert_eq!(prefix("255.0.255.0".parse().unwrap()), None);
    }

    #[test]
    fn a_card_is_set_up_with_plain_commands() {
        let ip = |t: &str| t.parse::<Ipv4Addr>().unwrap();
        let fixed = Setup { address: Some((ip("10.0.0.5"), ip("255.255.255.0"), Some(ip("10.0.0.1")))), dns: vec![ip("1.1.1.1"), ip("8.8.8.8")] };
        assert_eq!(commands(7, &fixed), [
            "netsh interface ipv4 set address name=7 source=static address=10.0.0.5 mask=255.255.255.0 gateway=10.0.0.1",
            "netsh interface ipv4 set dnsservers name=7 source=static address=1.1.1.1 validate=no",
            "netsh interface ipv4 add dnsservers name=7 address=8.8.8.8 index=2 validate=no",
        ]);
        let automatic = Setup { address: None, dns: vec![] };
        assert!(commands(7, &automatic).iter().all(|c| c.ends_with("source=dhcp")));
    }

    #[test]
    fn this_computer_has_a_card_with_its_numbers() {
        // Whatever it has, nothing about it can be nonsense.
        for a in adapters() {
            assert!(!a.name.is_empty() && a.index > 0, "{a:?}");
            assert!(a.address.is_none_or(|(_, p)| p <= 32));
        }
    }
}
